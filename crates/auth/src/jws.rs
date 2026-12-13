use base64ct::Encoding as _;

use crate::b64;
use crate::error::{AuthError, FieldProblem, Part};
use crate::json::{self, Limits, Object, Value};
use crate::limits::{HEADER_JSON, MAX_JWS_HEADER_LEN, MAX_SIGNATURE_LEN};

pub(crate) const RS256: &str = "RS256";
pub(crate) const ES384: &str = "ES384";

pub(crate) struct CompactJws<'a> {
    pub(crate) signing_input: &'a str,
    pub(crate) header: Object,
    payload: &'a str,
    pub(crate) signature: Vec<u8>,
    part: Part,
}

pub(crate) fn split(token: &str, part: Part) -> Result<CompactJws<'_>, AuthError> {
    let malformed = AuthError::MalformedJws(part);
    let mut pieces = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (pieces.next(), pieces.next(), pieces.next(), pieces.next())
    else {
        return Err(malformed);
    };
    let header = decode_header(header, part)?;
    let signing_input = token
        .rfind('.')
        .and_then(|dot| token.get(..dot))
        .ok_or(malformed.clone())?;
    let signature = b64::url(signature, MAX_SIGNATURE_LEN).map_err(|_| malformed)?;
    Ok(CompactJws {
        signing_input,
        header,
        payload,
        signature,
        part,
    })
}

fn decode_header(header: &str, part: Part) -> Result<Object, AuthError> {
    if header.is_empty() {
        return Err(AuthError::MalformedJws(part));
    }
    let bytes = b64::url(header, MAX_JWS_HEADER_LEN).map_err(|_| AuthError::MalformedJws(part))?;
    let header = json::parse_object(&bytes, HEADER_JSON).map_err(|e| AuthError::Json(part, e))?;
    if header.get("crit").is_some() {
        return Err(AuthError::CriticalHeader(part));
    }
    Ok(header)
}

impl CompactJws<'_> {
    pub(crate) fn require_alg(&self, expected: &str) -> Result<(), AuthError> {
        match self.header.get("alg") {
            Some(Value::String(alg)) if alg == expected => Ok(()),
            _ => Err(AuthError::AlgorithmRefused(self.part)),
        }
    }

    pub(crate) fn key_id(&self) -> Result<&str, AuthError> {
        match self.header.get("kid") {
            Some(Value::String(kid)) => Ok(kid),
            Some(_) => Err(AuthError::field(self.part, "kid", FieldProblem::WrongType)),
            None => Err(AuthError::field(self.part, "kid", FieldProblem::Missing)),
        }
    }

    pub(crate) fn payload_object(
        &self,
        max_len: usize,
        limits: Limits,
    ) -> Result<Object, AuthError> {
        let bytes = b64::url(self.payload, max_len).map_err(|e| match e {
            b64::Error::TooLong => AuthError::TooLarge(self.part),
            b64::Error::Invalid => AuthError::MalformedJws(self.part),
        })?;
        json::parse_object(&bytes, limits).map_err(|e| AuthError::Json(self.part, e))
    }
}

pub(crate) struct DetachedJws<'a> {
    header_b64: &'a str,
    header: Object,
    signature: Vec<u8>,
    part: Part,
}

pub(crate) fn split_detached(jws: &str, part: Part) -> Result<DetachedJws<'_>, AuthError> {
    let malformed = AuthError::MalformedJws(part);
    let mut pieces = jws.split('.');
    let (Some(header_b64), Some(""), Some(signature), None) =
        (pieces.next(), pieces.next(), pieces.next(), pieces.next())
    else {
        return Err(malformed);
    };
    let header = decode_header(header_b64, part)?;
    let signature = b64::url(signature, MAX_SIGNATURE_LEN).map_err(|_| malformed)?;
    Ok(DetachedJws {
        header_b64,
        header,
        signature,
        part,
    })
}

