use std::collections::HashSet;
use std::fmt;

pub const MAX_DATA_LEN: usize = 8 * 1024 * 1024;
pub const MAX_DEPTH: usize = 64;
pub const MAX_NODES: usize = 1 << 20;
pub const MAX_STRING_LEN: usize = 32_767;

pub const TAG_END: u8 = 0;
pub const TAG_BYTE: u8 = 1;
pub const TAG_SHORT: u8 = 2;
pub const TAG_INT: u8 = 3;
pub const TAG_LONG: u8 = 4;
pub const TAG_FLOAT: u8 = 5;
pub const TAG_DOUBLE: u8 = 6;
pub const TAG_BYTE_ARRAY: u8 = 7;
pub const TAG_STRING: u8 = 8;
pub const TAG_LIST: u8 = 9;
pub const TAG_COMPOUND: u8 = 10;
pub const TAG_INT_ARRAY: u8 = 11;
pub const TAG_LONG_ARRAY: u8 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    BigEndian,
    LittleEndian,
    NetworkLittleEndian,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    Byte(u8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<u8>),
    String(Box<str>),
    List(u8, Vec<Tag>),
    Compound(Vec<(Box<str>, Tag)>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NbtError {
    TooLarge(usize),
    UnexpectedEnd,
    VarIntTooLong,
    StringTooLong(u64),
    InvalidUtf8,
    InvalidTag(u8),
    NegativeLength,
    MixedList,
    TooDeep,
    TooManyNodes,
    DuplicateKey,
    RootNotCompound,
    TrailingData,
}

impl fmt::Display for NbtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge(n) => write!(f, "nbt data of {n} bytes exceeds {MAX_DATA_LEN}"),
            Self::UnexpectedEnd => f.write_str("nbt data ends early"),
            Self::VarIntTooLong => f.write_str("nbt varint too long"),
            Self::StringTooLong(n) => write!(f, "nbt string of {n} bytes exceeds {MAX_STRING_LEN}"),
            Self::InvalidUtf8 => f.write_str("nbt string is not utf-8"),
            Self::InvalidTag(t) => write!(f, "invalid nbt tag {t}"),
            Self::NegativeLength => f.write_str("negative nbt length"),
            Self::MixedList => f.write_str("nbt list element does not match its type"),
            Self::TooDeep => write!(f, "nbt nesting deeper than {MAX_DEPTH}"),
            Self::TooManyNodes => write!(f, "more than {MAX_NODES} nbt tags"),
            Self::DuplicateKey => f.write_str("duplicate key in nbt compound"),
            Self::RootNotCompound => f.write_str("nbt root is not a compound"),
            Self::TrailingData => f.write_str("bytes after the nbt root"),
        }
    }
}

impl std::error::Error for NbtError {}

