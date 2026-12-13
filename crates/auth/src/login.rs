use crate::client_data::{self, ClientData};
use crate::error::{AuthError, FieldProblem, Part};
use crate::fields::Fields;
use crate::json;
use crate::jwks::Jwks;
use crate::limits::{
    ENVELOPE_JSON, MAX_CERTIFICATE_LEN, MAX_CLIENT_DATA_LEN, MAX_CONNECTION_REQUEST_LEN,
    MAX_ENVELOPE_LEN, MAX_TOKEN_LEN,
};
use crate::token::{VerifiedIdentity, verify_token};

const FULL_AUTHENTICATION: i64 = 0;

#[derive(Debug, Clone, PartialEq)]
pub struct VerifiedLogin {
    pub identity: VerifiedIdentity,
    pub client_data: ClientData,
}

pub fn verify_login(
    connection_request: &[u8],
    jwks: &Jwks,
    now_unix: u64,
) -> Result<VerifiedLogin, AuthError> {
    let request = ConnectionRequest::parse(connection_request)?;
    let identity = verify_token(&request.token, jwks, now_unix)?;
    let client_data = client_data::verify(request.client_data, &identity.client_key)?;
    Ok(VerifiedLogin {
        identity,
        client_data,
    })
}

struct ConnectionRequest<'a> {
    token: String,
    client_data: &'a str,
}

impl<'a> ConnectionRequest<'a> {
    fn parse(raw: &'a [u8]) -> Result<Self, AuthError> {
        if raw.len() > MAX_CONNECTION_REQUEST_LEN {
            return Err(AuthError::TooLarge(Part::ConnectionRequest));
        }
        let mut rest = raw;
        let envelope = take_prefixed(&mut rest, Part::Envelope, MAX_ENVELOPE_LEN)?;
        let client_data = take_prefixed(&mut rest, Part::ClientData, MAX_CLIENT_DATA_LEN)?;
        if !rest.is_empty() {
            return Err(AuthError::TrailingBytes(rest.len()));
        }

        let envelope = json::parse_object(envelope, ENVELOPE_JSON)
            .map_err(|e| AuthError::Json(Part::Envelope, e))?;
        let fields = Fields::new(&envelope, Part::Envelope);
        if fields.int("AuthenticationType")? != FULL_AUTHENTICATION {
            return Err(AuthError::AuthenticationTypeRefused);
        }
        fields.opaque_text_or_empty("Certificate", MAX_CERTIFICATE_LEN)?;
        let token = fields.text("Token", MAX_TOKEN_LEN)?;
        if token.is_empty() {
            return Err(fields.error("Token", FieldProblem::Missing));
        }
        let client_data = std::str::from_utf8(client_data)
            .map_err(|_| AuthError::MalformedJws(Part::ClientData))?;
        Ok(Self {
            token: token.to_owned(),
            client_data,
        })
    }
}

