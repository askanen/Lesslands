use crate::error::JsonError;
use crate::limits::MAX_JSON_NUMBER_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub(crate) max_depth: usize,
    pub(crate) max_values: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<Value>),
    Object(Object),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Object(Vec<(String, Value)>);

impl Object {
    #[cfg(test)]
    pub(crate) fn from_entries(members: Vec<(String, Value)>) -> Self {
        Self(members)
    }

    #[cfg(test)]
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.0.iter().map(|(k, v)| (k, v))
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
            .filter(|v| !matches!(v, Value::Null))
    }
}

pub(crate) fn parse(input: &[u8], limits: Limits) -> Result<Value, JsonError> {
    run(input, limits, true)
}

pub(crate) fn parse_object(input: &[u8], limits: Limits) -> Result<Object, JsonError> {
    match parse(input, limits)? {
        Value::Object(o) => Ok(o),
        _ => Err(JsonError::NotAnObject),
    }
}

pub(crate) fn validate_object(input: &[u8], limits: Limits) -> Result<(), JsonError> {
    match run(input, limits, false)? {
        Value::Object(_) => Ok(()),
        _ => Err(JsonError::NotAnObject),
    }
}

fn run(input: &[u8], limits: Limits, keep: bool) -> Result<Value, JsonError> {
    let text = std::str::from_utf8(input).map_err(|_| JsonError::NotUtf8)?;
    let mut p = Parser {
        text,
        bytes: text.as_bytes(),
        pos: 0,
        values: 0,
        limits,
        keep,
    };
    p.skip_ws();
    let value = p.value(0)?;
    p.skip_ws();
    if p.pos == p.bytes.len() {
        Ok(value)
    } else {
        Err(JsonError::TrailingCharacters)
    }
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
    values: usize,
    limits: Limits,
    keep: bool,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Result<u8, JsonError> {
        let b = self.peek().ok_or(JsonError::UnexpectedEnd)?;
        self.pos += 1;
        Ok(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn skip_digits(&mut self) {
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, JsonError> {
        self.values += 1;
        if self.values > self.limits.max_values {
            return Err(JsonError::TooManyValues);
        }
        match self.peek().ok_or(JsonError::UnexpectedEnd)? {
            b'{' => self.object(depth + 1),
            b'[' => self.array(depth + 1),
            b'"' => self.string().map(Value::String),
            b't' => self.literal(b"true", Value::Bool(true)),
            b'f' => self.literal(b"false", Value::Bool(false)),
            b'n' => self.literal(b"null", Value::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(JsonError::UnexpectedCharacter),
        }
    }

    fn enter(&mut self, depth: usize) -> Result<(), JsonError> {
        if depth > self.limits.max_depth {
            return Err(JsonError::TooDeep);
        }
        self.pos += 1;
        self.skip_ws();
        Ok(())
    }

    fn array(&mut self, depth: usize) -> Result<Value, JsonError> {
        self.enter(depth)?;
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            let item = self.value(depth)?;
            if self.keep {
                items.push(item);
            }
            self.skip_ws();
            match self.bump()? {
                b',' => self.skip_ws(),
                b']' => return Ok(Value::Array(items)),
                _ => return Err(JsonError::UnexpectedCharacter),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, JsonError> {
        self.enter(depth)?;
        let mut members = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Value::Object(Object(members)));
        }
        loop {
            if self.peek().ok_or(JsonError::UnexpectedEnd)? != b'"' {
                return Err(JsonError::UnexpectedCharacter);
            }
            let key = self.string()?;
            self.skip_ws();
            if self.bump()? != b':' {
                return Err(JsonError::UnexpectedCharacter);
            }
            self.skip_ws();
            let value = self.value(depth)?;
            members.push((key, if self.keep { value } else { Value::Null }));
            self.skip_ws();
            match self.bump()? {
                b',' => self.skip_ws(),
                b'}' => break,
                _ => return Err(JsonError::UnexpectedCharacter),
            }
        }
        if has_duplicate_keys(&members) {
            return Err(JsonError::DuplicateKey);
        }
        Ok(Value::Object(Object(members)))
    }

    fn literal(&mut self, word: &[u8], value: Value) -> Result<Value, JsonError> {
        let end = self.pos.saturating_add(word.len());
        match self.bytes.get(self.pos..end) {
            Some(found) if found == word => {
                self.pos = end;
                Ok(value)
            }
            Some(_) => Err(JsonError::UnexpectedCharacter),
            None => Err(JsonError::UnexpectedEnd),
        }
    }

    fn number(&mut self) -> Result<Value, JsonError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => self.skip_digits(),
            _ => return Err(JsonError::InvalidNumber),
        }
        let mut integer = true;
        if self.peek() == Some(b'.') {
            integer = false;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(JsonError::InvalidNumber);
            }
            self.skip_digits();
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            integer = false;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(JsonError::InvalidNumber);
            }
            self.skip_digits();
        }
        if self.pos - start > MAX_JSON_NUMBER_LEN {
            return Err(JsonError::NumberOutOfRange);
        }
        let lexeme = self
            .text
            .get(start..self.pos)
            .ok_or(JsonError::InvalidNumber)?;
        if integer && let Ok(i) = lexeme.parse::<i64>() {
            return Ok(Value::Int(i));
        }
        match lexeme.parse::<f64>() {
            Ok(f) if f.is_finite() => Ok(Value::Float(f)),
            _ => Err(JsonError::NumberOutOfRange),
        }
    }

    fn string(&mut self) -> Result<String, JsonError> {
        self.pos += 1;
        let mut out = String::new();
        loop {
            let start = self.pos;
            while let Some(b) = self.peek() {
                if b == b'"' || b == b'\\' || b < 0x20 {
                    break;
                }
                self.pos += 1;
            }
            out.push_str(
                self.text
                    .get(start..self.pos)
                    .ok_or(JsonError::UnexpectedEnd)?,
            );
            match self.bump()? {
                b'"' => return Ok(out),
                b'\\' => out.push(self.escape()?),
                _ => return Err(JsonError::ControlCharacter),
            }
        }
    }

    fn escape(&mut self) -> Result<char, JsonError> {
        Ok(match self.bump()? {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{08}',
            b'f' => '\u{0C}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => match self.hex4()? {
                high @ 0xD800..=0xDBFF => {
                    if self.bump()? != b'\\' || self.bump()? != b'u' {
                        return Err(JsonError::InvalidSurrogate);
                    }
                    let low = self.hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return Err(JsonError::InvalidSurrogate);
                    }
                    let code = 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00);
                    char::from_u32(code).ok_or(JsonError::InvalidSurrogate)?
                }
                0xDC00..=0xDFFF => return Err(JsonError::InvalidSurrogate),
                code => char::from_u32(code).ok_or(JsonError::InvalidEscape)?,
            },
            _ => return Err(JsonError::InvalidEscape),
        })
    }

    fn hex4(&mut self) -> Result<u32, JsonError> {
        let mut code = 0;
        for _ in 0..4 {
            let digit = char::from(self.bump()?)
                .to_digit(16)
                .ok_or(JsonError::InvalidEscape)?;
            code = code * 16 + digit;
        }
        Ok(code)
    }
}

