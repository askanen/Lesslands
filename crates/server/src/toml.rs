use std::fmt;

pub const MAX_FILE_LEN: usize = 64 * 1024;
pub const MAX_LINE_LEN: usize = 4096;
pub const MAX_ENTRIES: usize = 512;
pub const MAX_TABLES: usize = 64;
pub const MAX_STRING_LEN: usize = 1024;
pub const MAX_NAME_LEN: usize = 64;
pub const MAX_NUMBER_LEN: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    String(String),
    Integer(i64),
    Float(f64),
    Boolean(bool),
}

impl Value {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::String(_) => "a string",
            Self::Integer(_) => "an integer",
            Self::Float(_) => "a float",
            Self::Boolean(_) => "a boolean",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub table: String,
    pub key: String,
    pub value: Value,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    TooLarge(usize),
    NotUtf8,
    LineTooLong(usize),
    TooManyEntries(usize),
    TooManyTables(usize),
    Syntax { line: usize, problem: &'static str },
    DuplicateKey { line: usize, key: String },
    DuplicateTable { line: usize, table: String },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge(len) => write!(f, "file of {len} bytes exceeds {MAX_FILE_LEN}"),
            Self::NotUtf8 => f.write_str("file is not UTF-8"),
            Self::LineTooLong(line) => {
                write!(f, "line {line}: longer than {MAX_LINE_LEN} bytes")
            }
            Self::TooManyEntries(line) => {
                write!(f, "line {line}: more than {MAX_ENTRIES} keys")
            }
            Self::TooManyTables(line) => {
                write!(f, "line {line}: more than {MAX_TABLES} tables")
            }
            Self::Syntax { line, problem } => write!(f, "line {line}: {problem}"),
            Self::DuplicateKey { line, key } => write!(f, "line {line}: duplicate key `{key}`"),
            Self::DuplicateTable { line, table } => {
                write!(f, "line {line}: duplicate table [{table}]")
            }
        }
    }
}

impl std::error::Error for ParseError {}

pub fn parse(input: &[u8]) -> Result<Vec<Entry>, ParseError> {
    if input.len() > MAX_FILE_LEN {
        return Err(ParseError::TooLarge(input.len()));
    }
    let text = std::str::from_utf8(input).map_err(|_| ParseError::NotUtf8)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut entries: Vec<Entry> = Vec::new();
    let mut tables: Vec<String> = Vec::new();
    let mut table = String::new();
    for (index, raw) in text.split('\n').enumerate() {
        let line = index.saturating_add(1);
        if raw.len() > MAX_LINE_LEN {
            return Err(ParseError::LineTooLong(line));
        }
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let content = raw.trim_matches(is_blank);
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        let syntax = |problem| ParseError::Syntax { line, problem };
        if let Some(header) = content.strip_prefix('[') {
            let name = table_header(header).map_err(syntax)?;
            if tables.contains(&name) {
                return Err(ParseError::DuplicateTable { line, table: name });
            }
            if tables.len() >= MAX_TABLES {
                return Err(ParseError::TooManyTables(line));
            }
            tables.push(name.clone());
            table = name;
            continue;
        }
        let (key, rest) = content
            .split_once('=')
            .ok_or(syntax("expected `key = value`"))?;
        let key = key.trim_matches(is_blank);
        if !valid_name(key) {
            return Err(syntax("invalid key"));
        }
        let value = value(rest.trim_start_matches(is_blank)).map_err(syntax)?;
        if entries.iter().any(|e| e.table == table && e.key == key) {
            return Err(ParseError::DuplicateKey {
                line,
                key: key.to_owned(),
            });
        }
        if entries.len() >= MAX_ENTRIES {
            return Err(ParseError::TooManyEntries(line));
        }
        entries.push(Entry {
            table: table.clone(),
            key: key.to_owned(),
            value,
            line,
        });
    }
    Ok(entries)
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn table_header(header: &str) -> Result<String, &'static str> {
    if header.starts_with('[') {
        return Err("arrays of tables are not supported");
    }
    let (name, rest) = header.split_once(']').ok_or("unclosed table header")?;
    if !only_comment(rest) {
        return Err("unexpected text after the table header");
    }
    let name = name.trim_matches(is_blank);
    if !name.split('.').all(valid_name) {
        return Err("invalid table name");
    }
    Ok(name.to_owned())
}

