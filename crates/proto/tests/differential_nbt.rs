#![forbid(unsafe_code)]

mod io {
    pub use lesslands_proto::io::*;
}

mod limits {
    pub use lesslands_proto::packets::limits::*;
}

#[allow(dead_code)]
#[path = "../src/packets/nbt.rs"]
mod nbt;

use lesslands_proto::io::{DecodeError, Reader};
use lesslands_proto::packets::limits::{MAX_LARGE_NBT_LEN, MAX_NBT_DEPTH};
use serde_json::Value;

const DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/differential/nbt/"
);

fn load(name: &str) -> Vec<Value> {
    let path = format!("{DIR}{name}.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let file: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"));
    file.get("cases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| panic!("{path}: no cases"))
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex digit"))
        .collect()
}

struct Case {
    bytes: Vec<u8>,
    go_ok: bool,
    go_consumed: usize,
    go_error: String,
}

impl Case {
    fn from(v: &Value) -> Self {
        Self {
            bytes: hex(v["nbt"].as_str().expect("nbt")),
            go_ok: v["go_ok"].as_bool().expect("go_ok"),
            go_consumed: v["go_consumed"].as_u64().expect("go_consumed") as usize,
            go_error: v
                .get("go_error")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        }
    }
}

fn ours(bytes: &[u8]) -> Result<(Vec<u8>, usize), DecodeError> {
    let mut r = Reader::new(bytes);
    let out = nbt::read_network_nbt(&mut r, MAX_LARGE_NBT_LEN)?;
    Ok((out, bytes.len() - r.remaining()))
}

fn is_our_bound(e: &DecodeError) -> bool {
    matches!(e, DecodeError::InvalidValue("nbt depth"))
        || matches!(e, DecodeError::LengthTooLarge { .. })
}

#[test]
fn generated_documents_are_read_exactly() {
    let cases = load("documents");
    assert!(cases.len() > 100);
    let mut depth_bound = 0;
    for (n, v) in cases.iter().enumerate() {
        let c = Case::from(v);
        let depth = v["max_depth"].as_u64().expect("max_depth") as usize;
        match ours(&c.bytes) {
            Ok((out, consumed)) => {
                assert_eq!(out, c.bytes, "document {n}: span");
                assert_eq!(consumed, c.bytes.len(), "document {n}: consumed");
                if c.bytes != [0] {
                    assert!(
                        c.go_ok,
                        "document {n}: gophertunnel refused: {}",
                        c.go_error
                    );
                    assert_eq!(consumed, c.go_consumed, "document {n}");
                }
            }
            Err(e) => {
                assert_eq!(
                    e,
                    DecodeError::InvalidValue("nbt depth"),
                    "document {n}: {}",
                    c.go_error
                );
                assert!(depth > MAX_NBT_DEPTH, "document {n}: depth {depth}");
                depth_bound += 1;
            }
        }
    }
    assert!(depth_bound >= 2);
}

#[test]
fn lone_end_tag_root_is_accepted_by_us_only() {
    let c = load("documents")
        .iter()
        .map(Case::from)
        .find(|c| c.bytes == [0])
        .expect("lone TAG_End case");
    assert!(!c.go_ok);
    assert_eq!(ours(&c.bytes), Ok((vec![0], 1)));
}

#[test]
fn mutated_documents_get_the_same_verdict() {
    let cases = load("mutations");
    assert!(cases.len() >= 400);
    let (mut both_ok, mut both_err, mut bound) = (0, 0, 0);
    let mut divergences = Vec::new();
    for (n, v) in cases.iter().enumerate() {
        let c = Case::from(v);
        let kind = v["kind"].as_str().unwrap_or_default();
        match (ours(&c.bytes), c.go_ok) {
            (Ok((_, consumed)), true) if consumed == c.go_consumed => both_ok += 1,
            (Err(_), false) => both_err += 1,
            (Err(e), true) if is_our_bound(&e) => bound += 1,
            (ours, _) => divergences.push(format!(
                "mutation {n} ({kind}): ours {:?}, gophertunnel ok={} consumed={} {}",
                ours.map(|(_, c)| c),
                c.go_ok,
                c.go_consumed,
                c.go_error
            )),
        }
    }
    println!(
        "nbt mutations: {both_ok} accepted by both, {both_err} refused by both, {bound} refused by our bounds only"
    );
    assert!(
        divergences.is_empty(),
        "{} diverge:\n{}",
        divergences.len(),
        divergences.join("\n")
    );
    assert!(both_ok > 0 && both_err > 0);
}