fn has_duplicate_keys(members: &[(String, Value)]) -> bool {
    if members.len() < 2 {
        return false;
    }
    let mut keys: Vec<&str> = members.iter().map(|(k, _)| k.as_str()).collect();
    keys.sort_unstable();
    keys.windows(2).any(|w| matches!(w, [a, b] if a == b))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        max_depth: 4,
        max_values: 32,
    };

    fn parsed(s: &str) -> Result<Value, JsonError> {
        parse(s.as_bytes(), LIMITS)
    }

    fn obj(members: Vec<(&str, Value)>) -> Value {
        Value::Object(Object(
            members
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        ))
    }

    #[test]
    fn parses_scalars_and_containers() {
        assert_eq!(
            parsed(r#" {"a": [1, -2, 0.5, true, false, null], "b": {}, "c": "x"} "#),
            Ok(obj(vec![
                (
                    "a",
                    Value::Array(vec![
                        Value::Int(1),
                        Value::Int(-2),
                        Value::Float(0.5),
                        Value::Bool(true),
                        Value::Bool(false),
                        Value::Null,
                    ])
                ),
                ("b", obj(vec![])),
                ("c", Value::String("x".into())),
            ]))
        );
        assert_eq!(parsed("[]"), Ok(Value::Array(vec![])));
        assert_eq!(parsed("-0"), Ok(Value::Int(0)));
        assert_eq!(parsed("1e2"), Ok(Value::Float(100.0)));
        assert_eq!(
            parsed("12345678901234567890"),
            Ok(Value::Float(12_345_678_901_234_567_890.0))
        );
    }

    #[test]
    fn decodes_escapes() {
        assert_eq!(
            parsed(r#""a\"\\\/\b\f\n\r\té😀é""#),
            Ok(Value::String(
                "a\"\\/\u{8}\u{c}\n\r\t\u{e9}\u{1F600}é".into()
            ))
        );
        assert_eq!(parsed(r#""\ud83d""#), Err(JsonError::InvalidSurrogate));
        assert_eq!(parsed(r#""\ud83dx""#), Err(JsonError::InvalidSurrogate));
        assert_eq!(parsed(r#""\ude00""#), Err(JsonError::InvalidSurrogate));
        assert_eq!(parsed(r#""\ud83dA""#), Err(JsonError::InvalidSurrogate));
        assert_eq!(parsed(r#""\x""#), Err(JsonError::InvalidEscape));
        assert_eq!(parsed(r#""\u12g4""#), Err(JsonError::InvalidEscape));
        assert_eq!(parsed("\"a\u{1}\""), Err(JsonError::ControlCharacter));
    }

    #[test]
    fn rejects_malformed_documents() {
        for (input, error) in [
            ("", JsonError::UnexpectedEnd),
            ("{", JsonError::UnexpectedEnd),
            ("[1,", JsonError::UnexpectedEnd),
            (r#"{"a"}"#, JsonError::UnexpectedCharacter),
            (r#"{"a":1,}"#, JsonError::UnexpectedCharacter),
            ("[1,]", JsonError::UnexpectedCharacter),
            ("[1 2]", JsonError::UnexpectedCharacter),
            ("{1:2}", JsonError::UnexpectedCharacter),
            ("tru", JsonError::UnexpectedEnd),
            ("trux", JsonError::UnexpectedCharacter),
            ("01", JsonError::TrailingCharacters),
            ("1.", JsonError::InvalidNumber),
            ("-", JsonError::InvalidNumber),
            ("1e", JsonError::InvalidNumber),
            ("+1", JsonError::UnexpectedCharacter),
            ("1e400", JsonError::NumberOutOfRange),
            ("\"abc", JsonError::UnexpectedEnd),
            ("{} {}", JsonError::TrailingCharacters),
            (r#"{"a":1,"a":2}"#, JsonError::DuplicateKey),
            ("\u{feff}{}", JsonError::UnexpectedCharacter),
        ] {
            assert_eq!(parsed(input), Err(error), "{input:?}");
        }
        assert_eq!(parse(b"\"\xff\"", LIMITS), Err(JsonError::NotUtf8));
        let long = format!("[{}]", "1".repeat(MAX_JSON_NUMBER_LEN + 1));
        assert_eq!(parsed(&long), Err(JsonError::NumberOutOfRange));
    }

    #[test]
    fn bounds_depth_and_value_count() {
        assert!(parsed("[[[[1]]]]").is_ok());
        assert_eq!(parsed("[[[[[1]]]]]"), Err(JsonError::TooDeep));
        assert_eq!(
            parsed(r#"{"a":{"b":{"c":{"d":{}}}}}"#),
            Err(JsonError::TooDeep)
        );
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(parsed(&deep), Err(JsonError::TooDeep));
        let many = format!("[{}0]", "0,".repeat(31));
        assert_eq!(parsed(&many), Err(JsonError::TooManyValues));
        let fits = format!("[{}0]", "0,".repeat(30));
        assert!(parsed(&fits).is_ok());
    }

    #[test]
    fn object_lookup_skips_null() -> Result<(), JsonError> {
        let o = parse_object(br#"{"a":null,"b":2}"#, LIMITS)?;
        assert_eq!(o.get("a"), None);
        assert_eq!(o.get("b"), Some(&Value::Int(2)));
        assert_eq!(parse_object(b"[]", LIMITS), Err(JsonError::NotAnObject));
        Ok(())
    }

    #[test]
    fn validation_refuses_duplicate_keys_like_parsing() {
        for text in [
            br#"{"a":1,"a":2}"#.as_slice(),
            br#"{"w":[{"k":1,"k":[2]}]}"#.as_slice(),
        ] {
            assert_eq!(validate_object(text, LIMITS), Err(JsonError::DuplicateKey));
            assert_eq!(
                parse_object(text, LIMITS).map(drop),
                Err(JsonError::DuplicateKey)
            );
        }
    }

    #[test]
    fn validation_keeps_no_tree_but_checks_everything() {
        assert_eq!(validate_object(br#"{"a":[1,{"b":"c"}]}"#, LIMITS), Ok(()));
        assert_eq!(validate_object(b"[1]", LIMITS), Err(JsonError::NotAnObject));
        assert_eq!(
            validate_object(br#"{"a":[[[[1]]]]}"#, LIMITS),
            Err(JsonError::TooDeep)
        );
        assert_eq!(
            validate_object(br#"{"a":"\q"}"#, LIMITS),
            Err(JsonError::InvalidEscape)
        );
    }
}
