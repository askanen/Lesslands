use super::common::{BlockPos, Vec3};
use super::limits::MAX_NBT_LEN;
use super::nbt::read_network_nbt;
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

pub mod update_flags {
    pub const NEIGHBOURS: u32 = 1;
    pub const NETWORK: u32 = 2;
    pub const NO_GRAPHICS: u32 = 4;
    pub const PRIORITY: u32 = 8;
}

pub mod level_event {
    pub const PARTICLES_DESTROY_BLOCK: i32 = 2001;
    pub const START_BLOCK_CRACKING: i32 = 3600;
    pub const STOP_BLOCK_CRACKING: i32 = 3601;
    pub const UPDATE_BLOCK_CRACKING: i32 = 3602;
}

pub mod block_event {
    pub const CHANGE_CHEST_STATE: i32 = 1;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateBlock {
    pub position: BlockPos,
    pub block_runtime_id: u32,
    pub flags: u32,
    pub layer: u32,
}

impl Packet for UpdateBlock {
    const ID: u32 = 21;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            position: BlockPos::decode(r)?,
            block_runtime_id: r.var_u32()?,
            flags: r.var_u32()?,
            layer: r.var_u32()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.position.encode(w);
        w.var_u32(self.block_runtime_id);
        w.var_u32(self.flags);
        w.var_u32(self.layer);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelEvent {
    pub event: i32,
    pub position: Vec3,
    pub data: i32,
}

impl Packet for LevelEvent {
    const ID: u32 = 25;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            event: r.var_i32()?,
            position: Vec3::decode(r)?,
            data: r.var_i32()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.event);
        self.position.encode(w);
        w.var_i32(self.data);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockEvent {
    pub position: BlockPos,
    pub event_type: i32,
    pub event_data: i32,
}

impl Packet for BlockEvent {
    const ID: u32 = 26;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            position: BlockPos::decode(r)?,
            event_type: r.var_i32()?,
            event_data: r.var_i32()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.position.encode(w);
        w.var_i32(self.event_type);
        w.var_i32(self.event_data);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockActorData {
    pub position: BlockPos,
    pub nbt: Vec<u8>,
}

impl Packet for BlockActorData {
    const ID: u32 = 56;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            position: BlockPos::decode(r)?,
            nbt: read_network_nbt(r, MAX_NBT_LEN)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.position.encode(w);
        w.bytes(&self.nbt);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::common::test_util::round_trip;

    #[test]
    fn block_event_layout() {
        let bytes = round_trip(&BlockEvent {
            position: BlockPos {
                x: 1,
                y: -60,
                z: -1,
            },
            event_type: block_event::CHANGE_CHEST_STATE,
            event_data: 1,
        });
        assert_eq!(bytes, [0x02, 0x77, 0x01, 0x02, 0x02]);
    }

    #[test]
    fn block_actor_data_layout() {
        let nbt = vec![
            0x0a, 0x00, 0x08, 0x02, b'i', b'd', 0x05, b'C', b'h', b'e', b's', b't', 0x00,
        ];
        let bytes = round_trip(&BlockActorData {
            position: BlockPos { x: 0, y: 5, z: 0 },
            nbt: nbt.clone(),
        });
        assert_eq!(bytes.get(..3), Some(&[0x00, 0x0a, 0x00][..]));
        assert_eq!(bytes.get(3..), Some(nbt.as_slice()));
        let mut truncated = bytes.clone();
        truncated.pop();
        assert!(crate::packet::decode_body::<BlockActorData>(&truncated).is_err());
    }

    #[test]
    fn update_block_layout() {
        let bytes = round_trip(&UpdateBlock {
            position: BlockPos {
                x: -1,
                y: -61,
                z: 2,
            },
            block_runtime_id: 0xdbf4_4120,
            flags: update_flags::NETWORK,
            layer: 0,
        });
        assert_eq!(
            bytes,
            [0x01, 0x79, 0x04, 0xa0, 0x82, 0xd1, 0xdf, 0x0d, 0x02, 0x00]
        );
    }

    #[test]
    fn level_event_layout() {
        let bytes = round_trip(&LevelEvent {
            event: level_event::START_BLOCK_CRACKING,
            position: Vec3 {
                x: 1.0,
                y: -61.0,
                z: 0.0,
            },
            data: 4369,
        });
        assert_eq!(bytes.get(..2), Some(&[0xa0, 0x38][..]));
        assert_eq!(bytes.get(14..), Some(&[0xa2, 0x44][..]));
        assert_eq!(bytes.len(), 16);
    }
}
