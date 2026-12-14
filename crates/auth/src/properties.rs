#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::collections::BTreeMap;
use std::sync::LazyLock;

use proptest::prelude::*;
use proptest::test_runner::Config;

use crate::b64;
use crate::client_data::{self, ClientData};
use crate::error::{JsonError, JwksError, Part};
use crate::json::{self, Limits, Object, Value};
use crate::jwks::Jwks;
use crate::jws;
use crate::key::ClientKey;
use crate::limits::*;
use crate::login::verify_login;
use crate::test_util::{
    NOW, b64url, claims, client_data_json, es384_key, es384_sign, rs256_token, test_jwks,
};
use crate::token::{self, verify_assertion, verify_token};

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

const LIMITS: Limits = Limits {
    max_depth: 6,
    max_values: 200,
};

fn blob(max: usize) -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..max)
}

fn flips() -> impl Strategy<Value = Vec<(usize, u8)>> {
    prop::collection::vec((any::<usize>(), any::<u8>()), 0..5)
}

fn mutate(bytes: &[u8], flips: &[(usize, u8)], cut: usize, insert: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for &(at, mask) in flips {
        if !out.is_empty() {
            let len = out.len();
            out[at % len] ^= mask;
        }
    }
    if cut.is_multiple_of(3) {
        out.truncate((cut / 3) % (bytes.len() + 1));
    }
    if cut % 3 == 1 && !insert.is_empty() {
        let at = (cut / 3) % (out.len() + 1);
        out.splice(at..at, insert.iter().copied());
    }
    out
}

fn finite_f64() -> impl Strategy<Value = f64> {
    any::<u64>()
        .prop_map(f64::from_bits)
        .prop_filter("finite", |v| v.is_finite())
}

fn key_text() -> impl Strategy<Value = String> {
    "\\PC{0,8}"
}

fn value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::Int),
        finite_f64().prop_map(Value::Float),
        "\\PC{0,12}".prop_map(Value::String),
        "[\u{0}-\u{1f}\"\\\\a-z]{0,6}".prop_map(Value::String),
    ];
    leaf.prop_recursive(4, 40, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            prop::collection::btree_map(key_text(), inner, 0..4)
                .prop_map(|m| Value::Object(Object::from_entries(m.into_iter().collect()))),
        ]
    })
}

fn quote(s: &str, ascii_only: bool, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c if ascii_only && !c.is_ascii() => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04X}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write(v: &Value, ascii_only: bool, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) => out.push_str(&format!("{f:e}")),
        Value::String(s) => quote(s, ascii_only, out),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, ascii_only, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, item)) in o.entries().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                quote(k, ascii_only, out);
                out.push(':');
                write(item, ascii_only, out);
            }
            out.push('}');
        }
    }
}

fn stats(v: &Value) -> (usize, usize) {
    match v {
        Value::Array(items) => items
            .iter()
            .map(stats)
            .fold((1, 1), |(count, depth), (c, d)| {
                (count + c, depth.max(d + 1))
            }),
        Value::Object(o) => o
            .entries()
            .map(|(_, v)| stats(v))
            .fold((1, 1), |(count, depth), (c, d)| {
                (count + c, depth.max(d + 1))
            }),
        _ => (1, 0),
    }
}