impl Tag {
    pub fn id(&self) -> u8 {
        match self {
            Self::Byte(_) => TAG_BYTE,
            Self::Short(_) => TAG_SHORT,
            Self::Int(_) => TAG_INT,
            Self::Long(_) => TAG_LONG,
            Self::Float(_) => TAG_FLOAT,
            Self::Double(_) => TAG_DOUBLE,
            Self::ByteArray(_) => TAG_BYTE_ARRAY,
            Self::String(_) => TAG_STRING,
            Self::List(..) => TAG_LIST,
            Self::Compound(_) => TAG_COMPOUND,
            Self::IntArray(_) => TAG_INT_ARRAY,
            Self::LongArray(_) => TAG_LONG_ARRAY,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Tag> {
        match self {
            Self::Compound(entries) => entries.iter().find(|(k, _)| &**k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn entries(&self) -> Option<&[(Box<str>, Tag)]> {
        match self {
            Self::Compound(entries) => Some(entries),
            _ => None,
        }
    }

    pub fn elements(&self) -> Option<&[Tag]> {
        match self {
            Self::List(_, items) => Some(items),
            _ => None,
        }
    }
}

struct Reader<'a> {
    rest: &'a [u8],
    encoding: Encoding,
    nodes: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], NbtError> {
        let head = self.rest.get(..n).ok_or(NbtError::UnexpectedEnd)?;
        self.rest = self.rest.get(n..).unwrap_or_default();
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], NbtError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, NbtError> {
        Ok(u8::from_le_bytes(self.array()?))
    }

    fn var_u64(&mut self, max_bytes: u32) -> Result<u64, NbtError> {
        let mut value = 0u64;
        for i in 0..max_bytes {
            let b = self.u8()?;
            value |= u64::from(b & 0x7F) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(NbtError::VarIntTooLong)
    }

    fn i16(&mut self) -> Result<i16, NbtError> {
        let b = self.array()?;
        Ok(match self.encoding {
            Encoding::BigEndian => i16::from_be_bytes(b),
            _ => i16::from_le_bytes(b),
        })
    }

    fn i32(&mut self) -> Result<i32, NbtError> {
        match self.encoding {
            Encoding::BigEndian => Ok(i32::from_be_bytes(self.array()?)),
            Encoding::LittleEndian => Ok(i32::from_le_bytes(self.array()?)),
            Encoding::NetworkLittleEndian => {
                let raw = u32::try_from(self.var_u64(5)?).map_err(|_| NbtError::VarIntTooLong)?;
                Ok(((raw >> 1) as i32) ^ -((raw & 1) as i32))
            }
        }
    }

    fn i64(&mut self) -> Result<i64, NbtError> {
        match self.encoding {
            Encoding::BigEndian => Ok(i64::from_be_bytes(self.array()?)),
            Encoding::LittleEndian => Ok(i64::from_le_bytes(self.array()?)),
            Encoding::NetworkLittleEndian => {
                let raw = self.var_u64(10)?;
                Ok(((raw >> 1) as i64) ^ -((raw & 1) as i64))
            }
        }
    }

    fn f32(&mut self) -> Result<f32, NbtError> {
        let b = self.array()?;
        Ok(match self.encoding {
            Encoding::BigEndian => f32::from_be_bytes(b),
            _ => f32::from_le_bytes(b),
        })
    }

    fn f64(&mut self) -> Result<f64, NbtError> {
        let b = self.array()?;
        Ok(match self.encoding {
            Encoding::BigEndian => f64::from_be_bytes(b),
            _ => f64::from_le_bytes(b),
        })
    }

    fn length(&mut self, min_element: usize) -> Result<usize, NbtError> {
        let n = usize::try_from(self.i32()?).map_err(|_| NbtError::NegativeLength)?;
        if n.saturating_mul(min_element) > self.rest.len() {
            return Err(NbtError::UnexpectedEnd);
        }
        Ok(n)
    }

    fn string(&mut self) -> Result<Box<str>, NbtError> {
        let len = match self.encoding {
            Encoding::BigEndian => u64::from(u16::from_be_bytes(self.array()?)),
            Encoding::LittleEndian => u64::from(u16::from_le_bytes(self.array()?)),
            Encoding::NetworkLittleEndian => self.var_u64(5)?,
        };
        let n = usize::try_from(len)
            .ok()
            .filter(|&n| n <= MAX_STRING_LEN)
            .ok_or(NbtError::StringTooLong(len))?;
        std::str::from_utf8(self.take(n)?)
            .map(Box::from)
            .map_err(|_| NbtError::InvalidUtf8)
    }

    fn count(&mut self) -> Result<(), NbtError> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(NbtError::TooManyNodes);
        }
        Ok(())
    }

    fn payload(&mut self, tag: u8, depth: usize) -> Result<Tag, NbtError> {
        self.count()?;
        Ok(match tag {
            TAG_BYTE => Tag::Byte(self.u8()?),
            TAG_SHORT => Tag::Short(self.i16()?),
            TAG_INT => Tag::Int(self.i32()?),
            TAG_LONG => Tag::Long(self.i64()?),
            TAG_FLOAT => Tag::Float(self.f32()?),
            TAG_DOUBLE => Tag::Double(self.f64()?),
            TAG_BYTE_ARRAY => {
                let n = self.length(1)?;
                Tag::ByteArray(self.take(n)?.to_vec())
            }
            TAG_STRING => Tag::String(self.string()?),
            TAG_LIST => {
                let depth = nested(depth)?;
                let element = self.u8()?;
                if element > TAG_LONG_ARRAY {
                    return Err(NbtError::InvalidTag(element));
                }
                let n = self.length(1)?;
                if element == TAG_END && n > 0 {
                    return Err(NbtError::InvalidTag(element));
                }
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    items.push(self.payload(element, depth)?);
                }
                Tag::List(element, items)
            }
            TAG_COMPOUND => {
                let depth = nested(depth)?;
                let mut entries = Vec::new();
                let mut keys = HashSet::new();
                loop {
                    let child = self.u8()?;
                    if child == TAG_END {
                        break;
                    }
                    let key = self.string()?;
                    if !keys.insert(key.clone()) {
                        return Err(NbtError::DuplicateKey);
                    }
                    let value = self.payload(child, depth)?;
                    entries.push((key, value));
                }
                Tag::Compound(entries)
            }
            TAG_INT_ARRAY => {
                let n = self.length(1)?;
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    items.push(self.i32()?);
                }
                Tag::IntArray(items)
            }
            TAG_LONG_ARRAY => {
                let n = self.length(1)?;
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    items.push(self.i64()?);
                }
                Tag::LongArray(items)
            }
            other => return Err(NbtError::InvalidTag(other)),
        })
    }
}

