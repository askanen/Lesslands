#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use lesslands_auth::{AuthError, Jwks, JwksError, Part, verify_login};
use serde_json::Value;

const VECTORS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/differential/login/vectors.json"
);

const DIVERGENT: &[&str] = &["valid_fractional_exp"];

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct Vectors {
    document: Value,
    key_sets: BTreeMap<String, Jwks>,
}

fn load() -> Result<Vectors, Box<dyn std::error::Error>> {
    let document: Value = serde_json::from_slice(&std::fs::read(VECTORS)?)?;
    let mut key_sets = BTreeMap::new();
    for (name, json) in document["jwks"].as_object().ok_or("no jwks")? {
        let json = json.as_str().ok_or("jwks is not a string")?;
        key_sets.insert(name.clone(), Jwks::from_json(json.as_bytes())?);
    }
    Ok(Vectors { document, key_sets })
}

fn part_name(part: Part) -> &'static str {
    match part {
        Part::ConnectionRequest => "framing",
        Part::Envelope => "envelope",
        Part::Token => "token",
        Part::ClientData | Part::SkinGeometry | Part::SkinResourcePatch => "client_data",
        Part::Assertion => "assertion",
    }
}

fn category(error: &AuthError) -> String {
    let token = "token";
    let (part, what) = match error {
        AuthError::TooLarge(p) | AuthError::Truncated(p) | AuthError::LengthOutOfRange(p) => {
            (part_name(*p), "framing".to_string())
        }
        AuthError::TrailingBytes(_) => ("framing", "framing".to_string()),
        AuthError::Json(p, _) => (part_name(*p), "malformed_json".to_string()),
        AuthError::Field { part, field, .. } => (part_name(*part), format!("field:{field}")),
        AuthError::AuthenticationTypeRefused => ("envelope", "auth_type".to_string()),
        AuthError::MalformedJws(p) => (part_name(*p), "malformed_jws".to_string()),
        AuthError::AlgorithmRefused(p) => (part_name(*p), "alg_refused".to_string()),
        AuthError::CriticalHeader(p) => (part_name(*p), "crit_header".to_string()),
        AuthError::BadSignature(p) => (part_name(*p), "bad_signature".to_string()),
        AuthError::UnknownKeyId => (token, "unknown_kid".to_string()),
        AuthError::WrongIssuer => (token, "wrong_issuer".to_string()),
        AuthError::WrongAudience => (token, "wrong_audience".to_string()),
        AuthError::Expired => (token, "expired".to_string()),
        AuthError::NotYetValid => (token, "not_yet_valid".to_string()),
        AuthError::IssuedInFuture => (token, "issued_in_future".to_string()),
        AuthError::InvalidClientKey => (token, "invalid_client_key".to_string()),
    };
    format!("{part}:{what}")
}

fn frame(envelope: &[u8], client_data: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut out = Vec::with_capacity(8 + envelope.len() + client_data.len());
    for part in [envelope, client_data] {
        out.extend_from_slice(&i32::try_from(part.len())?.to_le_bytes());
        out.extend_from_slice(part);
    }
    Ok(out)
}

