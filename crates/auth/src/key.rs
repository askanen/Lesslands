use p384::ecdsa::signature::Verifier;
use p384::ecdsa::{Signature, VerifyingKey};
use p384::pkcs8::DecodePublicKey;

use crate::b64;
use crate::error::{AuthError, Part};
use crate::json::{Object, Value};
use crate::jws::{self, ES384};
use crate::limits::MAX_CLIENT_KEY_LEN;

const P384_COORDINATE_LEN: usize = 48;
const SPKI_MAX_LEN: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientKey {
    key: p384::PublicKey,
}

impl ClientKey {
    pub fn public_key(&self) -> &p384::PublicKey {
        &self.key
    }

    pub(crate) fn verify_detached(
        &self,
        jws: &str,
        payload: &[u8],
        part: Part,
    ) -> Result<(), AuthError> {
        let jws = jws::split_detached(jws, part)?;
        jws.require_alg(ES384)?;
        if self.verify_es384(&jws.signing_input(payload), jws.signature()) {
            Ok(())
        } else {
            Err(AuthError::BadSignature(part))
        }
    }

    pub(crate) fn verify_es384(&self, signing_input: &[u8], signature: &[u8]) -> bool {
        let Ok(signature) = Signature::from_slice(signature) else {
            return false;
        };
        VerifyingKey::from(&self.key)
            .verify(signing_input, &signature)
            .is_ok()
    }

    pub(crate) fn from_claim(value: &Value) -> Result<Self, AuthError> {
        match value {
            Value::String(s) => Self::from_spki_base64(s),
            Value::Object(jwk) => Self::from_jwk(jwk),
            _ => Err(AuthError::InvalidClientKey),
        }
    }

    fn from_spki_base64(s: &str) -> Result<Self, AuthError> {
        if s.len() > MAX_CLIENT_KEY_LEN {
            return Err(AuthError::InvalidClientKey);
        }
        let der = b64::standard(s, SPKI_MAX_LEN).map_err(|_| AuthError::InvalidClientKey)?;
        p384::PublicKey::from_public_key_der(&der)
            .map(|key| Self { key })
            .map_err(|_| AuthError::InvalidClientKey)
    }

    fn from_jwk(jwk: &Object) -> Result<Self, AuthError> {
        let text = |name| match jwk.get(name) {
            Some(Value::String(s)) => Ok(s.as_str()),
            _ => Err(AuthError::InvalidClientKey),
        };
        if text("kty")? != "EC" || text("crv")? != "P-384" {
            return Err(AuthError::InvalidClientKey);
        }
        let coordinate = |name| {
            b64::url(text(name)?, P384_COORDINATE_LEN)
                .ok()
                .filter(|c| c.len() == P384_COORDINATE_LEN)
                .ok_or(AuthError::InvalidClientKey)
        };
        let mut sec1 = Vec::with_capacity(1 + 2 * P384_COORDINATE_LEN);
        sec1.push(0x04);
        sec1.extend(coordinate("x")?);
        sec1.extend(coordinate("y")?);
        p384::PublicKey::from_sec1_bytes(&sec1)
            .map(|key| Self { key })
            .map_err(|_| AuthError::InvalidClientKey)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::{self, Value};
    use crate::limits::TOKEN_JSON;
    use crate::test_util::{
        TestResult, b64url, client_key_der_b64, client_key_jwk, es384_key, es384_sign,
    };
    use base64ct::{Base64, Encoding};

    fn claim(json_text: &str) -> Result<Value, crate::error::JsonError> {
        json::parse(json_text.as_bytes(), TOKEN_JSON)
    }

    #[test]
    fn parses_der_and_jwk_forms_to_the_same_key() -> TestResult {
        let signing = es384_key(1)?;
        let from_der = ClientKey::from_claim(&Value::String(client_key_der_b64(&signing)))?;
        let from_jwk = ClientKey::from_claim(&claim(&client_key_jwk(&signing))?)?;
        assert_eq!(from_der, from_jwk);
        assert_eq!(
            *from_der.public_key(),
            p384::PublicKey::from(signing.verifying_key())
        );
        Ok(())
    }

    #[test]
    fn verifies_es384_signatures() -> TestResult {
        let signing = es384_key(2)?;
        let key = ClientKey::from_claim(&Value::String(client_key_der_b64(&signing)))?;
        let sig = es384_sign(&signing, b"message");
        assert!(key.verify_es384(b"message", &sig));
        assert!(!key.verify_es384(b"massage", &sig));
        assert!(!key.verify_es384(b"message", sig.get(..95).unwrap_or_default()));
        let other = es384_sign(&es384_key(3)?, b"message");
        assert!(!key.verify_es384(b"message", &other));
        assert!(!key.verify_es384(b"message", &[0; 96]));
        Ok(())
    }

    #[test]
    fn rejects_bad_keys() -> TestResult {
        let signing = es384_key(4)?;
        let der = Base64::decode_vec(&client_key_der_b64(&signing))?;
        let mut wrong_curve = der.clone();
        if let Some(last_oid_byte) = wrong_curve.get_mut(19) {
            *last_oid_byte = 0x23;
        }
        let mut off_curve = der.clone();
        if let Some(last) = off_curve.last_mut() {
            *last ^= 1;
        }
        let mut trailing = der.clone();
        trailing.push(0);
        for bytes in [
            wrong_curve,
            off_curve,
            trailing,
            der.get(..60).unwrap_or_default().to_vec(),
        ] {
            let value = Value::String(Base64::encode_string(&bytes));
            assert_eq!(
                ClientKey::from_claim(&value),
                Err(AuthError::InvalidClientKey)
            );
        }
        for value in [
            Value::String("not base64".into()),
            Value::String("A".repeat(MAX_CLIENT_KEY_LEN + 1)),
            Value::Int(1),
            claim(r#"{"kty":"EC","crv":"P-256","x":"","y":""}"#)?,
            claim(r#"{"kty":"RSA","n":"AQAB","e":"AQAB"}"#)?,
            claim(&client_key_jwk(&signing).replace("\"x\":\"", "\"x\":\"AA"))?,
        ] {
            assert_eq!(
                ClientKey::from_claim(&value),
                Err(AuthError::InvalidClientKey)
            );
        }
        let x = b64url(&[0u8; 48]);
        let zero_point = claim(&format!(
            r#"{{"kty":"EC","crv":"P-384","x":"{x}","y":"{x}"}}"#
        ))?;
        assert_eq!(
            ClientKey::from_claim(&zero_point),
            Err(AuthError::InvalidClientKey)
        );
        Ok(())
    }

    #[test]
    fn verifies_detached_jws() -> TestResult {
        let signing = es384_key(5)?;
        let key = ClientKey::from_claim(&Value::String(client_key_der_b64(&signing)))?;
        let header = b64url(br#"{"alg":"ES384"}"#);
        let payload = br#"{"fingerprint":[]}"#;
        let input = format!("{header}.{}", b64url(payload));
        let jws = format!(
            "{header}..{}",
            b64url(&es384_sign(&signing, input.as_bytes()))
        );
        key.verify_detached(&jws, payload, Part::Assertion)?;
        assert_eq!(
            key.verify_detached(&jws, b"{}", Part::Assertion),
            Err(AuthError::BadSignature(Part::Assertion))
        );
        let rs = format!("{}..{}", b64url(br#"{"alg":"RS256"}"#), b64url(b"x"));
        assert_eq!(
            key.verify_detached(&rs, payload, Part::Assertion),
            Err(AuthError::AlgorithmRefused(Part::Assertion))
        );
        Ok(())
    }
}
