use crate::b64;
use crate::error::{AuthError, FieldProblem, Part};
use crate::fields::Fields;
use crate::json::{self, Object, Value};
use crate::jwks::Jwks;
use crate::jws::{self, RS256};
use crate::key::ClientKey;
use crate::limits::{
    CLOCK_LEEWAY_SECS, ENVELOPE_JSON, MAX_ASSERTION_LEN, MAX_AUDIENCES, MAX_NAME_CHARS,
    MAX_NAME_LEN, MAX_PLAYFAB_ID_LEN, MAX_TITLE_ID_LEN, MAX_TOKEN_LEN, MAX_XUID_LEN, TOKEN_JSON,
};

pub const ISSUER: &str = "https://authorization.franchise.minecraft-services.net/";
pub const AUDIENCE: &str = "api://auth-minecraft-services/multiplayer";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedIdentity {
    pub xuid: u64,
    pub name: String,
    pub client_key: ClientKey,
    pub playfab_id: Option<String>,
    pub title_id: Option<String>,
    pub expires_at: i64,
}

pub fn verify_token(
    token: &str,
    jwks: &Jwks,
    now_unix: u64,
) -> Result<VerifiedIdentity, AuthError> {
    if token.len() > MAX_TOKEN_LEN {
        return Err(AuthError::TooLarge(Part::Token));
    }
    let jws = jws::split(token, Part::Token)?;
    jws.require_alg(RS256)?;
    let kid = jws.key_id()?;
    match jwks.verify_rs256(kid, jws.signing_input.as_bytes(), &jws.signature) {
        None => return Err(AuthError::UnknownKeyId),
        Some(false) => return Err(AuthError::BadSignature(Part::Token)),
        Some(true) => {}
    }
    let claims = jws.payload_object(MAX_TOKEN_LEN, TOKEN_JSON)?;
    identity_from_claims(&claims, now_unix)
}

pub fn verify_assertion(
    identity: &str,
    fingerprints: &[u8],
    jwks: &Jwks,
    now_unix: u64,
) -> Result<VerifiedIdentity, AuthError> {
    let part = Part::Assertion;
    let outer = b64::standard_any_padding(identity, MAX_ASSERTION_LEN).map_err(|e| match e {
        b64::Error::TooLong => AuthError::TooLarge(part),
        b64::Error::Invalid => AuthError::field(part, "a=identity", FieldProblem::Invalid),
    })?;
    let outer = json::parse_object(&outer, ENVELOPE_JSON).map_err(|e| AuthError::Json(part, e))?;
    let assertion = Fields::new(&outer, part).text("assertion", MAX_ASSERTION_LEN)?;
    let inner = json::parse_object(assertion.as_bytes(), ENVELOPE_JSON)
        .map_err(|e| AuthError::Json(part, e))?;
    let inner = Fields::new(&inner, part);
    let token = inner.text("token", MAX_TOKEN_LEN)?;
    let signed_fingerprints = inner.text("fingerprints", MAX_ASSERTION_LEN)?;
    let verified = verify_token(token, jwks, now_unix)?;
    verified
        .client_key
        .verify_detached(signed_fingerprints, fingerprints, part)?;
    Ok(verified)
}

#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn identity_from_json(
    json: &[u8],
    now_unix: u64,
) -> Result<VerifiedIdentity, AuthError> {
    let claims =
        json::parse_object(json, TOKEN_JSON).map_err(|e| AuthError::Json(Part::Token, e))?;
    identity_from_claims(&claims, now_unix)
}

fn identity_from_claims(claims: &Object, now_unix: u64) -> Result<VerifiedIdentity, AuthError> {
    let fields = Fields::new(claims, Part::Token);
    if !matches!(claims.get("iss"), Some(Value::String(iss)) if iss == ISSUER) {
        return Err(AuthError::WrongIssuer);
    }
    check_audience(&fields)?;
    let expires_at = check_times(&fields, now_unix)?;

    let xuid = fields
        .text("xid", MAX_XUID_LEN)
        .and_then(|x| parse_xuid(x).ok_or(fields.error("xid", FieldProblem::Invalid)))?;
    let name = fields.text("xname", MAX_NAME_LEN)?;
    if !valid_name(name) {
        return Err(fields.error("xname", FieldProblem::Invalid));
    }
    let client_key = ClientKey::from_claim(fields.require("cpk")?)?;
    Ok(VerifiedIdentity {
        xuid,
        name: name.to_owned(),
        client_key,
        playfab_id: fields
            .text_opt("mid", MAX_PLAYFAB_ID_LEN)?
            .map(str::to_owned),
        title_id: fields.text_opt("tid", MAX_TITLE_ID_LEN)?.map(str::to_owned),
        expires_at,
    })
}

