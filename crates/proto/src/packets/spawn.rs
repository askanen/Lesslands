use super::common::{read_optional, wire_enum, write_optional};
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestChunkRadius {
    pub chunk_radius: i32,
    pub max_chunk_radius: u8,
}

impl Packet for RequestChunkRadius {
    const ID: u32 = 69;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            chunk_radius: r.var_i32()?,
            max_chunk_radius: r.u8()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.chunk_radius);
        w.u8(self.max_chunk_radius);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkRadiusUpdated {
    pub chunk_radius: i32,
}

impl Packet for ChunkRadiusUpdated {
    const ID: u32 = 70;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            chunk_radius: r.var_i32()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.chunk_radius);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetLocalPlayerAsInitialised {
    pub entity_runtime_id: u64,
}

impl Packet for SetLocalPlayerAsInitialised {
    const ID: u32 = 113;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_runtime_id: r.var_u64()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u64(self.entity_runtime_id);
        Ok(())
    }
}

wire_enum!(LoadingScreenType: i32 {
    Unknown = 0,
    Start = 1,
    End = 2,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerboundLoadingScreen {
    pub screen_type: LoadingScreenType,
    pub loading_screen_id: Option<u32>,
}

impl Packet for ServerboundLoadingScreen {
    const ID: u32 = 312;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            screen_type: LoadingScreenType::from_raw(r.var_i32()?)?,
            loading_screen_id: read_optional(r, |r| r.u32_le())?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.screen_type.to_raw());
        write_optional(w, self.loading_screen_id.as_ref(), |w, id| {
            w.u32_le(*id);
            Ok(())
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetTime {
    pub time: i32,
}

impl Packet for SetTime {
    const ID: u32 = 10;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self { time: r.var_i32()? })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.time);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::round_trip;

    #[test]
    fn spawn_packets_round_trip() {
        round_trip(&RequestChunkRadius {
            chunk_radius: -3,
            max_chunk_radius: 16,
        });
        round_trip(&ChunkRadiusUpdated { chunk_radius: 8 });
        round_trip(&SetLocalPlayerAsInitialised {
            entity_runtime_id: u64::MAX,
        });
        round_trip(&SetTime { time: i32::MIN });
        for screen in [
            ServerboundLoadingScreen {
                screen_type: LoadingScreenType::End,
                loading_screen_id: None,
            },
            ServerboundLoadingScreen {
                screen_type: LoadingScreenType::Start,
                loading_screen_id: Some(7),
            },
        ] {
            round_trip(&screen);
        }
    }

    #[test]
    fn loading_screen_rejects_unknown_type() {
        assert_eq!(
            decode_body::<ServerboundLoadingScreen>(&[6, 0]),
            Err(DecodeError::InvalidValue("LoadingScreenType"))
        );
        assert_eq!(
            decode_body::<ServerboundLoadingScreen>(&[1, 0]),
            Err(DecodeError::InvalidValue("LoadingScreenType"))
        );
    }
}