fn nested_arrays(levels: usize) -> String {
    format!("{}0{}", "[".repeat(levels), "]".repeat(levels))
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn json_parse_of_arbitrary_bytes_never_panics(data in blob(200)) {
        let _ = json::parse(&data, LIMITS);
        let _ = json::parse_object(&data, LIMITS);
        let _ = json::validate_object(&data, LIMITS);
    }

    #[test]
    fn json_parse_of_arbitrary_text_respects_the_limits(data in "[\\[\\]{}\":,0-9eE.+\\-tfnul \\\\ua-f]{0,120}") {
        if let Ok(v) = json::parse(data.as_bytes(), LIMITS) {
            let (count, depth) = stats(&v);
            prop_assert!(count <= LIMITS.max_values);
            prop_assert!(depth <= LIMITS.max_depth);
        }
    }

    #[test]
    fn json_round_trip(v in value(), ascii_only in any::<bool>(), padding in "[ \t\r\n]{0,3}") {
        let mut text = padding.clone();
        write(&v, ascii_only, &mut text);
        text.push_str(&padding);
        let (count, depth) = stats(&v);
        let parsed = json::parse(text.as_bytes(), LIMITS);
        if depth > LIMITS.max_depth {
            prop_assert_eq!(parsed, Err(JsonError::TooDeep));
        } else if count > LIMITS.max_values {
            prop_assert_eq!(parsed, Err(JsonError::TooManyValues));
        } else {
            prop_assert_eq!(parsed, Ok(v));
        }
    }

    #[test]
    fn json_parse_and_validate_agree_on_mutated_documents(
        v in value(),
        flips in flips(),
        cut in any::<usize>(),
        insert in prop::collection::vec(prop::sample::select(b"{}[]\",:\\ 0-.etfnu\"".to_vec()), 0..3),
    ) {
        let mut text = String::new();
        write(&Value::Object(Object::from_entries(vec![("a".into(), v)])), false, &mut text);
        let mutated = mutate(text.as_bytes(), &flips, cut, &insert);
        let parsed = json::parse_object(&mutated, LIMITS).map(drop);
        let validated = json::validate_object(&mutated, LIMITS);
        prop_assert_eq!(parsed, validated);
    }

    #[test]
    fn json_refuses_duplicate_keys_at_any_depth(
        keys in prop::collection::btree_set("[a-z]{1,4}", 1..4),
        pick in any::<usize>(),
        at in any::<usize>(),
        wrap in 0usize..3,
    ) {
        let keys: Vec<String> = keys.into_iter().collect();
        let duplicated = keys[pick % keys.len()].clone();
        let mut entries: Vec<String> = keys.iter().map(|k| format!("\"{k}\":1")).collect();
        let position = at % (entries.len() + 1);
        entries.insert(position, format!("\"{duplicated}\":[2]"));
        let inner = format!("{{{}}}", entries.join(","));
        let text = format!("{{\"w\":{}{inner}{}}}", "[".repeat(wrap), "]".repeat(wrap));
        prop_assert_eq!(json::parse(text.as_bytes(), LIMITS), Err(JsonError::DuplicateKey));
        prop_assert_eq!(json::parse_object(text.as_bytes(), LIMITS).map(drop), Err(JsonError::DuplicateKey));
        prop_assert_eq!(json::validate_object(text.as_bytes(), LIMITS), Err(JsonError::DuplicateKey));
    }

    #[test]
    fn json_bounds_the_nesting_depth(levels in 0usize..40, max_depth in 0usize..24) {
        let limits = Limits { max_depth, max_values: 1000 };
        let text = nested_arrays(levels);
        let parsed = json::parse(text.as_bytes(), limits);
        if levels <= max_depth {
            prop_assert!(parsed.is_ok());
        } else {
            prop_assert_eq!(parsed, Err(JsonError::TooDeep));
        }
        let objects = format!("{}0{}", "{\"a\":".repeat(levels), "}".repeat(levels));
        let parsed = json::parse(objects.as_bytes(), limits);
        if levels <= max_depth {
            prop_assert!(parsed.is_ok());
        } else {
            prop_assert_eq!(parsed, Err(JsonError::TooDeep));
        }
    }

    #[test]
    fn json_bounds_the_value_count(items in 0usize..300, max_values in 0usize..300) {
        let limits = Limits { max_depth: 4, max_values };
        let text = format!("[{}]", vec!["1"; items].join(","));
        let parsed = json::parse(text.as_bytes(), limits);
        if items < max_values {
            prop_assert!(parsed.is_ok());
        } else {
            prop_assert_eq!(parsed, Err(JsonError::TooManyValues));
        }
    }

    #[test]
    fn json_numbers_stay_finite_and_bounded(text in "-?[0-9]{1,40}(\\.[0-9]{1,40})?([eE][+-]?[0-9]{1,5})?") {
        match json::parse(text.as_bytes(), LIMITS) {
            Ok(Value::Float(f)) => prop_assert!(f.is_finite()),
            Ok(Value::Int(_)) => {}
            Ok(other) => prop_assert!(false, "unexpected value {:?}", other),
            Err(_) => {}
        }
    }

    #[test]
    fn base64_round_trip_and_bounds(data in blob(64), max in 0usize..80) {
        let url = b64url(&data);
        let parsed = b64::url(&url, max);
        if data.len() <= max {
            prop_assert_eq!(parsed, Ok(data.clone()));
        } else {
            prop_assert!(parsed.is_err());
        }
        let padded = base64ct_encode(&data);
        let parsed = b64::standard(&padded, max);
        if data.len() <= max {
            prop_assert_eq!(parsed, Ok(data.clone()));
            prop_assert_eq!(b64::standard_any_padding(&padded, max), Ok(data.clone()));
        } else {
            prop_assert!(parsed.is_err());
        }
    }

    #[test]
    fn base64_of_arbitrary_text_respects_the_cap(text in "\\PC{0,80}", max in 0usize..40) {
        for bytes in [
            b64::url(&text, max),
            b64::standard(&text, max),
            b64::standard_any_padding(&text, max),
        ]
        .into_iter()
        .flatten()
        {
            prop_assert!(bytes.len() <= max);
        }
    }

    #[test]
    fn jws_split_of_arbitrary_text_never_panics(token in "[A-Za-z0-9_\\-.=]{0,200}") {
        if let Ok(parts) = jws::split(&token, Part::Token) {
            prop_assert!(token.starts_with(parts.signing_input));
            prop_assert!(parts.signature.len() <= MAX_SIGNATURE_LEN);
        }
        let _ = jws::split_detached(&token, Part::Assertion);
    }

    #[test]
    fn client_data_never_panics_on_arbitrary_bytes(data in blob(300)) {
        let _ = client_data::from_json(&data);
        let _ = token::identity_from_json(&data, NOW);
    }

    #[test]
    fn verify_login_never_panics_on_arbitrary_bytes(data in blob(400)) {
        if let Some(jwks) = JWKS.as_ref() {
            let _ = verify_login(&data, jwks, NOW);
        }
    }

    #[test]
    fn verify_login_never_panics_on_well_framed_garbage(envelope in blob(200), data in blob(200)) {
        if let Some(jwks) = JWKS.as_ref() {
            let mut raw = Vec::new();
            for part in [&envelope, &data] {
                raw.extend_from_slice(&(part.len() as i32).to_le_bytes());
                raw.extend_from_slice(part);
            }
            let _ = verify_login(&raw, jwks, NOW);
        }
    }

    #[test]
    fn verify_token_and_assertion_never_panic_on_arbitrary_text(
        text in "[A-Za-z0-9_\\-.=+/{}\":,]{0,300}",
        fingerprints in blob(40),
    ) {
        if let Some(jwks) = JWKS.as_ref() {
            let _ = verify_token(&text, jwks, NOW);
            let _ = verify_assertion(&text, &fingerprints, jwks, NOW);
        }
    }

    #[test]
    fn client_key_claims_never_panic(text in "[A-Za-z0-9+/=]{0,200}") {
        let _ = ClientKey::from_claim(&Value::String(text));
    }
}

