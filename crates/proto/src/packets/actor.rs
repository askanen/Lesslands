use super::common::{BlockPos, Vec3, read_list, read_string, write_list};
use super::item::ItemInstance;
use super::limits::{
    MAX_ENTITY_PROPERTIES, MAX_METADATA_ENTRIES, MAX_METADATA_STRING_LEN, MAX_NBT_LEN,
};
use super::nbt::read_network_nbt;
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

pub mod metadata_key {
    pub const FLAGS: u32 = 0;
    pub const COLOR_INDEX: u32 = 3;
    pub const NAME: u32 = 4;
    pub const AIR_SUPPLY: u32 = 7;
    pub const EFFECT_COLOR: u32 = 8;
    pub const EFFECT_AMBIENCE: u32 = 9;
    pub const PLAYER_FLAGS: u32 = 26;
    pub const SCALE: u32 = 38;
    pub const AIR_SUPPLY_MAX: u32 = 42;
    pub const WIDTH: u32 = 53;
    pub const HEIGHT: u32 = 54;
    pub const ALWAYS_SHOW_NAME_TAG: u32 = 81;
    pub const FLAGS_TWO: u32 = 92;
    pub const PLAYER_HAS_DIED: u32 = 129;
    pub const VISIBLE_MOB_EFFECTS: u32 = 131;
}

pub mod move_flag {
    pub const ON_GROUND: u8 = 1;
    pub const TELEPORT: u8 = 2;
    pub const FORCE_MOVE: u8 = 4;
}

pub mod actor_flag {
    pub const SNEAKING: u32 = 1;
    pub const SPRINTING: u32 = 3;
    pub const SHOW_NAME: u32 = 14;
    pub const ALWAYS_SHOW_NAME: u32 = 15;
    pub const CLIMB: u32 = 19;
    pub const BREATHING: u32 = 35;
    pub const HAS_COLLISION: u32 = 48;
    pub const HAS_GRAVITY: u32 = 49;
    pub const SWIMMING: u32 = 57;
}

const TYPE_BYTE: u32 = 0;
const TYPE_SHORT: u32 = 1;
const TYPE_INT: u32 = 2;
const TYPE_FLOAT: u32 = 3;
const TYPE_STRING: u32 = 4;
const TYPE_COMPOUND: u32 = 5;
const TYPE_BLOCK_POS: u32 = 6;
const TYPE_LONG: u32 = 7;
const TYPE_VEC3: u32 = 8;

#[derive(Debug, Clone, PartialEq)]
pub enum MetadataValue {
    Byte(u8),
    Short(i16),
    Int(i32),
    Float(f32),
    String(String),
    Compound(Vec<u8>),
    BlockPos(BlockPos),
    Long(i64),
    Vec3(Vec3),
}

impl MetadataValue {
    fn type_id(&self) -> u32 {
        match self {
            Self::Byte(_) => TYPE_BYTE,
            Self::Short(_) => TYPE_SHORT,
            Self::Int(_) => TYPE_INT,
            Self::Float(_) => TYPE_FLOAT,
            Self::String(_) => TYPE_STRING,
            Self::Compound(_) => TYPE_COMPOUND,
            Self::BlockPos(_) => TYPE_BLOCK_POS,
            Self::Long(_) => TYPE_LONG,
            Self::Vec3(_) => TYPE_VEC3,
        }
    }

