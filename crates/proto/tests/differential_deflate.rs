#![forbid(unsafe_code)]

use std::path::PathBuf;

use lesslands_proto::DecodeError;
use lesslands_proto::compression::{ALGORITHM_FLATE, compress, decompress};
use serde_json::Value;
use zune_inflate::{DeflateDecoder, DeflateOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const MAX: usize = 1 << 22;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn bytes(&mut self, len: usize, alphabet: usize) -> Vec<u8> {
        (0..len).map(|_| self.below(alphabet) as u8).collect()
    }
}

fn theirs(raw: &[u8]) -> Option<Vec<u8>> {
    let options = DeflateOptions::default().set_limit(MAX);
    DeflateDecoder::new_with_options(raw, options)
        .decode_deflate()
        .ok()
}

fn ours(raw: &[u8], max_len: usize) -> Result<Vec<u8>, DecodeError> {
    let mut message = Vec::with_capacity(raw.len() + 1);
    message.push(ALGORITHM_FLATE);
    message.extend_from_slice(raw);
    decompress(&message, max_len).map(|c| c.into_owned())
}

fn unhex(s: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(2) {
        return Err("odd hex".into());
    }
    b.chunks(2)
        .map(|p| {
            let t = std::str::from_utf8(p)?;
            Ok(u8::from_str_radix(t, 16)?)
        })
        .collect()
}

fn vectors() -> Result<Value, Box<dyn std::error::Error>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data/differential/deflate/zlib.json");
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

fn str_field<'a>(v: &'a Value, key: &str) -> Result<&'a str, Box<dyn std::error::Error>> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing {key}").into())
}

#[test]
fn python_zlib_streams_inflate_identically() -> TestResult {
    let doc = vectors()?;
    let inputs = doc.get("inputs").ok_or("inputs")?;
    let valid = doc.get("valid").and_then(Value::as_array).ok_or("valid")?;
    assert!(valid.len() > 250);
    for case in valid {
        let name = str_field(case, "name")?;
        let expected = unhex(str_field(inputs, str_field(case, "input")?)?)?;
        let raw = unhex(str_field(case, "deflated")?)?;
        assert_eq!(
            ours(&raw, MAX).as_deref(),
            Ok(expected.as_slice()),
            "{name}"
        );
        assert_eq!(theirs(&raw).as_deref(), Some(expected.as_slice()), "{name}");
        assert_eq!(
            ours(&raw, expected.len()).as_deref(),
            Ok(expected.as_slice()),
            "{name}: exact cap"
        );
        if let Some(below) = expected.len().checked_sub(1) {
            assert!(
                matches!(ours(&raw, below), Err(DecodeError::LengthTooLarge { .. })),
                "{name}: cap minus one"
            );
        }
    }
    Ok(())
}

#[test]
fn python_malformed_streams_are_rejected() -> TestResult {
    let doc = vectors()?;
    let invalid = doc
        .get("invalid")
        .and_then(Value::as_array)
        .ok_or("invalid")?;
    assert!(!invalid.is_empty());
    let mut zune_accepts = Vec::new();
    for case in invalid {
        let name = str_field(case, "name")?;
        let raw = unhex(str_field(case, "deflated")?)?;
        assert_eq!(
            ours(&raw, MAX),
            Err(DecodeError::InvalidValue("deflate stream")),
            "{name}"
        );
        if theirs(&raw).is_some() {
            zune_accepts.push(name);
        }
    }
    assert_eq!(
        zune_accepts,
        ["invalid distance code (found by the mutation test)"],
        "zune-inflate accepts an invalid distance code that zlib and miniz_oxide reject"
    );
    Ok(())
}

#[test]
fn mutated_streams_match_python_zlib() -> TestResult {
    let doc = vectors()?;
    let mutated = doc
        .get("mutated")
        .and_then(Value::as_array)
        .ok_or("mutated")?;
    let mut accepted = 0;
    for (i, case) in mutated.iter().enumerate() {
        let raw = unhex(str_field(case, "deflated")?)?;
        let expected = match case.get("inflated").and_then(Value::as_str) {
            Some(hex) => Some(unhex(hex)?),
            None => None,
        };
        accepted += usize::from(expected.is_some());
        assert_eq!(ours(&raw, MAX).ok(), expected, "mutated case {i}");
    }
    assert!(accepted > 50 && mutated.len() - accepted > 50);
    Ok(())
}

#[test]
fn our_compressor_output_inflates_with_zune() {
    let mut rng = Rng(0xD1FF_0001);
    let mut cases = 0;
    for round in 0..400 {
        let len = match round % 5 {
            0 => rng.below(64),
            1 => rng.below(4096),
            2 => 256 + rng.below(30_000),
            3 => 65_000 + rng.below(8_000),
            _ => rng.below(1024),
        };
        let alphabet = [1, 2, 4, 16, 256][rng.below(5)];
        let mut body = rng.bytes(len, alphabet);
        if round % 7 == 0 && body.len() > 100 {
            let copy = body[..50].to_vec();
            body.extend_from_slice(&copy);
        }
        for level in [0u8, 1, 6, 9, 10] {
            let message = compress(&body, 1, level);
            if body.is_empty() {
                continue;
            }
            assert_eq!(message.first(), Some(&ALGORITHM_FLATE));
            let raw = &message[1..];
            assert_eq!(
                theirs(raw).as_deref(),
                Some(body.as_slice()),
                "round {round} level {level}"
            );
            assert_eq!(
                decompress(&message, body.len()).map(|c| c.into_owned()),
                Ok(body.clone())
            );
            cases += 1;
        }
    }
    assert!(cases > 1900);
}

#[test]
fn mutated_streams_accepted_by_us_inflate_identically_with_zune() {
    let mut rng = Rng(0xD1FF_0002);
    let mut agree_ok = 0usize;
    let mut agree_err = 0usize;
    let mut only_zune = 0usize;
    for round in 0..4000 {
        let len = rng.below(2048);
        let body = rng.bytes(len, [2, 8, 256][round % 3]);
        let level = [0u8, 1, 6, 9][rng.below(4)];
        let message = compress(&body, 1, level);
        let mut raw = message.get(1..).unwrap_or_default().to_vec();
        if raw.is_empty() {
            continue;
        }
        match rng.below(3) {
            0 => {
                let at = rng.below(raw.len());
                raw[at] ^= 1 << rng.below(8);
            }
            1 => raw.truncate(rng.below(raw.len())),
            _ => {
                let at = rng.below(raw.len());
                raw[at] = rng.next() as u8;
            }
        }
        if raw.is_empty() {
            continue;
        }
        match (ours(&raw, MAX).ok(), theirs(&raw)) {
            (Some(a), b) => {
                assert_eq!(Some(a), b, "round {round}: {raw:02x?}");
                agree_ok += 1;
            }
            (None, None) => agree_err += 1,
            (None, Some(_)) => only_zune += 1,
        }
    }
    assert!(agree_ok > 100 && agree_err > 100, "{agree_ok} {agree_err}");
    assert!(
        only_zune * 50 < agree_err,
        "{only_zune} streams accepted by zune only"
    );
}

#[test]
fn trailing_bytes_after_the_final_block() {
    let body = b"trailing data after the final block".repeat(20);
    let message = compress(&body, 1, 6);
    let mut raw = message[1..].to_vec();
    raw.extend_from_slice(&[0xAB, 0xCD, 0xEF]);
    assert_eq!(ours(&raw, MAX).ok(), theirs(&raw));
}
