#![forbid(unsafe_code)]

mod error {
    pub use lesslands_auth::JsonError;
}

mod limits {
    pub use lesslands_auth::limits::*;
}

#[allow(dead_code)]
mod json {
    pub(crate) fn members(o: &Object) -> &[(String, Value)] {
        &o.0
    }

    include!("../src/json.rs");
}

use json::{Limits, Value, members, parse};
use lesslands_auth::JsonError;
use lesslands_auth::limits::MAX_JSON_NUMBER_LEN;

const WIDE: Limits = Limits {
    max_depth: 16,
    max_values: 4096,
};
const TIGHT: Limits = Limits {
    max_depth: 4,
    max_values: 32,
};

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

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

fn ws(rng: &mut Rng, out: &mut String) {
    if rng.chance(20) {
        for _ in 0..rng.below(3) + 1 {
            out.push([' ', '\t', '\n', '\r'][rng.below(4)]);
        }
    }
}

fn random_char(rng: &mut Rng) -> char {
    match rng.below(8) {
        0 => char::from_u32(rng.below(0x20) as u32).unwrap_or('a'),
        1 => ['"', '\\', '/'][rng.below(3)],
        2 => char::from_u32(0x80 + rng.below(0x780) as u32).unwrap_or('é'),
        3 => char::from_u32(0x800 + rng.below(0xD000) as u32).unwrap_or('€'),
        4 => char::from_u32(0x1_0000 + rng.below(0x10_0000) as u32).unwrap_or('😀'),
        _ => char::from(b' ' + rng.below(95) as u8),
    }
}

fn push_string(rng: &mut Rng, out: &mut String) -> String {
    let mut value = String::new();
    out.push('"');
    for _ in 0..rng.below(12) {
        let c = random_char(rng);
        value.push(c);
        let code = u32::from(c);
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' if rng.chance(50) => out.push_str("\\/"),
            '\u{08}' if rng.chance(50) => out.push_str("\\b"),
            '\u{0C}' if rng.chance(50) => out.push_str("\\f"),
            '\n' if rng.chance(50) => out.push_str("\\n"),
            '\r' if rng.chance(50) => out.push_str("\\r"),
            '\t' if rng.chance(50) => out.push_str("\\t"),
            _ if code < 0x20 || rng.chance(15) => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    if rng.chance(50) {
                        out.push_str(&format!("\\u{unit:04x}"));
                    } else {
                        out.push_str(&format!("\\u{unit:04X}"));
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out.push('"');
    value
}

fn push_number(rng: &mut Rng, out: &mut String) {
    match rng.below(7) {
        0 => out.push_str(&(rng.next() as i64).to_string()),
        1 => out.push_str(&(rng.below(1000) as i64 - 500).to_string()),
        2 => out.push_str(&rng.next().to_string()),
        3 => {
            let f = f64::from_bits(rng.next()) % 1e6;
            out.push_str(&format!("{}", if f.is_finite() { f } else { 0.5 }));
        }
        4 => out.push_str(&format!(
            "{}{}.{}e{}{}",
            if rng.chance(50) { "-" } else { "" },
            rng.below(1000),
            rng.below(100_000),
            ["", "+", "-"][rng.below(3)],
            rng.below(300)
        )),
        5 => out.push_str(&format!("{}E{}", rng.below(10), rng.below(30))),
        _ => {
            let digits = 1 + rng.below(70);
            out.push(char::from(b'1' + rng.below(9) as u8));
            for _ in 1..digits {
                out.push(char::from(b'0' + rng.below(10) as u8));
            }
        }
    }
}

fn push_value(rng: &mut Rng, out: &mut String, depth: usize) {
    ws(rng, out);
    let container = depth < 7 && rng.chance(35);
    match (container, rng.below(6)) {
        (true, k) if k % 2 == 0 => {
            out.push('[');
            let n = rng.below(5);
            for i in 0..n {
                if i > 0 {
                    out.push(',');
                }
                push_value(rng, out, depth + 1);
            }
            ws(rng, out);
            out.push(']');
        }
        (true, _) => {
            out.push('{');
            let mut keys = Vec::new();
            for _ in 0..rng.below(5) {
                let mut member = String::new();
                ws(rng, &mut member);
                let key = push_string(rng, &mut member);
                if keys.contains(&key) {
                    continue;
                }
                keys.push(key);
                ws(rng, &mut member);
                member.push(':');
                push_value(rng, &mut member, depth + 1);
                if keys.len() > 1 {
                    out.push(',');
                }
                out.push_str(&member);
            }
            ws(rng, out);
            out.push('}');
        }
        (false, 0) => out.push_str("null"),
        (false, 1) => out.push_str(if rng.chance(50) { "true" } else { "false" }),
        (false, 2 | 3) => {
            push_string(rng, out);
        }
        _ => push_number(rng, out),
    }
    ws(rng, out);
}

fn ulps(a: f64, b: f64) -> u64 {
    if a == b {
        return 0;
    }
    let (x, y) = (a.to_bits() as i64, b.to_bits() as i64);
    if (x < 0) != (y < 0) {
        return u64::MAX;
    }
    x.abs_diff(y)
}

#[derive(Default)]
struct Stats {
    float_ulp_off: usize,
}

fn same(ours: &Value, theirs: &serde_json::Value, stats: &mut Stats) -> bool {
    use serde_json::Value as S;
    match (ours, theirs) {
        (Value::Null, S::Null) => true,
        (Value::Bool(a), S::Bool(b)) => a == b,
        (Value::String(a), S::String(b)) => a == b,
        (Value::Int(a), S::Number(n)) => {
            n.as_i64() == Some(*a) || (n.is_f64() && n.as_f64() == Some(*a as f64))
        }
        (Value::Float(a), S::Number(n)) => match n.as_f64() {
            Some(b) if *a == b => true,
            Some(b) if !n.is_f64() => *a == b,
            Some(b) if ulps(*a, b) <= 8 => {
                stats.float_ulp_off += 1;
                true
            }
            _ => false,
        },
        (Value::Array(a), S::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y, stats))
        }
        (Value::Object(a), S::Object(b)) => {
            let a = members(a);
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|w| same(v, w, stats)))
        }
        _ => false,
    }
}