    fn decode(type_id: u32, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(match type_id {
            TYPE_BYTE => Self::Byte(r.u8()?),
            TYPE_SHORT => Self::Short(r.i16_le()?),
            TYPE_INT => Self::Int(r.var_i32()?),
            TYPE_FLOAT => Self::Float(r.f32_le()?),
            TYPE_STRING => Self::String(read_string(r, MAX_METADATA_STRING_LEN)?),
            TYPE_COMPOUND => Self::Compound(read_network_nbt(r, MAX_NBT_LEN)?),
            TYPE_BLOCK_POS => Self::BlockPos(BlockPos::decode(r)?),
            TYPE_LONG => Self::Long(r.var_i64()?),
            TYPE_VEC3 => Self::Vec3(Vec3::decode(r)?),
            _ => return Err(DecodeError::InvalidValue("metadata type")),
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        match self {
            Self::Byte(v) => w.u8(*v),
            Self::Short(v) => w.i16_le(*v),
            Self::Int(v) => w.var_i32(*v),
            Self::Float(v) => w.f32_le(*v),
            Self::String(v) => w.string(v)?,
            Self::Compound(v) => w.bytes(v),
            Self::BlockPos(v) => v.encode(w),
            Self::Long(v) => w.var_i64(*v),
            Self::Vec3(v) => v.encode(w),
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct EntityMetadata {
    entries: Vec<(u32, MetadataValue)>,
}

impl EntityMetadata {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[(u32, MetadataValue)] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, key: u32) -> Option<&MetadataValue> {
        self.entries
            .binary_search_by_key(&key, |(k, _)| *k)
            .ok()
            .and_then(|i| self.entries.get(i))
            .map(|(_, v)| v)
    }

    pub fn set(&mut self, key: u32, value: MetadataValue) {
        match self.entries.binary_search_by_key(&key, |(k, _)| *k) {
            Ok(i) => {
                if let Some(entry) = self.entries.get_mut(i) {
                    entry.1 = value;
                }
            }
            Err(i) => self.entries.insert(i, (key, value)),
        }
    }

    pub fn set_flag(&mut self, flag: u32, on: bool) -> bool {
        let key = match flag / 64 {
            0 => metadata_key::FLAGS,
            1 => metadata_key::FLAGS_TWO,
            _ => return false,
        };
        let mut word = match self.get(key) {
            Some(MetadataValue::Long(v)) => *v,
            _ => 0,
        };
        let bit = 1i64 << (flag % 64);
        if on {
            word |= bit;
        } else {
            word &= !bit;
        }
        self.set(key, MetadataValue::Long(word));
        true
    }

    pub fn flag(&self, flag: u32) -> bool {
        let key = match flag / 64 {
            0 => metadata_key::FLAGS,
            1 => metadata_key::FLAGS_TWO,
            _ => return false,
        };
        matches!(self.get(key), Some(MetadataValue::Long(v)) if v >> (flag % 64) & 1 == 1)
    }

    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let n = r.list_len(MAX_METADATA_ENTRIES, 4)?;
        let mut entries: Vec<(u32, MetadataValue)> = Vec::with_capacity(n);
        for _ in 0..n {
            let key = r.var_u32()?;
            if entries.last().is_some_and(|(last, _)| *last >= key) {
                return Err(DecodeError::InvalidValue("metadata keys out of order"));
            }
            let type_id = r.var_u32()?;
            if u32::from(r.u8()?) != type_id {
                return Err(DecodeError::InvalidValue("metadata type"));
            }
            entries.push((key, MetadataValue::decode(type_id, r)?));
        }
        Ok(Self { entries })
    }

    pub fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.len_prefix(self.entries.len())?;
        for (key, value) in &self.entries {
            let type_id = value.type_id();
            w.var_u32(*key);
            w.var_u32(type_id);
            w.u8(type_id as u8);
            value.encode(w)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct EntityProperties {
    pub ints: Vec<(u32, i32)>,
    pub floats: Vec<(u32, f32)>,
}

impl EntityProperties {
    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            ints: read_list(r, MAX_ENTITY_PROPERTIES, 2, |r| {
                Ok((r.var_u32()?, r.var_i32()?))
            })?,
            floats: read_list(r, MAX_ENTITY_PROPERTIES, 5, |r| {
                Ok((r.var_u32()?, r.f32_le()?))
            })?,
        })
    }

    pub fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        write_list(w, &self.ints, |w, (index, value)| {
            w.var_u32(*index);
            w.var_i32(*value);
            Ok(())
        })?;
        write_list(w, &self.floats, |w, (index, value)| {
            w.var_u32(*index);
            w.f32_le(*value);
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SetActorData {
    pub entity_runtime_id: u64,
    pub metadata: EntityMetadata,
    pub properties: EntityProperties,
    pub tick: u64,
}

impl Packet for SetActorData {
    const ID: u32 = 39;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_runtime_id: r.var_u64()?,
            metadata: EntityMetadata::decode(r)?,
            properties: EntityProperties::decode(r)?,
            tick: r.var_u64()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u64(self.entity_runtime_id);
        self.metadata.encode(w)?;
        self.properties.encode(w)?;
        w.var_u64(self.tick);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AddItemActor {
    pub entity_unique_id: i64,
    pub entity_runtime_id: u64,
    pub item: ItemInstance,
    pub position: Vec3,
    pub velocity: Vec3,
    pub metadata: EntityMetadata,
    pub from_fishing: bool,
}

impl Packet for AddItemActor {
    const ID: u32 = 15;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_unique_id: r.var_i64()?,
            entity_runtime_id: r.var_u64()?,
            item: ItemInstance::decode(r)?,
            position: Vec3::decode(r)?,
            velocity: Vec3::decode(r)?,
            metadata: EntityMetadata::decode(r)?,
            from_fishing: r.bool()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i64(self.entity_unique_id);
        w.var_u64(self.entity_runtime_id);
        self.item.encode(w)?;
        self.position.encode(w);
        self.velocity.encode(w);
        self.metadata.encode(w)?;
        w.bool(self.from_fishing);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoveActor {
    pub entity_unique_id: i64,
}

impl Packet for RemoveActor {
    const ID: u32 = 14;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_unique_id: r.var_i64()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i64(self.entity_unique_id);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakeItemActor {
    pub item_runtime_id: u64,
    pub taker_runtime_id: u64,
}

impl Packet for TakeItemActor {
    const ID: u32 = 17;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            item_runtime_id: r.var_u64()?,
            taker_runtime_id: r.var_u64()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u64(self.item_runtime_id);
        w.var_u64(self.taker_runtime_id);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveActorAbsolute {
    pub entity_runtime_id: u64,
    pub flags: u8,
    pub position: Vec3,
    pub pitch: u8,
    pub yaw: u8,
    pub head_yaw: u8,
}

impl MoveActorAbsolute {
    pub fn angle(degrees: f32) -> u8 {
        if !degrees.is_finite() {
            return 0;
        }
        (degrees.rem_euclid(360.0) / (360.0 / 256.0)) as u32 as u8
    }
}

impl Packet for MoveActorAbsolute {
    const ID: u32 = 18;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_runtime_id: r.var_u64()?,
            flags: r.u8()?,
            position: Vec3::decode(r)?,
            pitch: r.u8()?,
            yaw: r.u8()?,
            head_yaw: r.u8()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u64(self.entity_runtime_id);
        w.u8(self.flags);
        self.position.encode(w);
        w.u8(self.pitch);
        w.u8(self.yaw);
        w.u8(self.head_yaw);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetActorMotion {
    pub entity_runtime_id: u64,
    pub velocity: Vec3,
    pub tick: u64,
}

impl Packet for SetActorMotion {
    const ID: u32 = 40;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_runtime_id: r.var_u64()?,
            velocity: Vec3::decode(r)?,
            tick: r.var_u64()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u64(self.entity_runtime_id);
        self.velocity.encode(w);
        w.var_u64(self.tick);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::{encode, round_trip};

    fn sample() -> SetActorData {
        let mut metadata = EntityMetadata::new();
        metadata.set(metadata_key::AIR_SUPPLY, MetadataValue::Short(300));
        metadata.set(metadata_key::NAME, MetadataValue::String("Steve".into()));
        metadata.set_flag(actor_flag::BREATHING, true);
        metadata.set(
            metadata_key::WIDTH,
            MetadataValue::Vec3(Vec3 {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            }),
        );
        metadata.set(200, MetadataValue::Compound(vec![0x0a, 0x00, 0x00]));
        metadata.set(201, MetadataValue::BlockPos(BlockPos { x: 1, y: -2, z: 3 }));
        metadata.set(202, MetadataValue::Int(-5));
        metadata.set(203, MetadataValue::Byte(1));
        metadata.set(204, MetadataValue::Float(0.5));
        SetActorData {
            entity_runtime_id: 1,
            metadata,
            properties: EntityProperties {
                ints: vec![(0, -1)],
                floats: vec![(1, 2.5)],
            },
            tick: 77,
        }
    }

    #[test]
    fn set_actor_data_round_trip() {
        round_trip(&sample());
    }

    #[test]
    fn entries_stay_sorted_and_flags_split_in_two_words() {
        let mut m = EntityMetadata::new();
        m.set(9, MetadataValue::Byte(0));
        m.set(3, MetadataValue::Byte(1));
        m.set(9, MetadataValue::Byte(2));
        assert!(m.set_flag(actor_flag::HAS_GRAVITY, true));
        assert!(m.set_flag(70, true));
        assert!(!m.set_flag(128, true));
        let keys: Vec<u32> = m.entries().iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, vec![0, 3, 9, metadata_key::FLAGS_TWO]);
        assert_eq!(m.get(9), Some(&MetadataValue::Byte(2)));
        assert_eq!(
            m.get(metadata_key::FLAGS),
            Some(&MetadataValue::Long(1 << 49))
        );
        assert_eq!(
            m.get(metadata_key::FLAGS_TWO),
            Some(&MetadataValue::Long(1 << 6))
        );
        assert!(m.flag(70) && m.flag(49) && !m.flag(48));
        m.set_flag(49, false);
        assert!(!m.flag(49));
    }

    #[test]
    fn entry_layout_repeats_the_type() {
        let mut m = EntityMetadata::new();
        m.set(metadata_key::AIR_SUPPLY, MetadataValue::Short(300));
        let mut w = Writer::new();
        assert_eq!(m.encode(&mut w), Ok(()));
        assert_eq!(w.into_inner(), [1, 7, 1, 1, 0x2c, 0x01]);
    }

    #[test]
    fn malformed_metadata_is_rejected() {
        let mut bytes = encode(&sample());
        if let Some(b) = bytes.get_mut(4) {
            *b = 2;
        }
        assert_eq!(
            decode_body::<SetActorData>(&bytes),
            Err(DecodeError::InvalidValue("metadata type"))
        );
        let unsorted = [1, 2, 3, 0, 0, 0, 3, 0, 0, 0, 0, 0];
        assert_eq!(
            decode_body::<SetActorData>(&unsorted),
            Err(DecodeError::InvalidValue("metadata keys out of order"))
        );
        let unknown = [1, 1, 3, 9, 9, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            decode_body::<SetActorData>(&unknown),
            Err(DecodeError::InvalidValue("metadata type"))
        );
        let mut w = Writer::new();
        w.var_u64(1);
        w.var_u32(MAX_METADATA_ENTRIES as u32 + 1);
        w.bytes(&[0; 4 * (MAX_METADATA_ENTRIES + 1)]);
        assert!(matches!(
            decode_body::<SetActorData>(w.as_slice()),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }

    #[test]
    fn item_actor_packets_round_trip() {
        let mut metadata = EntityMetadata::new();
        metadata.set(metadata_key::WIDTH, MetadataValue::Float(0.25));
        metadata.set_flag(actor_flag::HAS_GRAVITY, true);
        round_trip(&AddItemActor {
            entity_unique_id: 9,
            entity_runtime_id: 9,
            item: ItemInstance {
                network_id: 5,
                count: 3,
                metadata: 0,
                stack_network_id: Some(4),
                block_runtime_id: 7,
                user_data: vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            },
            position: Vec3 {
                x: 0.5,
                y: -60.0,
                z: 0.5,
            },
            velocity: Vec3 {
                x: 0.01,
                y: 0.2,
                z: -0.05,
            },
            metadata,
            from_fishing: false,
        });
        round_trip(&RemoveActor {
            entity_unique_id: -3,
        });
        round_trip(&TakeItemActor {
            item_runtime_id: 9,
            taker_runtime_id: 1,
        });
        round_trip(&SetActorMotion {
            entity_runtime_id: 9,
            velocity: Vec3::default(),
            tick: 0,
        });
    }

    #[test]
    fn move_actor_absolute_layout_matches_gophertunnel() {
        let p = MoveActorAbsolute {
            entity_runtime_id: 2,
            flags: move_flag::ON_GROUND,
            position: Vec3 {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            },
            pitch: MoveActorAbsolute::angle(90.0),
            yaw: MoveActorAbsolute::angle(-90.0),
            head_yaw: MoveActorAbsolute::angle(f32::NAN),
        };
        let bytes = round_trip(&p);
        assert_eq!(bytes.len(), 1 + 1 + 12 + 3);
        assert_eq!(bytes.get(14..), Some(&[64u8, 192, 0][..]));
    }
}
