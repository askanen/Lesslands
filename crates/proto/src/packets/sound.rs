use super::common::{Vec3, read_optional, read_string, write_optional};
use super::limits::MAX_SHORT_STRING_LEN;
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

pub mod sound_event {
    pub const PLACE: &str = "place";
    pub const CHEST_OPEN: &str = "chest.open";
    pub const CHEST_CLOSED: &str = "chest.closed";
    pub const BARREL_OPEN: &str = "block.barrel.open";
    pub const BARREL_CLOSE: &str = "block.barrel.close";
}

#[derive(Debug, Clone, PartialEq)]
pub struct LevelSoundEvent {
    pub sound: String,
    pub position: Vec3,
    pub extra_data: i32,
    pub entity_type: String,
    pub baby_mob: bool,
    pub disable_relative_volume: bool,
    pub entity_unique_id: i64,
    pub fire_at_position: Option<Vec3>,
}

impl Packet for LevelSoundEvent {
    const ID: u32 = 123;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            sound: read_string(r, MAX_SHORT_STRING_LEN)?,
            position: Vec3::decode(r)?,
            extra_data: r.var_i32()?,
            entity_type: read_string(r, MAX_SHORT_STRING_LEN)?,
            baby_mob: r.bool()?,
            disable_relative_volume: r.bool()?,
            entity_unique_id: r.i64_le()?,
            fire_at_position: read_optional(r, Vec3::decode)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.string(&self.sound)?;
        self.position.encode(w);
        w.var_i32(self.extra_data);
        w.string(&self.entity_type)?;
        w.bool(self.baby_mob);
        w.bool(self.disable_relative_volume);
        w.i64_le(self.entity_unique_id);
        write_optional(w, self.fire_at_position.as_ref(), |w, p| {
            p.encode(w);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::common::test_util::round_trip;

    #[test]
    fn level_sound_event_layout() {
        let p = LevelSoundEvent {
            sound: sound_event::PLACE.into(),
            position: Vec3 {
                x: 1.5,
                y: 2.5,
                z: 3.5,
            },
            extra_data: -2,
            entity_type: String::new(),
            baby_mob: false,
            disable_relative_volume: true,
            entity_unique_id: -1,
            fire_at_position: None,
        };
        let mut w = Writer::new();
        assert_eq!(p.encode(&mut w), Ok(()));
        let mut expected = vec![5];
        expected.extend_from_slice(b"place");
        for v in [1.5f32, 2.5, 3.5] {
            expected.extend_from_slice(&v.to_le_bytes());
        }
        expected.extend_from_slice(&[3, 0, 0, 1]);
        expected.extend_from_slice(&(-1i64).to_le_bytes());
        expected.push(0);
        assert_eq!(w.as_slice(), expected.as_slice());
        round_trip(&p);
    }
}