fn nested(depth: usize) -> Result<usize, NbtError> {
    if depth >= MAX_DEPTH {
        return Err(NbtError::TooDeep);
    }
    Ok(depth + 1)
}

pub fn read(data: &[u8], encoding: Encoding) -> Result<(Box<str>, Tag), NbtError> {
    if data.len() > MAX_DATA_LEN {
        return Err(NbtError::TooLarge(data.len()));
    }
    let mut r = Reader {
        rest: data,
        encoding,
        nodes: 0,
    };
    if r.u8()? != TAG_COMPOUND {
        return Err(NbtError::RootNotCompound);
    }
    let name = r.string()?;
    let root = r.payload(TAG_COMPOUND, 0)?;
    if !r.rest.is_empty() {
        return Err(NbtError::TrailingData);
    }
    Ok((name, root))
}

struct Writer {
    out: Vec<u8>,
    encoding: Encoding,
}

impl Writer {
    fn i16(&mut self, v: i16) {
        match self.encoding {
            Encoding::BigEndian => self.out.extend_from_slice(&v.to_be_bytes()),
            _ => self.out.extend_from_slice(&v.to_le_bytes()),
        }
    }

    fn var_u64(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.out.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.out.push(v as u8);
    }

    fn i32(&mut self, v: i32) {
        match self.encoding {
            Encoding::BigEndian => self.out.extend_from_slice(&v.to_be_bytes()),
            Encoding::LittleEndian => self.out.extend_from_slice(&v.to_le_bytes()),
            Encoding::NetworkLittleEndian => {
                self.var_u64(u64::from(((v << 1) ^ (v >> 31)) as u32));
            }
        }
    }

    fn i64(&mut self, v: i64) {
        match self.encoding {
            Encoding::BigEndian => self.out.extend_from_slice(&v.to_be_bytes()),
            Encoding::LittleEndian => self.out.extend_from_slice(&v.to_le_bytes()),
            Encoding::NetworkLittleEndian => self.var_u64(((v << 1) ^ (v >> 63)) as u64),
        }
    }

    fn f32(&mut self, v: f32) {
        match self.encoding {
            Encoding::BigEndian => self.out.extend_from_slice(&v.to_be_bytes()),
            _ => self.out.extend_from_slice(&v.to_le_bytes()),
        }
    }

    fn f64(&mut self, v: f64) {
        match self.encoding {
            Encoding::BigEndian => self.out.extend_from_slice(&v.to_be_bytes()),
            _ => self.out.extend_from_slice(&v.to_le_bytes()),
        }
    }

    fn length(&mut self, n: usize) -> Result<(), NbtError> {
        let n = i32::try_from(n).map_err(|_| NbtError::TooLarge(n))?;
        self.i32(n);
        Ok(())
    }