fn take_prefixed<'a>(rest: &mut &'a [u8], part: Part, max: usize) -> Result<&'a [u8], AuthError> {
    let (len, tail) = rest
        .split_first_chunk::<4>()
        .ok_or(AuthError::Truncated(part))?;
    let len = usize::try_from(i32::from_le_bytes(*len))
        .ok()
        .filter(|len| (1..=max).contains(len))
        .ok_or(AuthError::LengthOutOfRange(part))?;
    let (body, tail) = tail
        .split_at_checked(len)
        .ok_or(AuthError::Truncated(part))?;
    *rest = tail;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{
        NOW, TestResult, b64url, claims, client_data_json, es384_key, es384_sign, rs256_token,
        test_jwks,
    };
    use p384::ecdsa::SigningKey;

    fn frame(envelope: &[u8], client_data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for part in [envelope, client_data] {
            out.extend_from_slice(&i32::try_from(part.len()).unwrap_or(i32::MAX).to_le_bytes());
            out.extend_from_slice(part);
        }
        out
    }

    fn envelope(token: &str) -> String {
        format!(
            r#"{{"AuthenticationType":0,"Certificate":"{{\"chain\":[\"a.b.c\"]}}","Token":"{token}"}}"#
        )
    }

    fn signed_client_data(key: &SigningKey, json: &str) -> String {
        let input = format!(
            "{}.{}",
            b64url(br#"{"alg":"ES384","x5u":"MHYw"}"#),
            b64url(json.as_bytes())
        );
        let signature = es384_sign(key, input.as_bytes());
        format!("{input}.{}", b64url(&signature))
    }

    fn login(key: &SigningKey) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let token = rs256_token(0, "A1", &claims(key, NOW))?;
        let data = signed_client_data(key, &client_data_json(&[]));
        Ok(frame(envelope(&token).as_bytes(), data.as_bytes()))
    }

    #[test]
    fn verifies_a_complete_login() -> TestResult {
        let key = es384_key(21)?;
        let verified = verify_login(&login(&key)?, &test_jwks()?, NOW)?;
        assert_eq!(verified.identity.xuid, 2_535_400_000_000_001);
        assert_eq!(verified.identity.name, "Steve Test");
        assert_eq!(verified.client_data.skin.id, "custom.skin");
        assert_eq!(
            *verified.identity.client_key.public_key(),
            p384::PublicKey::from(key.verifying_key())
        );
        Ok(())
    }

    #[test]
    fn client_data_must_be_signed_by_the_token_key() -> TestResult {
        let key = es384_key(21)?;
        let token = rs256_token(0, "A1", &claims(&key, NOW))?;
        let data = signed_client_data(&es384_key(22)?, &client_data_json(&[]));
        let raw = frame(envelope(&token).as_bytes(), data.as_bytes());
        assert_eq!(
            verify_login(&raw, &test_jwks()?, NOW),
            Err(AuthError::BadSignature(Part::ClientData))
        );
        Ok(())
    }

    #[test]
    fn rejects_bad_framing() -> TestResult {
        let jwks = test_jwks()?;
        let good = login(&es384_key(21)?)?;
        let mut trailing = good.clone();
        trailing.push(0);
        let mut zero = good.clone();
        if let Some(prefix) = zero.get_mut(..4) {
            prefix.copy_from_slice(&0i32.to_le_bytes());
        }
        let mut negative = good.clone();
        if let Some(prefix) = negative.get_mut(..4) {
            prefix.copy_from_slice(&(-1i32).to_le_bytes());
        }
        let mut overlong = good.clone();
        if let Some(prefix) = overlong.get_mut(..4) {
            prefix.copy_from_slice(&i32::MAX.to_le_bytes());
        }
        let past_end = frame(&[b'{'; 100], b"")
            .get(..50)
            .unwrap_or_default()
            .to_vec();
        let big_envelope = frame(&vec![b' '; MAX_ENVELOPE_LEN + 1], b"x");
        for (raw, expected) in [
            (Vec::new(), AuthError::Truncated(Part::Envelope)),
            (vec![1, 0, 0], AuthError::Truncated(Part::Envelope)),
            (trailing, AuthError::TrailingBytes(1)),
            (zero, AuthError::LengthOutOfRange(Part::Envelope)),
            (negative, AuthError::LengthOutOfRange(Part::Envelope)),
            (overlong, AuthError::LengthOutOfRange(Part::Envelope)),
            (past_end, AuthError::Truncated(Part::Envelope)),
            (big_envelope, AuthError::LengthOutOfRange(Part::Envelope)),
            (
                frame(b"{}", b""),
                AuthError::LengthOutOfRange(Part::ClientData),
            ),
            (
                frame(b"{}", &[]).get(..6).unwrap_or_default().to_vec(),
                AuthError::Truncated(Part::ClientData),
            ),
            (
                vec![0u8; MAX_CONNECTION_REQUEST_LEN + 1],
                AuthError::TooLarge(Part::ConnectionRequest),
            ),
        ] {
            assert_eq!(verify_login(&raw, &jwks, NOW).err(), Some(expected));
        }
        Ok(())
    }

    #[test]
    fn checks_the_envelope() -> TestResult {
        let jwks = test_jwks()?;
        let token = rs256_token(0, "A1", &claims(&es384_key(21)?, NOW))?;
        let big_certificate = format!(
            r#"{{"AuthenticationType":0,"Certificate":"{}","Token":"{token}"}}"#,
            "c".repeat(MAX_CERTIFICATE_LEN + 1)
        );
        let big_token = format!(
            r#"{{"AuthenticationType":0,"Token":"{}"}}"#,
            "t".repeat(MAX_TOKEN_LEN + 1)
        );
        for (case, (envelope, expected)) in [
            (
                "{".to_string(),
                AuthError::Json(Part::Envelope, crate::error::JsonError::UnexpectedEnd),
            ),
            (
                "[]".to_string(),
                AuthError::Json(Part::Envelope, crate::error::JsonError::NotAnObject),
            ),
            (
                r#"{"chain":["a.b.c"]}"#.to_string(),
                AuthError::field(Part::Envelope, "AuthenticationType", FieldProblem::Missing),
            ),
            (
                r#"{"AuthenticationType":1,"Token":"x"}"#.to_string(),
                AuthError::AuthenticationTypeRefused,
            ),
            (
                r#"{"AuthenticationType":2,"Token":"x"}"#.to_string(),
                AuthError::AuthenticationTypeRefused,
            ),
            (
                r#"{"AuthenticationType":"0","Token":"x"}"#.to_string(),
                AuthError::field(
                    Part::Envelope,
                    "AuthenticationType",
                    FieldProblem::WrongType,
                ),
            ),
            (
                r#"{"AuthenticationType":0,"Token":""}"#.to_string(),
                AuthError::field(Part::Envelope, "Token", FieldProblem::Missing),
            ),
            (
                r#"{"AuthenticationType":0}"#.to_string(),
                AuthError::field(Part::Envelope, "Token", FieldProblem::Missing),
            ),
            (
                r#"{"AuthenticationType":0,"Certificate":{},"Token":"x"}"#.to_string(),
                AuthError::field(Part::Envelope, "Certificate", FieldProblem::WrongType),
            ),
            (
                big_certificate,
                AuthError::field(Part::Envelope, "Certificate", FieldProblem::TooLong),
            ),
            (
                big_token,
                AuthError::field(Part::Envelope, "Token", FieldProblem::TooLong),
            ),
            (
                format!(
                    r#"{{"AuthenticationType":0,"Token":"{token}","x":{}{}}}"#,
                    "[".repeat(4),
                    "]".repeat(4)
                ),
                AuthError::Json(Part::Envelope, crate::error::JsonError::TooDeep),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let raw = frame(envelope.as_bytes(), b"a.b.c");
            assert_eq!(
                verify_login(&raw, &jwks, NOW).err(),
                Some(expected),
                "case {case}"
            );
        }
        let not_utf8 = frame(envelope(&token).as_bytes(), &[0xFF, 0xFE]);
        assert_eq!(
            verify_login(&not_utf8, &jwks, NOW).err(),
            Some(AuthError::MalformedJws(Part::ClientData))
        );
        Ok(())
    }

    #[test]
    fn token_failures_stop_before_client_data() -> TestResult {
        let key = es384_key(21)?;
        let token = rs256_token(0, "A1", &claims(&key, NOW))?;
        let raw = frame(envelope(&token).as_bytes(), b"garbage");
        assert_eq!(
            verify_login(&raw, &test_jwks()?, NOW + 7200).err(),
            Some(AuthError::Expired)
        );
        assert_eq!(
            verify_login(&raw, &test_jwks()?, NOW).err(),
            Some(AuthError::MalformedJws(Part::ClientData))
        );
        Ok(())
    }
}
