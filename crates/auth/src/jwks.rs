use std::fs::File;
use std::io::Read;
use std::path::Path;

use rsa::BoxedUint;
use rsa::sha2::Sha256;

use crate::b64;
use crate::error::{JwksError, JwksFileError};
use crate::json::{self, Value};
use crate::limits::{
    JWKS_JSON, MAX_JWKS_KEYS, MAX_JWKS_LEN, MAX_KEY_ID_LEN, MAX_RSA_BITS, MIN_RSA_BITS,
};

const MAX_EXPONENT_LEN: usize = 8;

#[derive(Debug, Clone)]
pub struct Jwks {
    keys: Vec<SigningKey>,
}

#[derive(Debug, Clone)]
struct SigningKey {
    kid: String,
    key: rsa::PublicKey,
}

impl Jwks {
    pub fn from_json(json: &[u8]) -> Result<Self, JwksError> {
        if json.len() > MAX_JWKS_LEN {
            return Err(JwksError::TooLarge);
        }
        let document = json::parse_object(json, JWKS_JSON).map_err(JwksError::Json)?;
        let Some(Value::Array(entries)) = document.get("keys") else {
            return Err(JwksError::MissingKeys);
        };
        if entries.len() > MAX_JWKS_KEYS {
            return Err(JwksError::TooManyKeys);
        }
        let mut keys: Vec<SigningKey> = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            if let Some(key) = signing_key(index, entry)? {
                if keys.iter().any(|k| k.kid == key.kid) {
                    return Err(JwksError::DuplicateKeyId);
                }
                keys.push(key);
            }
        }
        if keys.is_empty() {
            return Err(JwksError::NoUsableKey);
        }
        Ok(Self { keys })
    }

    pub fn from_file(path: &Path) -> Result<Self, JwksFileError> {
        let file = File::open(path).map_err(|e| JwksFileError::Io(e.kind()))?;
        let metadata = file.metadata().map_err(|e| JwksFileError::Io(e.kind()))?;
        if !metadata.is_file() {
            return Err(JwksFileError::NotAFile);
        }
        let limit = u64::try_from(MAX_JWKS_LEN)
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        let mut json = Vec::new();
        file.take(limit)
            .read_to_end(&mut json)
            .map_err(|e| JwksFileError::Io(e.kind()))?;
        Self::from_json(&json).map_err(JwksFileError::Invalid)
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn key_ids(&self) -> impl Iterator<Item = &str> {
        self.keys.iter().map(|k| k.kid.as_str())
    }

    pub(crate) fn verify_rs256(
        &self,
        kid: &str,
        signing_input: &[u8],
        signature: &[u8],
    ) -> Option<bool> {
        let key = self.keys.iter().find(|k| k.kid == kid)?;
        Some(
            key.key
                .pkcs1v15_verify::<Sha256>(signing_input, signature)
                .is_ok(),
        )
    }
}