impl DetachedJws<'_> {
    pub(crate) fn require_alg(&self, expected: &str) -> Result<(), AuthError> {
        match self.header.get("alg") {
            Some(Value::String(alg)) if alg == expected => Ok(()),
            _ => Err(AuthError::AlgorithmRefused(self.part)),
        }
    }

    pub(crate) fn signing_input(&self, payload: &[u8]) -> Vec<u8> {
        let encoded = base64ct::Base64UrlUnpadded::encode_string(payload);
        let mut input = Vec::with_capacity(self.header_b64.len() + 1 + encoded.len());
        input.extend_from_slice(self.header_b64.as_bytes());
        input.push(b'.');
        input.extend_from_slice(encoded.as_bytes());
        input
    }

    pub(crate) fn signature(&self) -> &[u8] {
        &self.signature
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{b64url, compact};

    #[test]
    fn splits_a_compact_jws() -> Result<(), AuthError> {
        let token = compact(r#"{"alg":"RS256","kid":"k"}"#, br#"{"a":1}"#, b"sig");
        let jws = split(&token, Part::Token)?;
        jws.require_alg(RS256)?;
        assert_eq!(jws.key_id()?, "k");
        assert_eq!(jws.signature, b"sig");
        assert_eq!(
            jws.signing_input.len(),
            token.len() - b64url(b"sig").len() - 1
        );
        assert!(jws.payload_object(64, HEADER_JSON)?.get("a").is_some());
        assert_eq!(
            jws.require_alg(ES384),
            Err(AuthError::AlgorithmRefused(Part::Token))
        );
        Ok(())
    }

    #[test]
    fn rejects_malformed_compact_forms() {
        let header = b64url(br#"{"alg":"RS256"}"#);
        for token in [
            String::new(),
            "a.b".to_string(),
            "a.b.c.d".to_string(),
            format!(".{header}.c"),
            format!("{header}.e30.!!"),
            format!("{header}=.e30.c2ln"),
            format!("{}.e30.c2ln", b64url(&[b'a'; MAX_JWS_HEADER_LEN + 1])),
        ] {
            assert!(
                matches!(
                    split(&token, Part::Token),
                    Err(AuthError::MalformedJws(Part::Token))
                ),
                "{token}"
            );
        }
        let not_json = format!("{}.e30.c2ln", b64url(b"nope"));
        assert_eq!(
            split(&not_json, Part::Token).err(),
            Some(AuthError::Json(
                Part::Token,
                crate::error::JsonError::UnexpectedCharacter
            ))
        );
        let crit = compact(r#"{"alg":"RS256","crit":["exp"]}"#, b"{}", b"s");
        assert_eq!(
            split(&crit, Part::Token).err(),
            Some(AuthError::CriticalHeader(Part::Token))
        );
    }

    #[test]
    fn missing_or_odd_alg_and_kid_are_refused() -> Result<(), AuthError> {
        for header in [
            r#"{}"#,
            r#"{"alg":"none"}"#,
            r#"{"alg":["RS256"]}"#,
            r#"{"alg":"rs256"}"#,
        ] {
            let jws_text = compact(header, b"{}", b"");
            let jws = split(&jws_text, Part::Token)?;
            assert_eq!(
                jws.require_alg(RS256),
                Err(AuthError::AlgorithmRefused(Part::Token))
            );
            assert!(matches!(
                jws.key_id(),
                Err(AuthError::Field {
                    field: "kid",
                    problem: FieldProblem::Missing,
                    ..
                })
            ));
        }
        let jws_text = compact(r#"{"alg":"RS256","kid":7}"#, b"{}", b"");
        assert!(matches!(
            split(&jws_text, Part::Token)?.key_id(),
            Err(AuthError::Field {
                field: "kid",
                problem: FieldProblem::WrongType,
                ..
            })
        ));
        Ok(())
    }

    #[test]
    fn splits_a_detached_jws() -> Result<(), AuthError> {
        let header = b64url(br#"{"alg":"ES384"}"#);
        let text = format!("{header}..{}", b64url(b"sig"));
        let jws = split_detached(&text, Part::Assertion)?;
        jws.require_alg(ES384)?;
        assert_eq!(jws.signature(), b"sig");
        assert_eq!(
            jws.signing_input(b"{}"),
            format!("{header}.{}", b64url(b"{}")).into_bytes()
        );
        assert!(split_detached(&format!("{header}.e30.c2ln"), Part::Assertion).is_err());
        assert!(split_detached(&format!("{header}.."), Part::Assertion).is_ok());
        Ok(())
    }
}