    fn string(&mut self, s: &str) -> Result<(), NbtError> {
        if s.len() > MAX_STRING_LEN {
            return Err(NbtError::StringTooLong(s.len() as u64));
        }
        match self.encoding {
            Encoding::BigEndian => self.out.extend_from_slice(&(s.len() as u16).to_be_bytes()),
            Encoding::LittleEndian => self.out.extend_from_slice(&(s.len() as u16).to_le_bytes()),
            Encoding::NetworkLittleEndian => self.var_u64(s.len() as u64),
        }
        self.out.extend_from_slice(s.as_bytes());
        Ok(())
    }

    fn payload(&mut self, tag: &Tag, depth: usize) -> Result<(), NbtError> {
        match tag {
            Tag::Byte(v) => self.out.push(*v),
            Tag::Short(v) => self.i16(*v),
            Tag::Int(v) => self.i32(*v),
            Tag::Long(v) => self.i64(*v),
            Tag::Float(v) => self.f32(*v),
            Tag::Double(v) => self.f64(*v),
            Tag::ByteArray(v) => {
                self.length(v.len())?;
                self.out.extend_from_slice(v);
            }
            Tag::String(v) => self.string(v)?,
            Tag::List(element, items) => {
                let depth = nested(depth)?;
                if *element > TAG_LONG_ARRAY || (*element == TAG_END && !items.is_empty()) {
                    return Err(NbtError::InvalidTag(*element));
                }
                self.out.push(*element);
                self.length(items.len())?;
                for item in items {
                    if item.id() != *element {
                        return Err(NbtError::MixedList);
                    }
                    self.payload(item, depth)?;
                }
            }
            Tag::Compound(entries) => {
                let depth = nested(depth)?;
                for (key, value) in entries {
                    self.out.push(value.id());
                    self.string(key)?;
                    self.payload(value, depth)?;
                }
                self.out.push(TAG_END);
            }
            Tag::IntArray(v) => {
                self.length(v.len())?;
                for x in v {
                    self.i32(*x);
                }
            }
            Tag::LongArray(v) => {
                self.length(v.len())?;
                for x in v {
                    self.i64(*x);
                }
            }
        }
        if self.out.len() > MAX_DATA_LEN {
            return Err(NbtError::TooLarge(self.out.len()));
        }
        Ok(())
    }
}

