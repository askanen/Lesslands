const HEX: &[u8; 16] = b"0123456789abcdef";

pub(crate) fn push_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let b = u32::from(c) as usize;
                out.push_str("\\u00");
                out.extend(
                    [b >> 4, b & 0xF]
                        .iter()
                        .filter_map(|&n| HEX.get(n).map(|&h| char::from(h))),
                );
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::push_string;

    fn quoted(s: &str) -> String {
        let mut out = String::new();
        push_string(&mut out, s);
        out
    }

    #[test]
    fn escapes_minimally() {
        assert_eq!(quoted("plain"), "\"plain\"");
        assert_eq!(quoted("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(quoted("\n\r\t\u{08}\u{0C}"), "\"\\n\\r\\t\\b\\f\"");
        assert_eq!(quoted("\u{01}\u{1f}"), "\"\\u0001\\u001f\"");
        assert_eq!(quoted("é/€"), "\"é/€\"");
    }
}
