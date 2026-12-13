use std::fmt;
use std::str;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    UnexpectedEnd { needed: usize, remaining: usize },
    VarIntTooLong,
    LengthTooLarge { len: u64, max: usize },
    InvalidBool(u8),
    InvalidUtf8,
    TrailingBytes(usize),
    UnknownPacket(u32),
    InvalidValue(&'static str),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEnd { needed, remaining } => {
                write!(f, "needed {needed} bytes, {remaining} remaining")
            }
            Self::VarIntTooLong => f.write_str("varint too long"),
            Self::LengthTooLarge { len, max } => write!(f, "length {len} exceeds {max}"),
            Self::InvalidBool(b) => write!(f, "invalid bool byte {b:#04x}"),
            Self::InvalidUtf8 => f.write_str("invalid utf-8"),
            Self::TrailingBytes(n) => write!(f, "{n} trailing bytes"),
            Self::UnknownPacket(id) => write!(f, "unknown packet id {id}"),
            Self::InvalidValue(field) => write!(f, "invalid value for {field}"),
        }
    }
}

impl std::error::Error for DecodeError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    LengthTooLarge(usize),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LengthTooLarge(len) => write!(f, "length {len} does not fit in a u32"),
        }
    }
}

impl std::error::Error for EncodeError {}

pub struct Reader<'a> {
    rest: &'a [u8],
}

macro_rules! read_fixed {
    ($($name:ident, $ty:ty, $from:ident;)*) => {
        $(
            pub fn $name(&mut self) -> Result<$ty, DecodeError> {
                Ok(<$ty>::$from(self.array()?))
            }
        )*
    };
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { rest: buf }
    }

    pub fn remaining(&self) -> usize {
        self.rest.len()
    }

    pub fn expect_end(&self) -> Result<(), DecodeError> {
        match self.rest.len() {
            0 => Ok(()),
            n => Err(DecodeError::TrailingBytes(n)),
        }
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        if n > self.rest.len() {
            return Err(DecodeError::UnexpectedEnd {
                needed: n,
                remaining: self.rest.len(),
            });
        }
        let (head, tail) = self.rest.split_at(n);
        self.rest = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.bytes(N)?);
        Ok(out)
    }

    pub fn u8(&mut self) -> Result<u8, DecodeError> {
        let [b] = self.array::<1>()?;
        Ok(b)
    }

    pub fn bool(&mut self) -> Result<bool, DecodeError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            b => Err(DecodeError::InvalidBool(b)),
        }
    }

    read_fixed! {
        i8, i8, from_le_bytes;
        u16_le, u16, from_le_bytes;
        i16_le, i16, from_le_bytes;
        u32_le, u32, from_le_bytes;
        i32_le, i32, from_le_bytes;
        u64_le, u64, from_le_bytes;
        i64_le, i64, from_le_bytes;
        f32_le, f32, from_le_bytes;
        f64_le, f64, from_le_bytes;
        u16_be, u16, from_be_bytes;
        i32_be, i32, from_be_bytes;
        u64_be, u64, from_be_bytes;
    }

    pub fn var_u32(&mut self) -> Result<u32, DecodeError> {
        let mut value: u32 = 0;
        for i in 0..5u32 {
            let b = self.u8()?;
            if i == 4 && b & 0xF0 != 0 {
                return Err(DecodeError::VarIntTooLong);
            }
            value |= u32::from(b & 0x7F) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DecodeError::VarIntTooLong)
    }

    pub fn var_u64(&mut self) -> Result<u64, DecodeError> {
        let mut value: u64 = 0;
        for i in 0..10u32 {
            let b = self.u8()?;
            if i == 9 && b & 0xFE != 0 {
                return Err(DecodeError::VarIntTooLong);
            }
            value |= u64::from(b & 0x7F) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DecodeError::VarIntTooLong)
    }

    pub fn var_i32(&mut self) -> Result<i32, DecodeError> {
        let v = self.var_u32()?;
        Ok(((v >> 1) as i32) ^ -((v & 1) as i32))
    }

    pub fn var_i64(&mut self) -> Result<i64, DecodeError> {
        let v = self.var_u64()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }

    pub fn len_prefix(&mut self, max: usize) -> Result<usize, DecodeError> {
        let len = self.var_u32()?;
        match usize::try_from(len) {
            Ok(n) if n <= max => Ok(n),
            _ => Err(DecodeError::LengthTooLarge {
                len: u64::from(len),
                max,
            }),
        }
    }

    pub fn byte_array(&mut self, max: usize) -> Result<&'a [u8], DecodeError> {
        let n = self.len_prefix(max)?;
        self.bytes(n)
    }

    pub fn string(&mut self, max: usize) -> Result<&'a str, DecodeError> {
        str::from_utf8(self.byte_array(max)?).map_err(|_| DecodeError::InvalidUtf8)
    }

    pub fn list_len(&mut self, max: usize, min_item_size: usize) -> Result<usize, DecodeError> {
        let n = self.len_prefix(max)?;
        let needed = n.saturating_mul(min_item_size);
        if needed > self.rest.len() {
            return Err(DecodeError::UnexpectedEnd {
                needed,
                remaining: self.rest.len(),
            });
        }
        Ok(n)
    }
}

#[derive(Default)]
pub struct Writer {
    buf: Vec<u8>,
}