fn base64ct_encode(data: &[u8]) -> String {
    use base64ct::{Base64, Encoding};
    Base64::encode_string(data)
}

static JWKS: LazyLock<Option<Jwks>> = LazyLock::new(|| test_jwks().ok());

static LOGIN: LazyLock<Option<Vec<u8>>> = LazyLock::new(|| {
    let key = es384_key(21).ok()?;
    let token = rs256_token(0, "A1", &claims(&key, NOW)).ok()?;
    let input = format!(
        "{}.{}",
        b64url(br#"{"alg":"ES384","x5u":"MHYw"}"#),
        b64url(client_data_json(&[]).as_bytes())
    );
    let data = format!("{input}.{}", b64url(&es384_sign(&key, input.as_bytes())));
    let envelope = format!(
        r#"{{"AuthenticationType":0,"Certificate":"{{\"chain\":[\"a.b.c\"]}}","Token":"{token}"}}"#
    );
    let mut raw = Vec::new();
    for part in [envelope.as_bytes(), data.as_bytes()] {
        raw.extend_from_slice(&(part.len() as i32).to_le_bytes());
        raw.extend_from_slice(part);
    }
    Some(raw)
});

proptest! {
    #![proptest_config(config(16))]

    #[test]
    fn verify_login_survives_mutated_valid_logins(
        flips in flips(),
        cut in any::<usize>(),
        insert in blob(6),
    ) {
        if let (Some(jwks), Some(login)) = (JWKS.as_ref(), LOGIN.as_ref()) {
            let mutated = mutate(login, &flips, cut, &insert);
            let result = verify_login(&mutated, jwks, NOW);
            if mutated == *login {
                prop_assert!(result.is_ok());
            }
        }
    }
}

fn client_json_bounds(data: &ClientData) -> bool {
    let skin = &data.skin;
    let image_ok = |i: &client_data::SkinImage, max: usize| {
        i.width <= MAX_IMAGE_SIDE
            && i.height <= MAX_IMAGE_SIDE
            && i.data.len() == i.width as usize * i.height as usize * 4
            && i.data.len() <= max
    };
    data.game_version.len() <= MAX_GAME_VERSION_LEN
        && data.language_code.len() <= MAX_LANGUAGE_CODE_LEN
        && data.device_model.len() <= MAX_DEVICE_TEXT_LEN
        && data.server_address.len() <= MAX_SERVER_ADDRESS_LEN
        && skin.id.len() <= MAX_SKIN_TEXT_LEN
        && skin.geometry.len() <= MAX_SKIN_JSON_LEN
        && skin.resource_patch.len() <= MAX_SKIN_JSON_LEN
        && skin.animation_data.len() <= MAX_SKIN_ANIMATION_DATA_LEN * 2
        && image_ok(&skin.image, MAX_SKIN_IMAGE_LEN)
        && image_ok(&skin.cape, MAX_CAPE_IMAGE_LEN)
        && skin.animations.len() <= MAX_ANIMATIONS
        && skin.animations.iter().all(|a| {
            image_ok(&a.image, MAX_SKIN_IMAGE_LEN)
                && (0.0..=MAX_ANIMATION_FRAMES).contains(&f64::from(a.frames))
        })
        && skin.persona_pieces.len() <= MAX_PERSONA_PIECES
        && skin.piece_tint_colors.len() <= MAX_PIECE_TINT_COLORS
        && skin.piece_tint_colors.iter().all(|p| {
            p.colors.len() <= MAX_TINT_COLORS_PER_PIECE
                && p.colors.iter().all(|c| c.len() <= MAX_COLOR_LEN)
        })
}

fn scalar_text() -> impl Strategy<Value = String> {
    prop_oneof![
        any::<i64>().prop_map(|i| i.to_string()),
        finite_f64().prop_map(|f| format!("{f:e}")),
        Just("true".to_string()),
        Just("false".to_string()),
        Just("null".to_string()),
        "\\PC{0,24}".prop_map(|s| {
            let mut out = String::new();
            quote(&s, false, &mut out);
            out
        }),
        Just("[]".to_string()),
        Just("{}".to_string()),
    ]
}

const CLIENT_FIELDS: &[&str] = &[
    "ArmSize",
    "CapeData",
    "CapeId",
    "CapeImageHeight",
    "CapeImageWidth",
    "ClientRandomId",
    "CurrentInputMode",
    "DefaultInputMode",
    "DeviceId",
    "DeviceModel",
    "DeviceOS",
    "GameVersion",
    "GraphicsMode",
    "GuiScale",
    "LanguageCode",
    "MaxViewDistance",
    "MemoryTier",
    "PlatformOfflineId",
    "PlatformOnlineId",
    "PlatformType",
    "PlayFabId",
    "SelfSignedId",
    "ServerAddress",
    "SkinAnimationData",
    "SkinColor",
    "SkinData",
    "SkinGeometryData",
    "SkinId",
    "SkinImageHeight",
    "SkinImageWidth",
    "SkinResourcePatch",
    "UIProfile",
    "AnimatedImageData",
    "PersonaPieces",
    "PieceTintColors",
];

proptest! {
    #![proptest_config(config(128))]

    #[test]
    fn client_data_respects_its_bounds_under_field_overrides(
        overrides in prop::collection::vec((prop::sample::select(CLIENT_FIELDS.to_vec()), scalar_text()), 0..4),
    ) {
        let pairs: Vec<(&str, &str)> = overrides.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let json = client_data_json(&pairs);
        if let Ok(data) = client_data::from_json(json.as_bytes()) {
            prop_assert!(client_json_bounds(&data));
        }
    }

    #[test]
    fn client_data_respects_its_bounds_under_byte_mutation(
        flips in flips(),
        cut in any::<usize>(),
        insert in blob(4),
    ) {
        let json = client_data_json(&[]);
        let mutated = mutate(json.as_bytes(), &flips, cut, &insert);
        if let Ok(data) = client_data::from_json(&mutated) {
            prop_assert!(client_json_bounds(&data));
        }
    }

    #[test]
    fn identity_claims_respect_their_bounds_under_byte_mutation(
        flips in flips(),
        cut in any::<usize>(),
        insert in blob(4),
        now in prop_oneof![Just(NOW), any::<u64>()],
    ) {
        let key = es384_key(7).unwrap();
        let json = claims(&key, NOW);
        let mutated = mutate(json.as_bytes(), &flips, cut, &insert);
        if let Ok(identity) = token::identity_from_json(&mutated, now) {
            prop_assert!(identity.name.chars().count() <= MAX_NAME_CHARS);
            prop_assert!(identity.name.len() <= MAX_NAME_LEN);
            prop_assert!(identity.xuid > 0);
            prop_assert!(identity.playfab_id.as_ref().is_none_or(|p| p.len() <= MAX_PLAYFAB_ID_LEN));
            prop_assert!(identity.title_id.as_ref().is_none_or(|t| t.len() <= MAX_TITLE_ID_LEN));
            prop_assert!(i128::from(now) <= i128::from(identity.expires_at) + i128::from(CLOCK_LEEWAY_SECS));
        }
    }
}

fn kid() -> impl Strategy<Value = String> {
    "[!-~]{1,24}"
}

fn rsa_modulus() -> impl Strategy<Value = Vec<u8>> {
    (256usize..=512).prop_flat_map(|len| {
        (
            prop::collection::vec(any::<u8>(), len),
            0x80u8..=0xFF,
            any::<bool>(),
        )
            .prop_map(|(mut n, top, _)| {
                n[0] = top;
                let last = n.len() - 1;
                n[last] |= 1;
                n
            })
    })
}

fn exponent() -> impl Strategy<Value = Vec<u8>> {
    prop::sample::select(vec![
        vec![0x01, 0x00, 0x01],
        vec![0x11],
        vec![0x01, 0x01],
        vec![0x03],
    ])
}

fn rsa_entry(kid: &str, n: &[u8], e: &[u8]) -> String {
    let mut quoted = String::new();
    quote(kid, false, &mut quoted);
    format!(
        r#"{{"kty":"RSA","kid":{quoted},"use":"sig","n":"{}","e":"{}"}}"#,
        b64url(n),
        b64url(e)
    )
}

fn jwks_json(entries: &[String]) -> String {
    format!(r#"{{"keys":[{}]}}"#, entries.join(","))
}

fn jwks_with_ids() -> impl Strategy<Value = (Vec<String>, Vec<usize>, String)> {
    (
        prop::collection::btree_set(kid(), 1..5),
        prop::collection::vec((rsa_modulus(), exponent()), 5),
        prop::collection::vec(0usize..3, 0..4),
    )
        .prop_map(|(kids, keys, extras)| {
            let kids: Vec<String> = kids.into_iter().collect();
            let mut entries: Vec<String> = kids
                .iter()
                .zip(&keys)
                .map(|(k, (n, e))| rsa_entry(k, n, e))
                .collect();
            let mut positions = Vec::new();
            for (i, extra) in extras.iter().enumerate() {
                let entry = match extra {
                    0 => r#"{"kty":"EC","crv":"P-256","kid":"ec","x":"AA","y":"AA"}"#.to_string(),
                    1 => r#"{"kty":"RSA","use":"enc"}"#.to_string(),
                    _ => r#"{"kty":"oct"}"#.to_string(),
                };
                let at = (i * 7) % (entries.len() + 1);
                entries.insert(at, entry);
                positions.push(at);
            }
            (kids, positions, jwks_json(&entries))
        })
}

proptest! {
    #![proptest_config(config(64))]

    #[test]
    fn jwks_round_trip(case in jwks_with_ids()) {
        let (kids, _, json) = case;
        let jwks = Jwks::from_json(json.as_bytes()).unwrap();
        prop_assert_eq!(jwks.len(), kids.len());
        prop_assert_eq!(jwks.key_ids().map(str::to_owned).collect::<Vec<_>>(), kids);
    }

    #[test]
    fn jwks_refuses_a_duplicate_key_id(
        id in kid(),
        a in rsa_modulus(),
        b in rsa_modulus(),
        e in exponent(),
    ) {
        let json = jwks_json(&[rsa_entry(&id, &a, &e), rsa_entry(&id, &b, &e)]);
        prop_assert_eq!(Jwks::from_json(json.as_bytes()).map(drop), Err(JwksError::DuplicateKeyId));
    }

    #[test]
    fn jwks_refuses_too_many_entries_and_too_large_documents(extra in 1usize..8, pad in 1usize..64) {
        let entries = vec![r#"{"kty":"oct"}"#.to_string(); MAX_JWKS_KEYS + extra];
        prop_assert_eq!(
            Jwks::from_json(jwks_json(&entries).as_bytes()).map(drop),
            Err(JwksError::TooManyKeys)
        );
        let mut huge = jwks_json(&[]).into_bytes();
        huge.resize(MAX_JWKS_LEN + pad, b' ');
        prop_assert_eq!(Jwks::from_json(&huge).map(drop), Err(JwksError::TooLarge));
    }

    #[test]
    fn jwks_refuses_keys_outside_the_size_window(
        bits in prop_oneof![8usize..256, 513usize..520],
        e in exponent(),
        top in 0x80u8..=0xFF,
    ) {
        let mut n = vec![0xAB; bits];
        n[0] = top;
        let last = n.len() - 1;
        n[last] |= 1;
        let json = jwks_json(&[rsa_entry("k", &n, &e)]);
        prop_assert!(Jwks::from_json(json.as_bytes()).is_err());
    }

    #[test]
    fn jwks_from_mutated_documents_respects_its_bounds(
        case in jwks_with_ids(),
        flips in flips(),
        cut in any::<usize>(),
        insert in blob(5),
    ) {
        let (_, _, json) = case;
        let mutated = mutate(json.as_bytes(), &flips, cut, &insert);
        if let Ok(jwks) = Jwks::from_json(&mutated) {
            prop_assert!(!jwks.is_empty());
            prop_assert!(jwks.len() <= MAX_JWKS_KEYS);
            let ids: Vec<&str> = jwks.key_ids().collect();
            for (i, id) in ids.iter().enumerate() {
                prop_assert!(!id.is_empty() && id.len() <= MAX_KEY_ID_LEN);
                prop_assert!(id.bytes().all(|b| b.is_ascii_graphic()));
                prop_assert!(!ids[i + 1..].contains(id));
            }
        }
    }

    #[test]
    fn jwks_from_structured_garbage_never_panics(
        entries in prop::collection::vec(
            prop::collection::vec(
                (prop::sample::select(vec!["kty", "kid", "use", "n", "e", "alg"]), scalar_text()),
                0..6,
            ),
            0..5,
        ),
    ) {
        let rendered: Vec<String> = entries
            .iter()
            .map(|fields| {
                let mut seen = BTreeMap::new();
                for (k, v) in fields {
                    seen.insert(*k, v.clone());
                }
                let body: Vec<String> = seen.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
                format!("{{{}}}", body.join(","))
            })
            .collect();
        if let Ok(jwks) = Jwks::from_json(jwks_json(&rendered).as_bytes()) {
            prop_assert!(jwks.len() <= MAX_JWKS_KEYS);
        }
    }
}