pub fn write(name: &str, root: &Tag, encoding: Encoding) -> Result<Vec<u8>, NbtError> {
    if !matches!(root, Tag::Compound(_)) {
        return Err(NbtError::RootNotCompound);
    }
    let mut w = Writer {
        out: Vec::new(),
        encoding,
    };
    w.out.push(TAG_COMPOUND);
    w.string(name)?;
    w.payload(root, 0)?;
    Ok(w.out)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )]

    use super::*;

    const ALL: [Encoding; 3] = [
        Encoding::BigEndian,
        Encoding::LittleEndian,
        Encoding::NetworkLittleEndian,
    ];

    fn sample() -> Tag {
        Tag::Compound(vec![
            ("b".into(), Tag::Byte(0xFF)),
            ("s".into(), Tag::Short(-2)),
            ("i".into(), Tag::Int(i32::MIN)),
            ("l".into(), Tag::Long(i64::MAX)),
            ("f".into(), Tag::Float(1.5)),
            ("d".into(), Tag::Double(-0.25)),
            ("ba".into(), Tag::ByteArray(vec![1, 2, 3])),
            ("str".into(), Tag::String("hé".into())),
            (
                "li".into(),
                Tag::List(TAG_INT, vec![Tag::Int(1), Tag::Int(-1)]),
            ),
            ("le".into(), Tag::List(TAG_END, vec![])),
            ("ia".into(), Tag::IntArray(vec![7, -7])),
            ("la".into(), Tag::LongArray(vec![7, -7])),
            (
                "c".into(),
                Tag::Compound(vec![("x".into(), Tag::String("y".into()))]),
            ),
        ])
    }

    #[test]
    fn every_encoding_round_trips_and_rejects_truncation() {
        for encoding in ALL {
            let bytes = write("root", &sample(), encoding).expect("write");
            assert_eq!(read(&bytes, encoding), Ok(("root".into(), sample())));
            for cut in 0..bytes.len() {
                assert!(read(bytes.get(..cut).unwrap_or_default(), encoding).is_err());
            }
            let mut long = bytes.clone();
            long.push(0);
            assert_eq!(read(&long, encoding), Err(NbtError::TrailingData));
        }
    }

    #[test]
    fn network_encoding_matches_known_bytes() {
        let tag = Tag::Compound(vec![("a".into(), Tag::Int(-1))]);
        assert_eq!(
            write("", &tag, Encoding::NetworkLittleEndian),
            Ok(vec![TAG_COMPOUND, 0, TAG_INT, 1, b'a', 1, TAG_END])
        );
        assert_eq!(
            write("", &tag, Encoding::BigEndian),
            Ok(vec![
                TAG_COMPOUND,
                0,
                0,
                TAG_INT,
                0,
                1,
                b'a',
                0xFF,
                0xFF,
                0xFF,
                0xFF,
                TAG_END
            ])
        );
    }

    #[test]
    fn hostile_shapes_are_rejected() {
        let net = Encoding::NetworkLittleEndian;
        assert_eq!(read(&[TAG_INT, 0], net), Err(NbtError::RootNotCompound));
        assert_eq!(
            read(&[TAG_COMPOUND, 0, TAG_LIST, 0, TAG_END, 2, TAG_END], net),
            Err(NbtError::InvalidTag(TAG_END))
        );
        assert_eq!(
            read(&[TAG_COMPOUND, 0, TAG_LIST, 0, 13, 0, TAG_END], net),
            Err(NbtError::InvalidTag(13))
        );
        assert_eq!(
            read(&[TAG_COMPOUND, 0, TAG_BYTE_ARRAY, 0, 1, TAG_END], net),
            Err(NbtError::NegativeLength)
        );
        assert_eq!(
            read(
                &[
                    TAG_COMPOUND,
                    0,
                    TAG_LIST,
                    0,
                    TAG_LONG,
                    0xFE,
                    0xFF,
                    0xFF,
                    0xFF,
                    0x0F
                ],
                net
            ),
            Err(NbtError::UnexpectedEnd)
        );
        assert_eq!(
            read(
                &[
                    TAG_COMPOUND,
                    0,
                    TAG_BYTE,
                    1,
                    b'k',
                    0,
                    TAG_BYTE,
                    1,
                    b'k',
                    0,
                    TAG_END
                ],
                net
            ),
            Err(NbtError::DuplicateKey)
        );
        assert_eq!(
            read(&[TAG_COMPOUND, 0, TAG_STRING, 0, 0x80, 0x80, 0x02], net),
            Err(NbtError::StringTooLong(32_768))
        );
        assert_eq!(
            read(&[TAG_COMPOUND, 0, TAG_COMPOUND, 2, 0xC0, 0xFF], net),
            Err(NbtError::InvalidUtf8)
        );
        let mut deep = vec![TAG_COMPOUND, 0];
        for _ in 0..MAX_DEPTH {
            deep.extend_from_slice(&[TAG_COMPOUND, 0]);
        }
        deep.extend(std::iter::repeat_n(TAG_END, MAX_DEPTH + 1));
        assert_eq!(read(&deep, net), Err(NbtError::TooDeep));
        assert_eq!(
            read(&vec![0; MAX_DATA_LEN + 1], net),
            Err(NbtError::TooLarge(MAX_DATA_LEN + 1))
        );
    }

    #[test]
    fn writer_rejects_inconsistent_trees() {
        let mixed = Tag::Compound(vec![("l".into(), Tag::List(TAG_INT, vec![Tag::Byte(1)]))]);
        assert_eq!(
            write("", &mixed, Encoding::NetworkLittleEndian),
            Err(NbtError::MixedList)
        );
        assert_eq!(
            write("", &Tag::Int(1), Encoding::NetworkLittleEndian),
            Err(NbtError::RootNotCompound)
        );
    }
}
