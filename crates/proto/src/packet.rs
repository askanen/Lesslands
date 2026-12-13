use crate::io::{DecodeError, EncodeError, Reader, Writer};

pub trait Packet: Sized {
    const ID: u32;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError>;

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub id: u32,
    pub sender_sub_client: u8,
    pub target_sub_client: u8,
}

impl Header {
    pub const fn new(id: u32) -> Self {
        Self {
            id,
            sender_sub_client: 0,
            target_sub_client: 0,
        }
    }

    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let v = r.var_u32()?;
        if v >> 14 != 0 {
            return Err(DecodeError::InvalidValue("packet header"));
        }
        Ok(Self {
            id: v & 0x3FF,
            sender_sub_client: ((v >> 10) & 0x3) as u8,
            target_sub_client: ((v >> 12) & 0x3) as u8,
        })
    }

    pub fn encode(&self, w: &mut Writer) {
        w.var_u32(
            (self.id & 0x3FF)
                | (u32::from(self.sender_sub_client & 0x3) << 10)
                | (u32::from(self.target_sub_client & 0x3) << 12),
        );
    }
}

pub fn encode_packet<P: Packet>(packet: &P, w: &mut Writer) -> Result<(), EncodeError> {
    Header::new(P::ID).encode(w);
    packet.encode(w)
}

pub fn decode_body<P: Packet>(body: &[u8]) -> Result<P, DecodeError> {
    let mut r = Reader::new(body);
    let packet = P::decode(&mut r)?;
    r.expect_end()?;
    Ok(packet)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_round_trip() {
        let h = Header {
            id: 0x90,
            sender_sub_client: 2,
            target_sub_client: 1,
        };
        let mut w = Writer::new();
        h.encode(&mut w);
        let bytes = w.into_inner();
        assert_eq!(Header::decode(&mut Reader::new(&bytes)), Ok(h));
    }

    #[test]
    fn header_rejects_high_bits() {
        let mut w = Writer::new();
        w.var_u32(1 << 14);
        let bytes = w.into_inner();
        assert_eq!(
            Header::decode(&mut Reader::new(&bytes)),
            Err(DecodeError::InvalidValue("packet header"))
        );
    }
}
