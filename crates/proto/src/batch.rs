use crate::io::{DecodeError, EncodeError, Reader, Writer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchLimits {
    pub max_packets: usize,
    pub max_packet_len: usize,
}

pub fn split(payload: &[u8], limits: BatchLimits) -> Result<Vec<&[u8]>, DecodeError> {
    let mut r = Reader::new(payload);
    let mut packets = Vec::new();
    while r.remaining() > 0 {
        if packets.len() == limits.max_packets {
            return Err(DecodeError::LengthTooLarge {
                len: packets.len() as u64 + 1,
                max: limits.max_packets,
            });
        }
        packets.push(r.byte_array(limits.max_packet_len)?);
    }
    Ok(packets)
}

pub fn join<'a, I>(packets: I) -> Result<Vec<u8>, EncodeError>
where
    I: IntoIterator<Item = &'a [u8]>,
{
    let mut w = Writer::new();
    for p in packets {
        w.byte_array(p)?;
    }
    Ok(w.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: BatchLimits = BatchLimits {
        max_packets: 4,
        max_packet_len: 8,
    };

    #[test]
    fn round_trip() {
        let packets: [&[u8]; 3] = [b"a", b"", b"hello"];
        let joined = join(packets);
        assert!(joined.is_ok());
        let joined = joined.unwrap_or_default();
        assert_eq!(split(&joined, LIMITS), Ok(packets.to_vec()));
    }

    #[test]
    fn too_many_packets() {
        let joined = join([b"x".as_slice(); 5]).unwrap_or_default();
        assert!(matches!(
            split(&joined, LIMITS),
            Err(DecodeError::LengthTooLarge { max: 4, .. })
        ));
    }

    #[test]
    fn packet_too_long() {
        let joined = join([[0u8; 9].as_slice()]).unwrap_or_default();
        assert!(matches!(
            split(&joined, LIMITS),
            Err(DecodeError::LengthTooLarge { len: 9, max: 8 })
        ));
    }
}
