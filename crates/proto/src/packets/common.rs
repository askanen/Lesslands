use crate::io::{DecodeError, EncodeError, Reader, Writer};

macro_rules! wire_enum {
    ($name:ident : $repr:ty { $($variant:ident = $value:expr),* $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),*
        }

        impl $name {
            pub const fn to_raw(self) -> $repr {
                match self {
                    $(Self::$variant => $value),*
                }
            }

            pub fn from_raw(raw: $repr) -> Result<Self, $crate::io::DecodeError> {
                match raw {
                    $(v if v == $value => Ok(Self::$variant),)*
                    _ => Err($crate::io::DecodeError::InvalidValue(stringify!($name))),
                }
            }
        }
    };
}

pub(crate) use wire_enum;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            x: r.f32_le()?,
            y: r.f32_le()?,
        })
    }

    pub fn encode(&self, w: &mut Writer) {
        w.f32_le(self.x);
        w.f32_le(self.y);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            x: r.f32_le()?,
            y: r.f32_le()?,
            z: r.f32_le()?,
        })
    }

    pub fn encode(&self, w: &mut Writer) {
        w.f32_le(self.x);
        w.f32_le(self.y);
        w.f32_le(self.z);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            x: r.var_i32()?,
            y: r.var_i32()?,
            z: r.var_i32()?,
        })
    }

    pub fn encode(&self, w: &mut Writer) {
        w.var_i32(self.x);
        w.var_i32(self.y);
        w.var_i32(self.z);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            x: r.var_i32()?,
            z: r.var_i32()?,
        })
    }

    pub fn encode(&self, w: &mut Writer) {
        w.var_i32(self.x);
        w.var_i32(self.z);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Uuid(pub u128);

impl Uuid {
    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let high = r.u64_le()?;
        let low = r.u64_le()?;
        Ok(Self((u128::from(high) << 64) | u128::from(low)))
    }

    pub fn encode(&self, w: &mut Writer) {
        w.u64_le((self.0 >> 64) as u64);
        w.u64_le(self.0 as u64);
    }
}

pub(crate) fn read_string(r: &mut Reader<'_>, max: usize) -> Result<String, DecodeError> {
    Ok(r.string(max)?.to_owned())
}

pub(crate) fn read_bytes(r: &mut Reader<'_>, max: usize) -> Result<Vec<u8>, DecodeError> {
    Ok(r.byte_array(max)?.to_vec())
}

pub(crate) fn read_rest(r: &mut Reader<'_>, max: usize) -> Result<Vec<u8>, DecodeError> {
    let n = r.remaining();
    if n > max {
        return Err(DecodeError::LengthTooLarge { len: n as u64, max });
    }
    Ok(r.bytes(n)?.to_vec())
}

pub(crate) fn read_list<'a, T>(
    r: &mut Reader<'a>,
    max: usize,
    min_item_size: usize,
    mut item: impl FnMut(&mut Reader<'a>) -> Result<T, DecodeError>,
) -> Result<Vec<T>, DecodeError> {
    let n = r.list_len(max, min_item_size)?;
    read_items(r, n, &mut item)
}

pub(crate) fn read_list_u32_le<'a, T>(
    r: &mut Reader<'a>,
    max: usize,
    min_item_size: usize,
    mut item: impl FnMut(&mut Reader<'a>) -> Result<T, DecodeError>,
) -> Result<Vec<T>, DecodeError> {
    let len = r.u32_le()?;
    let n = match usize::try_from(len) {
        Ok(n) if n <= max => n,
        _ => {
            return Err(DecodeError::LengthTooLarge {
                len: u64::from(len),
                max,
            });
        }
    };
    let needed = n.saturating_mul(min_item_size);
    if needed > r.remaining() {
        return Err(DecodeError::UnexpectedEnd {
            needed,
            remaining: r.remaining(),
        });
    }
    read_items(r, n, &mut item)
}