fn check(vectors: &Vectors, vector: &Value) -> Result<(), String> {
    let field = |key: &str| {
        vector[key]
            .as_str()
            .ok_or_else(|| format!("vector field {key} missing"))
    };
    let name = field("name")?;
    let jwks = vectors
        .key_sets
        .get(field("jwks")?)
        .ok_or_else(|| format!("{name}: unknown key set"))?;
    let client_data = vectors.document["client_data"][field("client_data")?]
        .as_str()
        .ok_or_else(|| format!("{name}: unknown client data"))?;
    let now = vector["now"]
        .as_u64()
        .ok_or_else(|| format!("{name}: no now"))?;
    let raw = frame(field("envelope")?.as_bytes(), client_data.as_bytes())
        .map_err(|e| format!("{name}: {e}"))?;
    let outcome = verify_login(&raw, jwks, now);
    match (field("expect")?, outcome) {
        ("accept", Ok(login)) => {
            let identity = &vector["identity"];
            let xuid = identity["xuid"].as_str().unwrap_or_default();
            if login.identity.xuid.to_string() != xuid
                || Some(login.identity.name.as_str()) != identity["name"].as_str()
            {
                return Err(format!("{name}: accepted with the wrong identity"));
            }
            Ok(())
        }
        ("accept", Err(e)) => Err(format!(
            "{name}: expected accept, got {} ({e})",
            category(&e)
        )),
        ("reject", Ok(_)) => Err(format!("{name}: expected reject, got accept")),
        ("reject", Err(e)) => {
            let got = category(&e);
            let allowed: Vec<&str> = vector["reasons"]
                .as_array()
                .map(|r| r.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if allowed.contains(&got.as_str()) {
                Ok(())
            } else {
                Err(format!(
                    "{name}: rejected as {got} ({e}), expected one of {allowed:?}"
                ))
            }
        }
        (other, _) => Err(format!("{name}: unknown expectation {other}")),
    }
}

fn vector<'a>(vectors: &'a Vectors, name: &str) -> Result<&'a Value, String> {
    vectors.document["vectors"]
        .as_array()
        .and_then(|all| all.iter().find(|v| v["name"] == name))
        .ok_or_else(|| format!("no vector {name}"))
}

#[test]
fn login_verdicts_match_the_python_oracle() -> TestResult {
    let vectors = load()?;
    let all = vectors.document["vectors"].as_array().ok_or("no vectors")?;
    assert!(all.len() >= 60, "only {} vectors", all.len());
    let failures: Vec<String> = all
        .iter()
        .filter(|v| !DIVERGENT.iter().any(|d| v["name"] == *d))
        .filter_map(|v| check(&vectors, v).err())
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}

#[test]
fn key_set_verdicts_match_the_python_oracle() -> TestResult {
    let vectors = load()?;
    let cases = vectors.document["jwks_vectors"]
        .as_array()
        .ok_or("no jwks vectors")?;
    for case in cases {
        let name = case["name"].as_str().unwrap_or_default();
        let json = case["jwks"].as_str().ok_or("jwks is not a string")?;
        let loaded = Jwks::from_json(json.as_bytes());
        match (case["expect"].as_str(), &loaded) {
            (Some("accept"), Ok(_)) | (Some("reject"), Err(JwksError::WeakKey { .. })) => {}
            (Some("reject_or_skip_weak"), Ok(set)) => {
                assert!(set.key_ids().all(|kid| kid != "WEAK"), "{name}");
            }
            (Some("reject_or_skip_weak"), Err(JwksError::WeakKey { .. })) => {}
            (expect, got) => panic!("{name}: expected {expect:?}, got {got:?}"),
        }
    }
    Ok(())
}

#[test]
fn every_category_of_the_oracle_is_exercised() -> TestResult {
    let vectors = load()?;
    let all = vectors.document["vectors"].as_array().ok_or("no vectors")?;
    let reasons: Vec<&str> = all
        .iter()
        .filter_map(|v| v["reasons"].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    for needed in [
        "token:alg_refused",
        "token:unknown_kid",
        "token:bad_signature",
        "token:expired",
        "token:not_yet_valid",
        "token:wrong_audience",
        "token:wrong_issuer",
        "client_data:bad_signature",
        "client_data:alg_refused",
    ] {
        assert!(reasons.contains(&needed), "{needed}");
    }
    Ok(())
}

#[test]
#[ignore = "divergence: RFC 7519 NumericDate may be fractional, auth requires an integer exp"]
fn fractional_exp_is_accepted() -> TestResult {
    let vectors = load()?;
    check(&vectors, vector(&vectors, "valid_fractional_exp")?)?;
    Ok(())
}