fn only_comment(rest: &str) -> bool {
    let rest = rest.trim_start_matches(is_blank);
    rest.is_empty() || rest.starts_with('#')
}

fn value(text: &str) -> Result<Value, &'static str> {
    if let Some(body) = text.strip_prefix('"') {
        let (s, rest) = basic_string(body)?;
        return finish(Value::String(s), rest);
    }
    if let Some(body) = text.strip_prefix('\'') {
        let (s, rest) = body.split_once('\'').ok_or("unclosed string")?;
        if s.len() > MAX_STRING_LEN {
            return Err("string too long");
        }
        if s.chars().any(|c| c.is_control() && c != '\t') {
            return Err("control character in a string");
        }
        return finish(Value::String(s.to_owned()), rest);
    }
    let end = text.find(['#', ' ', '\t']).unwrap_or(text.len());
    let (token, rest) = text.split_at(end);
    let parsed = match token {
        "" => return Err("missing value"),
        "true" => Value::Boolean(true),
        "false" => Value::Boolean(false),
        _ => number(token)?,
    };
    finish(parsed, rest)
}

fn finish(value: Value, rest: &str) -> Result<Value, &'static str> {
    if only_comment(rest) {
        Ok(value)
    } else {
        Err("unexpected text after the value")
    }
}

fn basic_string(body: &str) -> Result<(String, &str), &'static str> {
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, body.get(i + 1..).unwrap_or_default())),
            '\\' => {
                let (_, escape) = chars.next().ok_or("unclosed string")?;
                let decoded = match escape {
                    '"' => '"',
                    '\\' => '\\',
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'u' => unicode_escape(&mut chars, 4)?,
                    'U' => unicode_escape(&mut chars, 8)?,
                    _ => return Err("invalid escape in a string"),
                };
                out.push(decoded);
            }
            c if c.is_control() && c != '\t' => return Err("control character in a string"),
            c => out.push(c),
        }
        if out.len() > MAX_STRING_LEN {
            return Err("string too long");
        }
    }
    Err("unclosed string")
}

fn unicode_escape(
    chars: &mut std::str::CharIndices<'_>,
    digits: usize,
) -> Result<char, &'static str> {
    let mut code = 0u32;
    for _ in 0..digits {
        let (_, c) = chars.next().ok_or("unclosed string")?;
        let digit = c.to_digit(16).ok_or("invalid unicode escape")?;
        code = code.checked_mul(16).ok_or("invalid unicode escape")? | digit;
    }
    char::from_u32(code).ok_or("invalid unicode escape")
}