fn read_items<'a, T>(
    r: &mut Reader<'a>,
    n: usize,
    item: &mut impl FnMut(&mut Reader<'a>) -> Result<T, DecodeError>,
) -> Result<Vec<T>, DecodeError> {
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(item(r)?);
    }
    Ok(out)
}

pub(crate) fn read_optional<'a, T>(
    r: &mut Reader<'a>,
    item: impl FnOnce(&mut Reader<'a>) -> Result<T, DecodeError>,
) -> Result<Option<T>, DecodeError> {
    if r.bool()? {
        item(r).map(Some)
    } else {
        Ok(None)
    }
}

pub(crate) fn write_list<T>(
    w: &mut Writer,
    items: &[T],
    mut item: impl FnMut(&mut Writer, &T) -> Result<(), EncodeError>,
) -> Result<(), EncodeError> {
    w.len_prefix(items.len())?;
    for x in items {
        item(w, x)?;
    }
    Ok(())
}

pub(crate) fn write_list_u32_le<T>(
    w: &mut Writer,
    items: &[T],
    mut item: impl FnMut(&mut Writer, &T) -> Result<(), EncodeError>,
) -> Result<(), EncodeError> {
    let len = u32::try_from(items.len()).map_err(|_| EncodeError::LengthTooLarge(items.len()))?;
    w.u32_le(len);
    for x in items {
        item(w, x)?;
    }
    Ok(())
}

pub(crate) fn write_optional<T: ?Sized>(
    w: &mut Writer,
    value: Option<&T>,
    item: impl FnOnce(&mut Writer, &T) -> Result<(), EncodeError>,
) -> Result<(), EncodeError> {
    match value {
        Some(v) => {
            w.bool(true);
            item(w, v)
        }
        None => {
            w.bool(false);
            Ok(())
        }
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    use crate::io::{Reader, Writer};
    use crate::packet::{Packet, decode_body};
    use std::fmt::Debug;

    pub fn encode<P: Packet>(p: &P) -> Vec<u8> {
        let mut w = Writer::new();
        assert_eq!(p.encode(&mut w), Ok(()));
        w.into_inner()
    }

    pub fn round_trip_open<P: Packet + PartialEq + Debug>(p: &P) -> Vec<u8> {
        let bytes = encode(p);
        assert_eq!(decode_body::<P>(&bytes).as_ref(), Ok(p));
        bytes
    }

    pub fn round_trip<P: Packet + PartialEq + Debug>(p: &P) -> Vec<u8> {
        let bytes = round_trip_open(p);
        for cut in 0..bytes.len() {
            let mut r = Reader::new(bytes.get(..cut).unwrap_or_default());
            assert!(P::decode(&mut r).is_err(), "prefix of {cut} bytes decoded");
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_halves_are_byte_reversed() {
        let id = Uuid(0x0011_2233_4455_6677_8899_aabb_ccdd_eeff);
        let mut w = Writer::new();
        id.encode(&mut w);
        let bytes = w.into_inner();
        assert_eq!(
            bytes,
            [
                0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x00, 0xff, 0xee, 0xdd, 0xcc, 0xbb, 0xaa,
                0x99, 0x88
            ]
        );
        assert_eq!(Uuid::decode(&mut Reader::new(&bytes)), Ok(id));
    }

    #[test]
    fn u32_le_list_is_bounded() {
        let mut w = Writer::new();
        w.u32_le(5);
        let bytes = w.into_inner();
        assert!(matches!(
            read_list_u32_le(&mut Reader::new(&bytes), 4, 1, |r| r.u8()),
            Err(DecodeError::LengthTooLarge { len: 5, max: 4 })
        ));
        assert!(matches!(
            read_list_u32_le(&mut Reader::new(&bytes), 8, 1, |r| r.u8()),
            Err(DecodeError::UnexpectedEnd { .. })
        ));
    }

    #[test]
    fn rest_is_bounded() {
        assert!(matches!(
            read_rest(&mut Reader::new(&[0; 5]), 4),
            Err(DecodeError::LengthTooLarge { len: 5, max: 4 })
        ));
    }
}