fn check_audience(fields: &Fields<'_>) -> Result<(), AuthError> {
    let matches = match fields.get("aud") {
        Some(Value::String(aud)) => aud == AUDIENCE,
        Some(Value::Array(auds)) if auds.len() > MAX_AUDIENCES => {
            return Err(fields.error("aud", FieldProblem::TooMany));
        }
        Some(Value::Array(auds)) => auds
            .iter()
            .any(|a| matches!(a, Value::String(aud) if aud == AUDIENCE)),
        _ => false,
    };
    if matches {
        Ok(())
    } else {
        Err(AuthError::WrongAudience)
    }
}

fn check_times(fields: &Fields<'_>, now_unix: u64) -> Result<i64, AuthError> {
    let now = i128::from(now_unix);
    let leeway = i128::from(CLOCK_LEEWAY_SECS);
    let expires_at = fields.int("exp")?;
    if now > i128::from(expires_at) + leeway {
        return Err(AuthError::Expired);
    }
    if fields
        .int_opt("nbf")?
        .is_some_and(|nbf| i128::from(nbf) > now + leeway)
    {
        return Err(AuthError::NotYetValid);
    }
    if fields
        .int_opt("iat")?
        .is_some_and(|iat| i128::from(iat) > now + leeway)
    {
        return Err(AuthError::IssuedInFuture);
    }
    Ok(expires_at)
}

fn parse_xuid(s: &str) -> Option<u64> {
    if s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: i64 = s.parse().ok()?;
    u64::try_from(value).ok().filter(|v| *v > 0)
}

fn valid_name(name: &str) -> bool {
    let chars = name.chars().count();
    (1..=MAX_NAME_CHARS).contains(&chars)
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && !name.contains("  ")
        && name
            .chars()
            .all(|c| c == ' ' || !(c.is_control() || c.is_whitespace() || is_invisible_format(c)))
}

fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{
        NOW, TestResult, b64url, claims, client_key_der_b64, compact, es384_key, es384_sign,
        rs256_token, test_jwks,
    };
    use base64ct::{Base64, Encoding};

    fn token_with(claims_json: &str) -> Result<String, Box<dyn std::error::Error>> {
        rs256_token(0, "A1", claims_json)
    }

    #[test]
    fn accepts_a_valid_token() -> TestResult {
        let signing = es384_key(7)?;
        let jwks = test_jwks()?;
        let token = token_with(&claims(&signing, NOW))?;
        let identity = verify_token(&token, &jwks, NOW)?;
        assert_eq!(identity.xuid, 2_535_400_000_000_001);
        assert_eq!(identity.name, "Steve Test");
        assert_eq!(identity.playfab_id.as_deref(), Some("ABCDEF0123456789"));
        assert_eq!(identity.title_id.as_deref(), Some("20CA2"));
        assert_eq!(identity.expires_at, i64::try_from(NOW)? + 3600);
        assert_eq!(
            *identity.client_key.public_key(),
            p384::PublicKey::from(signing.verifying_key())
        );
        Ok(())
    }

    #[test]
    fn rejects_a_forged_signature() -> TestResult {
        let jwks = test_jwks()?;
        let token = token_with(&claims(&es384_key(7)?, NOW))?;
        let (head, sig) = token.rsplit_once('.').ok_or("no dot")?;
        let mut raw = base64ct::Base64UrlUnpadded::decode_vec(sig)?;
        if let Some(b) = raw.get_mut(10) {
            *b ^= 0x01;
        }
        let forged = format!("{head}.{}", b64url(&raw));
        assert_eq!(
            verify_token(&forged, &jwks, NOW),
            Err(AuthError::BadSignature(Part::Token))
        );

        let (header, _) = head.split_once('.').ok_or("no dot")?;
        let tampered_claims = claims(&es384_key(7)?, NOW).replace("Steve Test", "Admin");
        let tampered = format!("{header}.{}.{sig}", b64url(tampered_claims.as_bytes()));
        assert_eq!(
            verify_token(&tampered, &jwks, NOW),
            Err(AuthError::BadSignature(Part::Token))
        );

        let other_key = rs256_token(1, "A1", &claims(&es384_key(7)?, NOW))?;
        assert_eq!(
            verify_token(&other_key, &jwks, NOW),
            Err(AuthError::BadSignature(Part::Token))
        );
        Ok(())
    }

    #[test]
    fn rejects_changed_or_missing_algorithm() -> TestResult {
        let jwks = test_jwks()?;
        let payload = claims(&es384_key(7)?, NOW);
        let real = token_with(&payload)?;
        let (_, rest) = real.split_once('.').ok_or("no dot")?;
        for header in [
            r#"{"alg":"none","kid":"A1"}"#,
            r#"{"alg":"HS256","kid":"A1"}"#,
            r#"{"alg":"ES384","kid":"A1"}"#,
            r#"{"alg":"RS512","kid":"A1"}"#,
            r#"{"alg":"PS256","kid":"A1"}"#,
            r#"{"kid":"A1"}"#,
        ] {
            let token = format!("{}.{rest}", b64url(header.as_bytes()));
            assert_eq!(
                verify_token(&token, &jwks, NOW),
                Err(AuthError::AlgorithmRefused(Part::Token)),
                "{header}"
            );
        }
        let unsigned = compact(r#"{"alg":"none"}"#, payload.as_bytes(), b"");
        assert_eq!(
            verify_token(&unsigned, &jwks, NOW),
            Err(AuthError::AlgorithmRefused(Part::Token))
        );
        Ok(())
    }

    #[test]
    fn rejects_unknown_or_missing_key_id() -> TestResult {
        let jwks = test_jwks()?;
        let payload = claims(&es384_key(7)?, NOW);
        let unknown = rs256_token(0, "ZZ", &payload)?;
        assert_eq!(
            verify_token(&unknown, &jwks, NOW),
            Err(AuthError::UnknownKeyId)
        );
        assert!(AuthError::UnknownKeyId.is_likely_benign());
        let unsigned = compact(r#"{"alg":"RS256"}"#, payload.as_bytes(), b"x");
        assert_eq!(
            verify_token(&unsigned, &jwks, NOW),
            Err(AuthError::field(Part::Token, "kid", FieldProblem::Missing))
        );
        Ok(())
    }

    #[test]
    fn rejects_wrong_issuer_and_audience() -> TestResult {
        let jwks = test_jwks()?;
        let payload = claims(&es384_key(7)?, NOW);
        let aud = format!(r#""aud":"{AUDIENCE}""#);
        let iss = format!(r#""iss":"{ISSUER}","#);
        for (from, to, expected) in [
            (
                ISSUER,
                "https://authorization.franchise.minecraft-services.net",
                AuthError::WrongIssuer,
            ),
            (ISSUER, "self", AuthError::WrongIssuer),
            (AUDIENCE, "api://other", AuthError::WrongAudience),
            (aud.as_str(), r#""aud":["x","y"]"#, AuthError::WrongAudience),
            (aud.as_str(), r#""aud":7"#, AuthError::WrongAudience),
            (iss.as_str(), "", AuthError::WrongIssuer),
        ] {
            let token = token_with(&payload.replacen(from, to, 1))?;
            assert_eq!(verify_token(&token, &jwks, NOW), Err(expected), "{to}");
        }
        let listed = payload.replace(&aud, &format!(r#""aud":["x","{AUDIENCE}"]"#));
        assert!(verify_token(&token_with(&listed)?, &jwks, NOW).is_ok());
        let crowded = payload.replace(
            &aud,
            &format!(r#""aud":[{}"{AUDIENCE}"]"#, r#""x","#.repeat(MAX_AUDIENCES)),
        );
        assert_eq!(
            verify_token(&token_with(&crowded)?, &jwks, NOW),
            Err(AuthError::field(Part::Token, "aud", FieldProblem::TooMany))
        );
        Ok(())
    }

    #[test]
    fn enforces_expiry_and_start_with_leeway() -> TestResult {
        let jwks = test_jwks()?;
        let token = token_with(&claims(&es384_key(7)?, NOW))?;
        let exp = NOW + 3600;
        assert!(verify_token(&token, &jwks, exp + CLOCK_LEEWAY_SECS).is_ok());
        assert_eq!(
            verify_token(&token, &jwks, exp + CLOCK_LEEWAY_SECS + 1),
            Err(AuthError::Expired)
        );
        assert!(AuthError::Expired.is_likely_benign());

        let future = token_with(&claims(&es384_key(7)?, NOW + 600))?;
        assert_eq!(
            verify_token(&future, &jwks, NOW),
            Err(AuthError::NotYetValid)
        );
        let slightly = token_with(&claims(&es384_key(7)?, NOW + CLOCK_LEEWAY_SECS))?;
        assert!(verify_token(&slightly, &jwks, NOW).is_ok());

        let payload = claims(&es384_key(7)?, NOW);
        let iat_only = payload
            .replacen(&format!(r#""nbf":{NOW},"#), "", 1)
            .replacen(
                &format!(r#""iat":{NOW}"#),
                &format!(r#""iat":{}"#, NOW + 600),
                1,
            );
        assert_eq!(
            verify_token(&token_with(&iat_only)?, &jwks, NOW),
            Err(AuthError::IssuedInFuture)
        );

        let no_exp = payload.replacen(&format!(r#""exp":{exp},"#), "", 1);
        assert_eq!(
            verify_token(&token_with(&no_exp)?, &jwks, NOW),
            Err(AuthError::field(Part::Token, "exp", FieldProblem::Missing))
        );
        let float_exp = payload.replacen(&format!(r#""exp":{exp}"#), r#""exp":1e12"#, 1);
        assert_eq!(
            verify_token(&token_with(&float_exp)?, &jwks, NOW),
            Err(AuthError::field(
                Part::Token,
                "exp",
                FieldProblem::WrongType
            ))
        );
        let old = payload.replacen(
            &format!(r#""exp":{exp}"#),
            r#""exp":-9223372036854775808"#,
            1,
        );
        assert_eq!(
            verify_token(&token_with(&old)?, &jwks, u64::MAX),
            Err(AuthError::Expired)
        );
        Ok(())
    }

    #[test]
    fn validates_identity_claims() -> TestResult {
        let jwks = test_jwks()?;
        let signing = es384_key(7)?;
        let payload = claims(&signing, NOW);
        let der = client_key_der_b64(&signing);
        for (from, to, field, problem) in [
            ("2535400000000001", "", "xid", FieldProblem::Invalid),
            (
                "2535400000000001",
                "02535400000000001",
                "xid",
                FieldProblem::Invalid,
            ),
            ("2535400000000001", "-1", "xid", FieldProblem::Invalid),
            (
                "2535400000000001",
                "9223372036854775808",
                "xid",
                FieldProblem::Invalid,
            ),
            (
                "2535400000000001",
                "25354000000000012345",
                "xid",
                FieldProblem::TooLong,
            ),
            ("Steve Test", "", "xname", FieldProblem::Invalid),
            ("Steve Test", " Steve", "xname", FieldProblem::Invalid),
            ("Steve Test", "Steve  Test", "xname", FieldProblem::Invalid),
            (
                "Steve Test",
                "Steve\u{202E}Test",
                "xname",
                FieldProblem::Invalid,
            ),
            ("Steve Test", "Steve\\tTest", "xname", FieldProblem::Invalid),
            (
                "Steve Test",
                "SeventeenCharName",
                "xname",
                FieldProblem::Invalid,
            ),
        ] {
            let token = token_with(&payload.replacen(from, to, 1))?;
            assert_eq!(
                verify_token(&token, &jwks, NOW),
                Err(AuthError::field(Part::Token, field, problem)),
                "{to}"
            );
        }
        let no_key = payload.replacen(&format!(r#""cpk":"{der}","#), "", 1);
        assert_eq!(
            verify_token(&token_with(&no_key)?, &jwks, NOW),
            Err(AuthError::field(Part::Token, "cpk", FieldProblem::Missing))
        );
        let bad_key = payload.replacen(&der, "AAAA", 1);
        assert_eq!(
            verify_token(&token_with(&bad_key)?, &jwks, NOW),
            Err(AuthError::InvalidClientKey)
        );
        let unicode = payload.replacen("Steve Test", "Ünïcødé 名前", 1);
        assert_eq!(
            verify_token(&token_with(&unicode)?, &jwks, NOW)?.name,
            "Ünïcødé 名前"
        );
        Ok(())
    }

    #[test]
    fn rejects_oversized_and_malformed_claims() -> TestResult {
        let jwks = test_jwks()?;
        assert_eq!(
            verify_token(&"a".repeat(MAX_TOKEN_LEN + 1), &jwks, NOW),
            Err(AuthError::TooLarge(Part::Token))
        );
        let not_json = rs256_token(0, "A1", "{\"exp\":")?;
        assert_eq!(
            verify_token(&not_json, &jwks, NOW),
            Err(AuthError::Json(
                Part::Token,
                crate::error::JsonError::UnexpectedEnd
            ))
        );
        let deep = format!(r#"{{"x":{}{}}}"#, "[".repeat(8), "]".repeat(8));
        assert_eq!(
            verify_token(&rs256_token(0, "A1", &deep)?, &jwks, NOW),
            Err(AuthError::Json(
                Part::Token,
                crate::error::JsonError::TooDeep
            ))
        );
        Ok(())
    }

    #[test]
    fn checks_unsigned_claims_for_fuzzing() -> TestResult {
        let payload = claims(&es384_key(7)?, NOW);
        assert_eq!(
            identity_from_json(payload.as_bytes(), NOW)?.name,
            "Steve Test"
        );
        assert_eq!(
            identity_from_json(b"[]", NOW),
            Err(AuthError::Json(
                Part::Token,
                crate::error::JsonError::NotAnObject
            ))
        );
        Ok(())
    }

    #[test]
    fn verifies_a_nethernet_assertion() -> TestResult {
        let jwks = test_jwks()?;
        let signing = es384_key(9)?;
        let token = token_with(&claims(&signing, NOW))?;
        let fingerprints = br#"{"fingerprint":[{"algorithm":"sha-256","digest":"AA:BB"}]}"#;
        let header = b64url(br#"{"alg":"ES384"}"#);
        let input = format!("{header}.{}", b64url(fingerprints));
        let detached = format!(
            "{header}..{}",
            b64url(&es384_sign(&signing, input.as_bytes()))
        );
        let inner = format!(r#"{{"fingerprints":"{detached}","token":"{token}"}}"#);
        let outer = format!(
            r#"{{"assertion":"{}","idp":{{"domain":"auth.example","protocol":"default"}}}}"#,
            inner.replace('"', "\\\"")
        );
        let identity = Base64::encode_string(outer.as_bytes());
        assert_eq!(
            verify_assertion(&identity, fingerprints, &jwks, NOW)?.xuid,
            2_535_400_000_000_001
        );
        assert_eq!(
            verify_assertion(identity.trim_end_matches('='), fingerprints, &jwks, NOW)?.name,
            "Steve Test"
        );
        assert_eq!(
            verify_assertion(&identity, b"{}", &jwks, NOW),
            Err(AuthError::BadSignature(Part::Assertion))
        );
        assert_eq!(
            verify_assertion(&identity, fingerprints, &jwks, NOW + 7200),
            Err(AuthError::Expired)
        );
        assert_eq!(
            verify_assertion("!!", fingerprints, &jwks, NOW),
            Err(AuthError::field(
                Part::Assertion,
                "a=identity",
                FieldProblem::Invalid
            ))
        );
        let no_token = Base64::encode_string(br#"{"assertion":"{\"fingerprints\":\"x\"}"}"#);
        assert_eq!(
            verify_assertion(&no_token, fingerprints, &jwks, NOW),
            Err(AuthError::field(
                Part::Assertion,
                "token",
                FieldProblem::Missing
            ))
        );
        Ok(())
    }
}