macro_rules! write_fixed {
    ($($name:ident, $ty:ty, $to:ident;)*) => {
        $(
            pub fn $name(&mut self, v: $ty) {
                self.buf.extend_from_slice(&v.$to());
            }
        )*
    };
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn into_inner(self) -> Vec<u8> {
        self.buf
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    write_fixed! {
        i8, i8, to_le_bytes;
        u16_le, u16, to_le_bytes;
        i16_le, i16, to_le_bytes;
        u32_le, u32, to_le_bytes;
        i32_le, i32, to_le_bytes;
        u64_le, u64, to_le_bytes;
        i64_le, i64, to_le_bytes;
        f32_le, f32, to_le_bytes;
        f64_le, f64, to_le_bytes;
        u16_be, u16, to_be_bytes;
        i32_be, i32, to_be_bytes;
        u64_be, u64, to_be_bytes;
    }

    pub fn var_u32(&mut self, mut v: u32) {
        while v >= 0x80 {
            self.buf.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }

    pub fn var_u64(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.buf.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }

    pub fn var_i32(&mut self, v: i32) {
        self.var_u32(((v << 1) ^ (v >> 31)) as u32);
    }

    pub fn var_i64(&mut self, v: i64) {
        self.var_u64(((v << 1) ^ (v >> 63)) as u64);
    }

    pub fn len_prefix(&mut self, len: usize) -> Result<(), EncodeError> {
        let len = u32::try_from(len).map_err(|_| EncodeError::LengthTooLarge(len))?;
        self.var_u32(len);
        Ok(())
    }

    pub fn byte_array(&mut self, b: &[u8]) -> Result<(), EncodeError> {
        self.len_prefix(b.len())?;
        self.bytes(b);
        Ok(())
    }

    pub fn string(&mut self, s: &str) -> Result<(), EncodeError> {
        self.byte_array(s.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn var_u32_round_trip() {
        for v in [0, 1, 127, 128, 300, 16_383, 16_384, u32::MAX] {
            let mut w = Writer::new();
            w.var_u32(v);
            let bytes = w.into_inner();
            let mut r = Reader::new(&bytes);
            assert_eq!(r.var_u32(), Ok(v));
            assert_eq!(r.expect_end(), Ok(()));
        }
    }

    #[test]
    fn var_i64_round_trip() {
        for v in [0, -1, 1, i64::MIN, i64::MAX, -300, 300] {
            let mut w = Writer::new();
            w.var_i64(v);
            let bytes = w.into_inner();
            assert_eq!(Reader::new(&bytes).var_i64(), Ok(v));
        }
    }

    #[test]
    fn zigzag_matches_protocol() {
        let mut w = Writer::new();
        w.var_i32(-1);
        w.var_i32(1);
        assert_eq!(w.as_slice(), &[0x01, 0x02]);
    }

    #[test]
    fn var_u32_rejects_overlong() {
        assert_eq!(
            Reader::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0x1F]).var_u32(),
            Err(DecodeError::VarIntTooLong)
        );
        assert_eq!(
            Reader::new(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01]).var_u32(),
            Err(DecodeError::VarIntTooLong)
        );
    }

    #[test]
    fn var_u64_rejects_overlong() {
        let bytes = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x02];
        assert_eq!(
            Reader::new(&bytes).var_u64(),
            Err(DecodeError::VarIntTooLong)
        );
    }

    #[test]
    fn truncated_input_is_an_error() {
        assert!(matches!(
            Reader::new(&[0x80]).var_u32(),
            Err(DecodeError::UnexpectedEnd { .. })
        ));
        assert!(matches!(
            Reader::new(&[1, 2, 3]).u32_le(),
            Err(DecodeError::UnexpectedEnd {
                needed: 4,
                remaining: 3
            })
        ));
    }

    #[test]
    fn string_bounds_and_utf8() {
        let mut w = Writer::new();
        assert_eq!(w.string("héllo"), Ok(()));
        let bytes = w.into_inner();
        assert_eq!(Reader::new(&bytes).string(16), Ok("héllo"));
        assert!(matches!(
            Reader::new(&bytes).string(3),
            Err(DecodeError::LengthTooLarge { len: 6, max: 3 })
        ));
        assert_eq!(
            Reader::new(&[2, 0xC3, 0x28]).string(16),
            Err(DecodeError::InvalidUtf8)
        );
    }

    #[test]
    fn huge_length_prefix_does_not_allocate() {
        let mut w = Writer::new();
        w.var_u32(u32::MAX);
        let bytes = w.into_inner();
        assert!(matches!(
            Reader::new(&bytes).byte_array(usize::MAX),
            Err(DecodeError::UnexpectedEnd { .. })
        ));
    }

    #[test]
    fn list_len_is_bounded_by_remaining_bytes() {
        let mut w = Writer::new();
        w.var_u32(1000);
        w.bytes(&[0; 10]);
        let bytes = w.into_inner();
        assert!(matches!(
            Reader::new(&bytes).list_len(5000, 4),
            Err(DecodeError::UnexpectedEnd { .. })
        ));
        assert_eq!(Reader::new(&bytes).list_len(5000, 0), Ok(1000));
    }

    #[test]
    fn bool_rejects_other_bytes() {
        assert_eq!(Reader::new(&[2]).bool(), Err(DecodeError::InvalidBool(2)));
    }

    #[test]
    fn trailing_bytes_are_reported() {
        let mut r = Reader::new(&[1, 2]);
        assert_eq!(r.u8(), Ok(1));
        assert_eq!(r.expect_end(), Err(DecodeError::TrailingBytes(1)));
    }
}