fn signing_key(index: usize, entry: &Value) -> Result<Option<SigningKey>, JwksError> {
    let invalid = |field| JwksError::InvalidKey { index, field };
    let Value::Object(entry) = entry else {
        return Err(invalid("entry"));
    };
    let text = |field| match entry.get(field) {
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        None => Ok(None),
        Some(_) => Err(invalid(field)),
    };
    if text("kty")?.ok_or(invalid("kty"))? != "RSA" {
        return Ok(None);
    }
    if text("use")?.is_some_and(|u| u != "sig") {
        return Ok(None);
    }
    let kid = text("kid")?
        .filter(|k| {
            !k.is_empty() && k.len() <= MAX_KEY_ID_LEN && k.bytes().all(|b| b.is_ascii_graphic())
        })
        .ok_or(invalid("kid"))?;
    let integer = |field, max_len| {
        let bytes =
            b64::url(text(field)?.ok_or(invalid(field))?, max_len).map_err(|_| invalid(field))?;
        let significant = match bytes.iter().position(|&b| b != 0) {
            Some(first) => bytes.get(first..).unwrap_or_default(),
            None => return Err(invalid(field)),
        };
        let bits = u32::try_from(significant.len() * 8).map_err(|_| invalid(field))?;
        BoxedUint::from_be_slice(significant, bits).map_err(|_| invalid(field))
    };
    let n = integer("n", MAX_RSA_BITS / 8 + 1)?;
    let e = integer("e", MAX_EXPONENT_LEN)?;
    let key = rsa::PublicKey::new_with_size_limits(n, e, MIN_RSA_BITS..=MAX_RSA_BITS).map_err(
        |e| match e {
            rsa::Error::ModulusTooSmall | rsa::Error::ModulusTooLarge => {
                JwksError::WeakKey { index }
            }
            rsa::Error::InvalidExponent
            | rsa::Error::PublicExponentTooSmall
            | rsa::Error::PublicExponentTooLarge => invalid("e"),
            _ => invalid("n"),
        },
    )?;
    Ok(Some(SigningKey {
        kid: kid.to_owned(),
        key,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{TestResult, b64url, jwks_entry, rsa_key};
    use rsa::traits::PublicKeyParts;

    #[test]
    fn loads_rsa_signing_keys_and_skips_others() -> TestResult {
        let a = rsa_key(0)?;
        let b = rsa_key(1)?;
        let json = format!(
            r#"{{"keys":[{},{},{{"kty":"EC","crv":"P-384","x":"","y":""}},{}]}}"#,
            jwks_entry("A1", a.as_public_key()),
            jwks_entry("B2", b.as_public_key())
                .replace(r#""kty""#, r#""use":"sig","x5t":"B2","kty""#),
            jwks_entry("C3", a.as_public_key()).replace(r#""kty""#, r#""use":"enc","kty""#),
        );
        let jwks = Jwks::from_json(json.as_bytes())?;
        assert_eq!(jwks.key_ids().collect::<Vec<_>>(), ["A1", "B2"]);
        assert_eq!(jwks.len(), 2);
        assert!(!jwks.is_empty());
        Ok(())
    }

    #[test]
    fn verifies_rs256_with_the_named_key() -> TestResult {
        let a = rsa_key(0)?;
        let jwks = Jwks::from_json(
            format!(r#"{{"keys":[{}]}}"#, jwks_entry("A1", a.as_public_key())).as_bytes(),
        )?;
        let sig = a.pkcs1v15_sign::<Sha256>(b"input")?;
        assert_eq!(jwks.verify_rs256("A1", b"input", &sig), Some(true));
        assert_eq!(jwks.verify_rs256("A1", b"other", &sig), Some(false));
        assert_eq!(
            jwks.verify_rs256("A1", b"input", sig.get(1..).unwrap_or_default()),
            Some(false)
        );
        assert_eq!(jwks.verify_rs256("ZZ", b"input", &sig), None);
        Ok(())
    }

    #[test]
    fn rejects_bad_key_sets() -> TestResult {
        let a = rsa_key(0)?;
        let entry = jwks_entry("A1", a.as_public_key());
        let n = b64url(&a.as_public_key().n().to_be_bytes());
        let weak = b64url(&[0xFF; 128]);
        let big = b64url(&[0xFF; 513]);
        let huge = b64url(&[0xFF; 514]);
        for (json, expected) in [
            (
                "[]".to_string(),
                JwksError::Json(crate::error::JsonError::NotAnObject),
            ),
            ("{}".to_string(), JwksError::MissingKeys),
            (r#"{"keys":{}}"#.to_string(), JwksError::MissingKeys),
            (r#"{"keys":[]}"#.to_string(), JwksError::NoUsableKey),
            (
                format!(r#"{{"keys":[{entry},{entry}]}}"#),
                JwksError::DuplicateKeyId,
            ),
            (
                format!(
                    r#"{{"keys":[{}]}}"#,
                    vec![entry.as_str(); MAX_JWKS_KEYS + 1].join(",")
                ),
                JwksError::TooManyKeys,
            ),
            (
                r#"{"keys":[1]}"#.to_string(),
                JwksError::InvalidKey {
                    index: 0,
                    field: "entry",
                },
            ),
            (
                r#"{"keys":[{"n":"AQAB"}]}"#.to_string(),
                JwksError::InvalidKey {
                    index: 0,
                    field: "kty",
                },
            ),
            (
                format!(r#"{{"keys":[{{"kty":"RSA","n":"{n}","e":"AQAB"}}]}}"#),
                JwksError::InvalidKey {
                    index: 0,
                    field: "kid",
                },
            ),
            (
                format!(r#"{{"keys":[{{"kty":"RSA","kid":"a b","n":"{n}","e":"AQAB"}}]}}"#),
                JwksError::InvalidKey {
                    index: 0,
                    field: "kid",
                },
            ),
            (
                format!(r#"{{"keys":[{{"kty":"RSA","kid":"k","n":"{n}","e":"AQAB="}}]}}"#),
                JwksError::InvalidKey {
                    index: 0,
                    field: "e",
                },
            ),
            (
                format!(r#"{{"keys":[{{"kty":"RSA","kid":"k","n":"{n}","e":"AA"}}]}}"#),
                JwksError::InvalidKey {
                    index: 0,
                    field: "e",
                },
            ),
            (
                format!(r#"{{"keys":[{{"kty":"RSA","kid":"k","n":"{n}","e":"Ag"}}]}}"#),
                JwksError::InvalidKey {
                    index: 0,
                    field: "e",
                },
            ),
            (
                format!(r#"{{"keys":[{{"kty":"RSA","kid":"k","n":"{n}","e":"{n}"}}]}}"#),
                JwksError::InvalidKey {
                    index: 0,
                    field: "e",
                },
            ),
            (
                format!(
                    r#"{{"keys":[{{"kty":"RSA","kid":"k","n":"{}","e":"AQAB"}}]}}"#,
                    b64url(&[0xFE; 256])
                ),
                JwksError::InvalidKey {
                    index: 0,
                    field: "n",
                },
            ),
            (
                format!(r#"{{"keys":[{{"kty":"RSA","kid":"k","n":"{big}","e":"AQAB"}}]}}"#),
                JwksError::WeakKey { index: 0 },
            ),
            (
                format!(r#"{{"keys":[{{"kty":"RSA","kid":"k","n":"{weak}","e":"AQAB"}}]}}"#),
                JwksError::WeakKey { index: 0 },
            ),
            (
                format!(r#"{{"keys":[{{"kty":"RSA","kid":"k","n":"{huge}","e":"AQAB"}}]}}"#),
                JwksError::InvalidKey {
                    index: 0,
                    field: "n",
                },
            ),
        ] {
            assert_eq!(
                Jwks::from_json(json.as_bytes()).err(),
                Some(expected),
                "{json}"
            );
        }
        assert_eq!(
            Jwks::from_json(&vec![b' '; MAX_JWKS_LEN + 1]).err(),
            Some(JwksError::TooLarge)
        );
        Ok(())
    }

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("lesslands-auth-{}-{name}", std::process::id()))
    }

    #[test]
    fn loads_a_key_set_file() -> TestResult {
        let a = rsa_key(0)?;
        let path = temp_path("good.json");
        std::fs::write(
            &path,
            format!("{{\"keys\":[{}]}}\n", jwks_entry("A1", a.as_public_key())),
        )?;
        let loaded = Jwks::from_file(&path);
        std::fs::remove_file(&path)?;
        assert_eq!(loaded?.key_ids().collect::<Vec<_>>(), ["A1"]);
        Ok(())
    }

    #[test]
    fn key_set_file_failures_are_typed() -> TestResult {
        let missing = temp_path("missing.json");
        assert_eq!(
            Jwks::from_file(&missing).err(),
            Some(JwksFileError::Io(std::io::ErrorKind::NotFound))
        );
        assert!(matches!(
            Jwks::from_file(&std::env::temp_dir()).err(),
            Some(JwksFileError::NotAFile | JwksFileError::Io(_))
        ));
        let big = temp_path("big.json");
        std::fs::write(&big, vec![b' '; MAX_JWKS_LEN + 10])?;
        let too_large = Jwks::from_file(&big);
        std::fs::remove_file(&big)?;
        assert_eq!(
            too_large.err(),
            Some(JwksFileError::Invalid(JwksError::TooLarge))
        );
        let bad = temp_path("bad.json");
        std::fs::write(&bad, b"{\"keys\":[]}")?;
        let empty = Jwks::from_file(&bad);
        std::fs::remove_file(&bad)?;
        assert_eq!(
            empty.err(),
            Some(JwksFileError::Invalid(JwksError::NoUsableKey))
        );
        Ok(())
    }

    #[test]
    fn accepts_leading_zero_in_modulus() -> TestResult {
        let a = rsa_key(0)?;
        let mut n = vec![0];
        n.extend(a.as_public_key().n().to_be_bytes().iter());
        let json = format!(
            r#"{{"keys":[{{"kty":"RSA","kid":"k","n":"{}","e":"AQAB"}}]}}"#,
            b64url(&n)
        );
        let jwks = Jwks::from_json(json.as_bytes())?;
        let sig = a.pkcs1v15_sign::<Sha256>(b"input")?;
        assert_eq!(jwks.verify_rs256("k", b"input", &sig), Some(true));
        assert_eq!(a.as_public_key().size(), 256);
        Ok(())
    }
}
