use super::limits::{MAX_NBT_DEPTH, MAX_NBT_STRING_LEN};
use crate::io::{DecodeError, Reader};

const TAG_END: u8 = 0;
const TAG_BYTE: u8 = 1;
const TAG_SHORT: u8 = 2;
const TAG_INT: u8 = 3;
const TAG_LONG: u8 = 4;
const TAG_FLOAT: u8 = 5;
const TAG_DOUBLE: u8 = 6;
const TAG_BYTE_ARRAY: u8 = 7;
const TAG_STRING: u8 = 8;
const TAG_LIST: u8 = 9;
const TAG_COMPOUND: u8 = 10;
const TAG_INT_ARRAY: u8 = 11;
const TAG_LONG_ARRAY: u8 = 12;

pub(crate) fn read_network_nbt(r: &mut Reader<'_>, max_len: usize) -> Result<Vec<u8>, DecodeError> {
    let mut scan = Scan {
        r,
        out: Vec::new(),
        max_len,
    };
    match scan.byte()? {
        TAG_END => {}
        TAG_COMPOUND => {
            scan.string()?;
            scan.payload(TAG_COMPOUND, 0)?;
        }
        _ => return Err(DecodeError::InvalidValue("nbt root")),
    }
    Ok(scan.out)
}

struct Scan<'r, 'a> {
    r: &'r mut Reader<'a>,
    out: Vec<u8>,
    max_len: usize,
}

impl Scan<'_, '_> {
    fn take(&mut self, n: usize) -> Result<(), DecodeError> {
        let total = self.out.len().saturating_add(n);
        if total > self.max_len {
            return Err(DecodeError::LengthTooLarge {
                len: total as u64,
                max: self.max_len,
            });
        }
        let bytes = self.r.bytes(n)?;
        self.out.extend_from_slice(bytes);
        Ok(())
    }

    fn byte(&mut self) -> Result<u8, DecodeError> {
        if self.out.len() >= self.max_len {
            return Err(DecodeError::LengthTooLarge {
                len: self.out.len() as u64 + 1,
                max: self.max_len,
            });
        }
        let b = self.r.u8()?;
        self.out.push(b);
        Ok(b)
    }

    fn var_u64(&mut self, max_bytes: u32) -> Result<u64, DecodeError> {
        let mut value = 0u64;
        for i in 0..max_bytes {
            let b = self.byte()?;
            value |= u64::from(b & 0x7F) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DecodeError::VarIntTooLong)
    }

    fn length(&mut self) -> Result<usize, DecodeError> {
        let raw = self.var_u64(5)?;
        let zigzag = u32::try_from(raw).map_err(|_| DecodeError::VarIntTooLong)?;
        let len = ((zigzag >> 1) as i32) ^ -((zigzag & 1) as i32);
        usize::try_from(len).map_err(|_| DecodeError::InvalidValue("nbt length"))
    }

    fn string(&mut self) -> Result<(), DecodeError> {
        let raw = self.var_u64(5)?;
        let len = usize::try_from(raw).unwrap_or(usize::MAX);
        if len > MAX_NBT_STRING_LEN {
            return Err(DecodeError::LengthTooLarge {
                len: raw,
                max: MAX_NBT_STRING_LEN,
            });
        }
        self.take(len)
    }

    fn payload(&mut self, tag: u8, depth: usize) -> Result<(), DecodeError> {
        match tag {
            TAG_BYTE => self.take(1),
            TAG_SHORT => self.take(2),
            TAG_INT => self.var_u64(5).map(drop),
            TAG_LONG => self.var_u64(10).map(drop),
            TAG_FLOAT => self.take(4),
            TAG_DOUBLE => self.take(8),
            TAG_BYTE_ARRAY => {
                let n = self.length()?;
                self.take(n)
            }
            TAG_STRING => self.string(),
            TAG_LIST => {
                let depth = nested(depth)?;
                let element = self.byte()?;
                if element > TAG_LONG_ARRAY {
                    return Err(DecodeError::InvalidValue("nbt tag"));
                }
                let n = self.length()?;
                if element == TAG_END {
                    return match n {
                        0 => Ok(()),
                        _ => Err(DecodeError::InvalidValue("nbt list")),
                    };
                }
                for _ in 0..n {
                    self.payload(element, depth)?;
                }
                Ok(())
            }
            TAG_COMPOUND => {
                let depth = nested(depth)?;
                loop {
                    let child = self.byte()?;
                    if child == TAG_END {
                        return Ok(());
                    }
                    self.string()?;
                    self.payload(child, depth)?;
                }
            }
            TAG_INT_ARRAY => {
                let n = self.length()?;
                for _ in 0..n {
                    self.var_u64(5)?;
                }
                Ok(())
            }
            TAG_LONG_ARRAY => {
                let n = self.length()?;
                for _ in 0..n {
                    self.var_u64(10)?;
                }
                Ok(())
            }
            _ => Err(DecodeError::InvalidValue("nbt tag")),
        }
    }
}