fn number(token: &str) -> Result<Value, &'static str> {
    if token.len() > MAX_NUMBER_LEN {
        return Err("number too long");
    }
    let unsigned = token.strip_prefix(['+', '-']).unwrap_or(token);
    let valid_underscores = !unsigned.starts_with('_')
        && !unsigned.ends_with('_')
        && !unsigned.contains("__")
        && !unsigned.contains("_.")
        && !unsigned.contains("._");
    if unsigned.is_empty() || !valid_underscores {
        return Err("invalid number");
    }
    let digits: String = token.chars().filter(|&c| c != '_').collect();
    let plain = unsigned.trim_start_matches(|c: char| c.is_ascii_digit() || c == '_');
    if plain.is_empty() {
        let leading_zero = unsigned.len() > 1 && unsigned.starts_with('0');
        if leading_zero {
            return Err("leading zeros are not allowed");
        }
        return digits
            .parse::<i64>()
            .map(Value::Integer)
            .map_err(|_| "integer out of range");
    }
    let float_chars = unsigned
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-' | b'_'));
    let starts_with_digit = unsigned.bytes().next().is_some_and(|b| b.is_ascii_digit());
    if !float_chars || !starts_with_digit {
        return Err("invalid value");
    }
    match digits.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(Value::Float(v)),
        _ => Err("invalid number"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(input: &str) -> Result<Value, ParseError> {
        let entries = parse(input.as_bytes())?;
        Ok(entries
            .into_iter()
            .next()
            .map(|e| e.value)
            .unwrap_or(Value::Boolean(false)))
    }

    #[test]
    fn parses_tables_and_values() -> Result<(), ParseError> {
        let input = "# comment\n\n[server]\nname = \"Less\\\"lands\" # trailing\nmax = 20\n\
                     [guard.movement]\nspeed = 1.5\nflag = true\npath = 'C:\\data'\n\r\n";
        let entries = parse(input.as_bytes())?;
        let flat: Vec<(&str, &str, &Value, usize)> = entries
            .iter()
            .map(|e| (e.table.as_str(), e.key.as_str(), &e.value, e.line))
            .collect();
        assert_eq!(
            flat,
            vec![
                ("server", "name", &Value::String("Less\"lands".into()), 4),
                ("server", "max", &Value::Integer(20), 5),
                ("guard.movement", "speed", &Value::Float(1.5), 7),
                ("guard.movement", "flag", &Value::Boolean(true), 8),
                (
                    "guard.movement",
                    "path",
                    &Value::String("C:\\data".into()),
                    9
                ),
            ]
        );
        Ok(())
    }

    #[test]
    fn parses_numbers() -> Result<(), ParseError> {
        assert_eq!(one("a = -42")?, Value::Integer(-42));
        assert_eq!(one("a = +1_000")?, Value::Integer(1000));
        assert_eq!(one("a = 0")?, Value::Integer(0));
        assert_eq!(one("a = 1e3")?, Value::Float(1000.0));
        assert_eq!(one("a = -0.5")?, Value::Float(-0.5));
        assert_eq!(
            one("a = \"\\u00e9\\U0001F600\"")?,
            Value::String("é😀".into())
        );
        Ok(())
    }

    #[test]
    fn rejects_bad_input() {
        for input in [
            "a",
            "a =",
            "= 1",
            "a b = 1",
            "a.b = 1",
            "a = 01",
            "a = 1__0",
            "a = _1",
            "a = 1_",
            "a = inf",
            "a = nan",
            "a = 1e999",
            "a = 9223372036854775808",
            "a = [1, 2]",
            "a = {b = 1}",
            "a = 1979-05-27",
            "a = \"open",
            "a = \"bad \\q escape\"",
            "a = \"\\uD800\"",
            "a = 'x' y",
            "a = 1 2",
            "a = TRUE",
            "[t",
            "[[t]]",
            "[t] x",
            "[a..b]",
            "[]",
            "a = \"tab\u{1}\"",
        ] {
            assert!(
                matches!(
                    parse(input.as_bytes()),
                    Err(ParseError::Syntax { line: 1, .. })
                ),
                "{input:?}"
            );
        }
    }

    #[test]
    fn rejects_duplicates_and_oversize() {
        assert_eq!(
            parse(b"a = 1\na = 2"),
            Err(ParseError::DuplicateKey {
                line: 2,
                key: "a".into()
            })
        );
        assert_eq!(
            parse(b"[t]\n[t]"),
            Err(ParseError::DuplicateTable {
                line: 2,
                table: "t".into()
            })
        );
        assert!(parse(b"[t]\na = 1\n[u]\na = 2").is_ok());
        assert_eq!(
            parse(&vec![b' '; MAX_FILE_LEN + 1]),
            Err(ParseError::TooLarge(MAX_FILE_LEN + 1))
        );
        assert_eq!(
            parse(format!("a = \"{}\"", "x".repeat(MAX_LINE_LEN)).as_bytes()),
            Err(ParseError::LineTooLong(1))
        );
        assert_eq!(
            parse(format!("a = \"{}\"", "x".repeat(MAX_STRING_LEN + 1)).as_bytes()),
            Err(ParseError::Syntax {
                line: 1,
                problem: "string too long"
            })
        );
        let many: String = (0..=MAX_ENTRIES).map(|i| format!("k{i} = 1\n")).collect();
        assert!(matches!(
            parse(many.as_bytes()),
            Err(ParseError::TooManyEntries(_))
        ));
        assert_eq!(parse(&[0xFF, 0xFE]), Err(ParseError::NotUtf8));
    }
}