fn depth_and_count(v: &serde_json::Value) -> (usize, usize) {
    use serde_json::Value as S;
    match v {
        S::Array(items) => items.iter().fold((1, 1), |(d, c), x| {
            let (xd, xc) = depth_and_count(x);
            (d.max(xd + 1), c + xc)
        }),
        S::Object(map) => map.values().fold((1, 1), |(d, c), x| {
            let (xd, xc) = depth_and_count(x);
            (d.max(xd + 1), c + xc)
        }),
        _ => (0, 1),
    }
}

fn has_long_number(input: &[u8]) -> bool {
    let mut run = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for &b in input {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        if b == b'"' {
            in_string = true;
            run = 0;
        } else if b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E') {
            run += 1;
            if run > MAX_JSON_NUMBER_LEN {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    BothAccept,
    BothReject,
    OursBound(JsonError),
}

fn compare(input: &[u8], limits: Limits, stats: &mut Stats) -> Outcome {
    let theirs = serde_json::from_slice::<serde_json::Value>(input);
    match (parse(input, limits), theirs) {
        (Ok(a), Ok(b)) => {
            assert!(
                same(&a, &b, stats),
                "values differ on {:?}: ours {a:?}, serde {b}",
                String::from_utf8_lossy(input)
            );
            Outcome::BothAccept
        }
        (Ok(a), Err(e)) => panic!(
            "ours accepts what serde_json rejects ({e}): {:?} -> {a:?}",
            String::from_utf8_lossy(input)
        ),
        (Err(_), Err(_)) => Outcome::BothReject,
        (Err(e), Ok(b)) => {
            let (depth, count) = depth_and_count(&b);
            let justified = match e {
                JsonError::TooDeep => depth > limits.max_depth,
                JsonError::TooManyValues => count > limits.max_values,
                JsonError::NumberOutOfRange => has_long_number(input),
                JsonError::DuplicateKey => true,
                _ => false,
            };
            assert!(
                justified,
                "ours rejects a document serde_json accepts with {e:?} (depth {depth}, values {count}): {:?}",
                String::from_utf8_lossy(input)
            );
            Outcome::OursBound(e)
        }
    }
}

#[test]
fn generated_documents_parse_to_the_same_values() {
    let mut rng = Rng(0x15_0000_0001);
    let mut stats = Stats::default();
    let mut accepted = 0;
    let mut bounded = 0;
    for _ in 0..6000 {
        let mut doc = String::new();
        push_value(&mut rng, &mut doc, 0);
        match compare(doc.as_bytes(), WIDE, &mut stats) {
            Outcome::BothAccept => accepted += 1,
            Outcome::OursBound(_) => bounded += 1,
            Outcome::BothReject => panic!("generator produced invalid JSON: {doc:?}"),
        }
        compare(doc.as_bytes(), TIGHT, &mut stats);
    }
    assert!(accepted > 5000, "{accepted} accepted, {bounded} bounded");
    assert!(
        stats.float_ulp_off * 5 < accepted,
        "{} floats off by a few ulps",
        stats.float_ulp_off
    );
}

#[test]
fn mutated_documents_never_disagree_outside_bounds() {
    let mut rng = Rng(0x15_0000_0002);
    let mut stats = Stats::default();
    let mut outcomes = [0usize; 3];
    const NOISE: &[u8] =
        b"{}[],:\"\\0123456789.eE+-truefalsenul \t\n\r\x00\x1f\x7f\xc3\xa9\xff\xed\xa0\x80";
    for _ in 0..20_000 {
        let mut doc = String::new();
        push_value(&mut rng, &mut doc, 0);
        let mut bytes = doc.into_bytes();
        for _ in 0..rng.below(3) + 1 {
            let at = rng.below(bytes.len() + 1);
            match rng.below(4) {
                0 if at < bytes.len() => {
                    bytes.remove(at);
                }
                1 if at < bytes.len() => bytes[at] = NOISE[rng.below(NOISE.len())],
                2 => bytes.truncate(at),
                _ => bytes.insert(at, NOISE[rng.below(NOISE.len())]),
            }
        }
        let outcome = compare(&bytes, WIDE, &mut stats);
        outcomes[match outcome {
            Outcome::BothAccept => 0,
            Outcome::BothReject => 1,
            Outcome::OursBound(_) => 2,
        }] += 1;
    }
    assert!(outcomes[0] > 1000 && outcomes[1] > 5000, "{outcomes:?}");
}

#[test]
fn handpicked_edge_cases() {
    let mut stats = Stats::default();
    for doc in [
        "0",
        "-0",
        "-0.0",
        "1E400",
        "-1e-400",
        "4.9e-324",
        "2.2250738585072011e-308",
        "1.7976931348623157e308",
        "1.7976931348623159e308",
        "9223372036854775807",
        "9223372036854775808",
        "-9223372036854775808",
        "-9223372036854775809",
        "18446744073709551615",
        "18446744073709551616",
        "0.1",
        "1e-7",
        "123456789012345678901234567890",
        "\"\\u0000\"",
        "\"\\uD834\\uDD1E\"",
        "\"\\ud834\\udd1e\"",
        "\"\\uDD1E\"",
        "\"\\uD834\"",
        "\"\\uD834\\u0041\"",
        "\"\u{7f}\"",
        "\"\u{2028}\u{2029}\"",
        "[1,]",
        "{\"a\":1,}",
        "[01]",
        "[.5]",
        "[5.]",
        "[-]",
        "[+1]",
        "[0x10]",
        "[Infinity]",
        "[NaN]",
        "[true false]",
        "\u{feff}[]",
        "[] ",
        " [] \n",
        "[]\u{0}",
        "{\"a\":1,\"a\":2}",
        "{\"a\":1,\"\\u0061\":2}",
        "[\"\t\"]",
        "'a'",
        "[1e+]",
        "[-01]",
    ] {
        let outcome = compare(doc.as_bytes(), WIDE, &mut stats);
        if doc.contains("\"a\":2") {
            assert_eq!(
                outcome,
                Outcome::OursBound(JsonError::DuplicateKey),
                "{doc:?}"
            );
        }
    }
    let long_zero = format!("0.{}1", "0".repeat(MAX_JSON_NUMBER_LEN));
    assert_eq!(
        compare(long_zero.as_bytes(), WIDE, &mut stats),
        Outcome::OursBound(JsonError::NumberOutOfRange)
    );
    let deep = format!("{}{}", "[".repeat(17), "]".repeat(17));
    assert_eq!(
        compare(deep.as_bytes(), WIDE, &mut stats),
        Outcome::OursBound(JsonError::TooDeep)
    );
    let very_deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    assert_eq!(
        compare(very_deep.as_bytes(), WIDE, &mut stats),
        Outcome::BothReject
    );
}