fn nested(depth: usize) -> Result<usize, DecodeError> {
    if depth >= MAX_NBT_DEPTH {
        return Err(DecodeError::InvalidValue("nbt depth"));
    }
    Ok(depth + 1)
}

#[cfg(test)]
pub(crate) const EMPTY_COMPOUND: &[u8] = &[TAG_COMPOUND, 0, TAG_END];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::Writer;

    fn scan(bytes: &[u8], max: usize) -> Result<Vec<u8>, DecodeError> {
        let mut r = Reader::new(bytes);
        let out = read_network_nbt(&mut r, max)?;
        r.expect_end()?;
        Ok(out)
    }

    fn sample() -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(TAG_COMPOUND);
        w.var_u32(0);
        for (tag, name, body) in [
            (TAG_BYTE, "b", vec![1u8]),
            (TAG_SHORT, "s", vec![1, 2]),
            (TAG_INT, "i", vec![0xFF, 0x01]),
            (TAG_LONG, "l", vec![0x80, 0x01]),
            (TAG_FLOAT, "f", vec![0; 4]),
            (TAG_DOUBLE, "d", vec![0; 8]),
            (TAG_BYTE_ARRAY, "ba", vec![4, 9, 9]),
            (TAG_STRING, "str", vec![2, b'h', b'i']),
            (TAG_LIST, "li", vec![TAG_INT, 4, 1, 2]),
            (TAG_LIST, "le", vec![TAG_END, 0]),
            (TAG_INT_ARRAY, "ia", vec![2, 7]),
            (TAG_LONG_ARRAY, "la", vec![2, 7]),
            (TAG_COMPOUND, "c", vec![TAG_BYTE, 1, b'x', 5, TAG_END]),
        ] {
            w.u8(tag);
            assert_eq!(w.string(name), Ok(()));
            w.bytes(&body);
        }
        w.u8(TAG_END);
        w.into_inner()
    }

    #[test]
    fn every_tag_is_skipped_exactly() {
        let bytes = sample();
        assert_eq!(scan(&bytes, 1024), Ok(bytes.clone()));
        assert_eq!(scan(&[TAG_END], 1024), Ok(vec![TAG_END]));
        for cut in 0..bytes.len() {
            assert!(scan(bytes.get(..cut).unwrap_or_default(), 1024).is_err());
        }
    }

    #[test]
    fn length_cap_is_enforced() {
        let bytes = sample();
        assert!(matches!(
            scan(&bytes, bytes.len() - 1),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }

    #[test]
    fn depth_cap_is_enforced() {
        let nest = |levels: usize| {
            let mut v = vec![TAG_COMPOUND, 0];
            for _ in 0..levels {
                v.extend_from_slice(&[TAG_COMPOUND, 0]);
            }
            v.extend(std::iter::repeat_n(TAG_END, levels + 1));
            v
        };
        assert!(scan(&nest(MAX_NBT_DEPTH - 1), 4096).is_ok());
        assert_eq!(
            scan(&nest(MAX_NBT_DEPTH), 4096),
            Err(DecodeError::InvalidValue("nbt depth"))
        );
    }

    #[test]
    fn empty_list_of_unknown_tag_is_rejected() {
        assert_eq!(
            scan(&[TAG_COMPOUND, 0, TAG_LIST, 0, 13, 0, TAG_END], 64),
            Err(DecodeError::InvalidValue("nbt tag"))
        );
        assert!(
            scan(
                &[TAG_COMPOUND, 0, TAG_LIST, 0, TAG_LONG_ARRAY, 0, TAG_END],
                64
            )
            .is_ok()
        );
    }

    #[test]
    fn hostile_shapes_are_rejected() {
        assert_eq!(
            scan(
                &[
                    TAG_COMPOUND,
                    0,
                    TAG_LIST,
                    0,
                    TAG_END,
                    0xFE,
                    0xFF,
                    0xFF,
                    0xFF,
                    0x0F
                ],
                64
            ),
            Err(DecodeError::InvalidValue("nbt list"))
        );
        assert_eq!(
            scan(&[TAG_COMPOUND, 0, TAG_BYTE_ARRAY, 0, 0x01], 64),
            Err(DecodeError::InvalidValue("nbt length"))
        );
        assert_eq!(
            scan(&[TAG_COMPOUND, 0, 13, 0], 64),
            Err(DecodeError::InvalidValue("nbt tag"))
        );
        assert_eq!(
            scan(&[TAG_INT, 0], 64),
            Err(DecodeError::InvalidValue("nbt root"))
        );
        assert!(matches!(
            scan(&[TAG_COMPOUND, 0, TAG_STRING, 0, 0x80, 0x80, 0x02], 1 << 20),
            Err(DecodeError::LengthTooLarge { .. })
        ));
        assert!(matches!(
            scan(
                &[
                    TAG_COMPOUND,
                    0,
                    TAG_LIST,
                    0,
                    TAG_BYTE,
                    0xFE,
                    0xFF,
                    0xFF,
                    0xFF,
                    0x0F
                ],
                1 << 20
            ),
            Err(DecodeError::UnexpectedEnd { .. })
        ));
    }
}
