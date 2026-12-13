use super::common::{
    Vec2, Vec3, read_list, read_optional, read_string, wire_enum, write_list, write_optional,
};
use super::limits::{
    MAX_ABILITY_LAYERS, MAX_ATTRIBUTE_MODIFIERS, MAX_ATTRIBUTES, MAX_SHORT_STRING_LEN,
};
use super::start_game::PlayerPermissions;
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

wire_enum!(MoveMode: u8 {
    Normal = 0,
    Reset = 1,
    Teleport = 2,
    Rotation = 3,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeleportData {
    pub cause: i32,
    pub source_entity_type: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovePlayer {
    pub entity_runtime_id: u64,
    pub position: Vec3,
    pub pitch: f32,
    pub yaw: f32,
    pub head_yaw: f32,
    pub mode: MoveMode,
    pub on_ground: bool,
    pub ridden_entity_runtime_id: u64,
    pub teleport: Option<TeleportData>,
    pub tick: u64,
}

impl Packet for MovePlayer {
    const ID: u32 = 19;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_runtime_id: r.var_u64()?,
            position: Vec3::decode(r)?,
            pitch: r.f32_le()?,
            yaw: r.f32_le()?,
            head_yaw: r.f32_le()?,
            mode: MoveMode::from_raw(r.u8()?)?,
            on_ground: r.bool()?,
            ridden_entity_runtime_id: r.var_u64()?,
            teleport: read_optional(r, |r| {
                Ok(TeleportData {
                    cause: r.i32_le()?,
                    source_entity_type: r.i32_le()?,
                })
            })?,
            tick: r.var_u64()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u64(self.entity_runtime_id);
        self.position.encode(w);
        w.f32_le(self.pitch);
        w.f32_le(self.yaw);
        w.f32_le(self.head_yaw);
        w.u8(self.mode.to_raw());
        w.bool(self.on_ground);
        w.var_u64(self.ridden_entity_runtime_id);
        write_optional(w, self.teleport.as_ref(), |w, t| {
            w.i32_le(t.cause);
            w.i32_le(t.source_entity_type);
            Ok(())
        })?;
        w.var_u64(self.tick);
        Ok(())
    }
}

wire_enum!(PredictionType: u8 {
    Player = 0,
    Vehicle = 1,
});

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorrectPlayerMovePrediction {
    pub prediction_type: PredictionType,
    pub position: Vec3,
    pub delta: Vec3,
    pub rotation: Vec2,
    pub vehicle_angular_velocity: Option<f32>,
    pub on_ground: bool,
    pub tick: u64,
}

impl Packet for CorrectPlayerMovePrediction {
    const ID: u32 = 161;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            prediction_type: PredictionType::from_raw(r.u8()?)?,
            position: Vec3::decode(r)?,
            delta: Vec3::decode(r)?,
            rotation: Vec2::decode(r)?,
            vehicle_angular_velocity: read_optional(r, |r| r.f32_le())?,
            on_ground: r.bool()?,
            tick: r.var_u64()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.u8(self.prediction_type.to_raw());
        self.position.encode(w);
        self.delta.encode(w);
        self.rotation.encode(w);
        write_optional(w, self.vehicle_angular_velocity.as_ref(), |w, v| {
            w.f32_le(*v);
            Ok(())
        })?;
        w.bool(self.on_ground);
        w.var_u64(self.tick);
        Ok(())
    }
}

pub const ACTOR_FLAG_COUNT: usize = 133;
const ACTOR_FLAG_BYTES: usize = ACTOR_FLAG_COUNT.div_ceil(7);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ActorFlags([u64; 3]);

impl ActorFlags {
    pub fn contains(&self, flag: usize) -> bool {
        self.0
            .get(flag / 64)
            .is_some_and(|word| word >> (flag % 64) & 1 == 1)
    }

    pub fn insert(&mut self, flag: usize) -> bool {
        if flag >= ACTOR_FLAG_COUNT {
            return false;
        }
        if let Some(word) = self.0.get_mut(flag / 64) {
            *word |= 1 << (flag % 64);
        }
        true
    }

    fn group(&self, index: usize) -> u8 {
        let mut out = 0u8;
        for bit in 0..7 {
            if self.contains(index * 7 + bit) {
                out |= 1 << bit;
            }
        }
        out
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let mut flags = Self::default();
        for index in 0..ACTOR_FLAG_BYTES {
            let b = r.u8()?;
            for bit in 0..7 {
                if b >> bit & 1 == 1 && !flags.insert(index * 7 + bit) {
                    return Err(DecodeError::InvalidValue("actor flags"));
                }
            }
            if b & 0x80 == 0 {
                return Ok(flags);
            }
        }
        Err(DecodeError::InvalidValue("actor flags"))
    }

    fn encode(&self, w: &mut Writer) {
        let last = (0..ACTOR_FLAG_BYTES)
            .rev()
            .find(|&i| self.group(i) != 0)
            .unwrap_or(0);
        for index in 0..=last {
            let more = if index < last { 0x80 } else { 0 };
            w.u8(self.group(index) | more);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClientMovementPredictionSync {
    pub actor_flags: ActorFlags,
    pub bounding_box_scale: f32,
    pub bounding_box_width: f32,
    pub bounding_box_height: f32,
    pub movement_speed: f32,
    pub underwater_movement_speed: f32,
    pub lava_movement_speed: f32,
    pub jump_strength: f32,
    pub health: f32,
    pub hunger: f32,
    pub friction_modifier: f32,
    pub bounciness: f32,
    pub air_drag_modifier: f32,
    pub entity_unique_id: i64,
    pub flying: bool,
}

impl Packet for ClientMovementPredictionSync {
    const ID: u32 = 322;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            actor_flags: ActorFlags::decode(r)?,
            bounding_box_scale: r.f32_le()?,
            bounding_box_width: r.f32_le()?,
            bounding_box_height: r.f32_le()?,
            movement_speed: r.f32_le()?,
            underwater_movement_speed: r.f32_le()?,
            lava_movement_speed: r.f32_le()?,
            jump_strength: r.f32_le()?,
            health: r.f32_le()?,
            hunger: r.f32_le()?,
            friction_modifier: r.f32_le()?,
            bounciness: r.f32_le()?,
            air_drag_modifier: r.f32_le()?,
            entity_unique_id: r.var_i64()?,
            flying: r.bool()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.actor_flags.encode(w);
        for v in [
            self.bounding_box_scale,
            self.bounding_box_width,
            self.bounding_box_height,
            self.movement_speed,
            self.underwater_movement_speed,
            self.lava_movement_speed,
            self.jump_strength,
            self.health,
            self.hunger,
            self.friction_modifier,
            self.bounciness,
            self.air_drag_modifier,
        ] {
            w.f32_le(v);
        }
        w.var_i64(self.entity_unique_id);
        w.bool(self.flying);
        Ok(())
    }
}

wire_enum!(ModifierOperation: i32 {
    Addition = 0,
    MultiplyBase = 1,
    MultiplyTotal = 2,
    Cap = 3,
});

wire_enum!(ModifierOperand: i32 {
    Min = 0,
    Max = 1,
    Current = 2,
});

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeModifier {
    pub id: String,
    pub name: String,
    pub amount: f32,
    pub operation: ModifierOperation,
    pub operand: ModifierOperand,
    pub serializable: bool,
}

impl AttributeModifier {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            id: read_string(r, MAX_SHORT_STRING_LEN)?,
            name: read_string(r, MAX_SHORT_STRING_LEN)?,
            amount: r.f32_le()?,
            operation: ModifierOperation::from_raw(r.i32_le()?)?,
            operand: ModifierOperand::from_raw(r.i32_le()?)?,
            serializable: r.bool()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.string(&self.id)?;
        w.string(&self.name)?;
        w.f32_le(self.amount);
        w.i32_le(self.operation.to_raw());
        w.i32_le(self.operand.to_raw());
        w.bool(self.serializable);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    pub min: f32,
    pub max: f32,
    pub value: f32,
    pub default_min: f32,
    pub default_max: f32,
    pub default: f32,
    pub name: String,
    pub modifiers: Vec<AttributeModifier>,
}

impl Attribute {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            min: r.f32_le()?,
            max: r.f32_le()?,
            value: r.f32_le()?,
            default_min: r.f32_le()?,
            default_max: r.f32_le()?,
            default: r.f32_le()?,
            name: read_string(r, MAX_SHORT_STRING_LEN)?,
            modifiers: read_list(r, MAX_ATTRIBUTE_MODIFIERS, 15, AttributeModifier::decode)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        for v in [
            self.min,
            self.max,
            self.value,
            self.default_min,
            self.default_max,
            self.default,
        ] {
            w.f32_le(v);
        }
        w.string(&self.name)?;
        write_list(w, &self.modifiers, |w, m| m.encode(w))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdateAttributes {
    pub entity_runtime_id: u64,
    pub attributes: Vec<Attribute>,
    pub tick: u64,
}

impl Packet for UpdateAttributes {
    const ID: u32 = 29;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_runtime_id: r.var_u64()?,
            attributes: read_list(r, MAX_ATTRIBUTES, 26, Attribute::decode)?,
            tick: r.var_u64()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u64(self.entity_runtime_id);
        write_list(w, &self.attributes, |w, a| a.encode(w))?;
        w.var_u64(self.tick);
        Ok(())
    }
}

wire_enum!(CommandPermissions: u8 {
    Any = 0,
    GameDirectors = 1,
    Admin = 2,
    Host = 3,
    Owner = 4,
    Internal = 5,
});

wire_enum!(AbilityLayerType: u16 {
    CustomCache = 0,
    Base = 1,
    Spectator = 2,
    Commands = 3,
    Editor = 4,
    LoadingScreen = 5,
});

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AbilityLayer {
    pub layer_type: AbilityLayerType,
    pub abilities: u32,
    pub values: u32,
    pub fly_speed: f32,
    pub vertical_fly_speed: f32,
    pub walk_speed: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdateAbilities {
    pub entity_unique_id: i64,
    pub player_permissions: PlayerPermissions,
    pub command_permissions: CommandPermissions,
    pub layers: Vec<AbilityLayer>,
}

impl Packet for UpdateAbilities {
    const ID: u32 = 187;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_unique_id: r.i64_le()?,
            player_permissions: PlayerPermissions::from_raw(r.u8()?)?,
            command_permissions: CommandPermissions::from_raw(r.u8()?)?,
            layers: read_list(r, MAX_ABILITY_LAYERS, 22, |r| {
                Ok(AbilityLayer {
                    layer_type: AbilityLayerType::from_raw(r.u16_le()?)?,
                    abilities: r.u32_le()?,
                    values: r.u32_le()?,
                    fly_speed: r.f32_le()?,
                    vertical_fly_speed: r.f32_le()?,
                    walk_speed: r.f32_le()?,
                })
            })?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.i64_le(self.entity_unique_id);
        w.u8(self.player_permissions.to_raw());
        w.u8(self.command_permissions.to_raw());
        write_list(w, &self.layers, |w, l| {
            w.u16_le(l.layer_type.to_raw());
            w.u32_le(l.abilities);
            w.u32_le(l.values);
            w.f32_le(l.fly_speed);
            w.f32_le(l.vertical_fly_speed);
            w.f32_le(l.walk_speed);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::{encode, round_trip};

    fn move_player() -> MovePlayer {
        MovePlayer {
            entity_runtime_id: 1,
            position: Vec3 {
                x: 0.5,
                y: -57.38,
                z: 0.5,
            },
            pitch: 0.0,
            yaw: 90.0,
            head_yaw: 90.0,
            mode: MoveMode::Normal,
            on_ground: true,
            ridden_entity_runtime_id: 0,
            teleport: None,
            tick: 0,
        }
    }

    #[test]
    fn move_player_round_trip() {
        round_trip(&move_player());
        round_trip(&MovePlayer {
            mode: MoveMode::Teleport,
            teleport: Some(TeleportData {
                cause: 3,
                source_entity_type: 0,
            }),
            tick: 41,
            ..move_player()
        });
        let mut bytes = encode(&move_player());
        if let Some(mode) = bytes.get_mut(1 + 12 + 12) {
            *mode = 4;
        }
        assert_eq!(
            decode_body::<MovePlayer>(&bytes),
            Err(DecodeError::InvalidValue("MoveMode"))
        );
    }

    #[test]
    fn correction_round_trip() {
        let c = CorrectPlayerMovePrediction {
            prediction_type: PredictionType::Player,
            position: Vec3::default(),
            delta: Vec3 {
                x: 0.0,
                y: -0.0784,
                z: 0.0,
            },
            rotation: Vec2::default(),
            vehicle_angular_velocity: None,
            on_ground: true,
            tick: 1000,
        };
        round_trip(&c);
        round_trip(&CorrectPlayerMovePrediction {
            prediction_type: PredictionType::Vehicle,
            vehicle_angular_velocity: Some(0.25),
            ..c
        });
        assert_eq!(
            decode_body::<CorrectPlayerMovePrediction>(&[2]),
            Err(DecodeError::InvalidValue("PredictionType"))
        );
    }

    fn sync(flags: ActorFlags) -> ClientMovementPredictionSync {
        ClientMovementPredictionSync {
            actor_flags: flags,
            bounding_box_scale: 1.0,
            bounding_box_width: 0.6,
            bounding_box_height: 1.8,
            movement_speed: 0.1,
            underwater_movement_speed: 0.02,
            lava_movement_speed: 0.02,
            jump_strength: 0.42,
            health: 20.0,
            hunger: 20.0,
            friction_modifier: 1.0,
            bounciness: 0.0,
            air_drag_modifier: 1.0,
            entity_unique_id: -1,
            flying: false,
        }
    }

    #[test]
    fn prediction_sync_round_trip() {
        let bytes = round_trip(&sync(ActorFlags::default()));
        assert_eq!(bytes.first(), Some(&0));
        let mut flags = ActorFlags::default();
        for f in [0, 6, 7, 64, 127, ACTOR_FLAG_COUNT - 1] {
            assert!(flags.insert(f));
        }
        assert!(!flags.insert(ACTOR_FLAG_COUNT));
        let bytes = round_trip(&sync(flags));
        assert_eq!(bytes.len(), ACTOR_FLAG_BYTES + 12 * 4 + 1 + 1);
    }

    #[test]
    fn actor_flags_reject_overflow() {
        let mut too_long = vec![0x80; ACTOR_FLAG_BYTES];
        too_long.push(0);
        assert_eq!(
            ActorFlags::decode(&mut Reader::new(&too_long)),
            Err(DecodeError::InvalidValue("actor flags"))
        );
        let mut all = vec![0xFF; ACTOR_FLAG_BYTES - 1];
        all.push(0x7F);
        let flags = ActorFlags::decode(&mut Reader::new(&all));
        assert!(flags.is_ok_and(|f| f.contains(ACTOR_FLAG_COUNT - 1)));
    }

    fn movement_attribute() -> Attribute {
        Attribute {
            min: 0.0,
            max: f32::MAX,
            value: 0.1,
            default_min: 0.0,
            default_max: f32::MAX,
            default: 0.1,
            name: "minecraft:movement".into(),
            modifiers: vec![AttributeModifier {
                id: "d208fc00-42aa-4aad-9276-d5446530de43".into(),
                name: "Sprinting speed boost".into(),
                amount: 0.3,
                operation: ModifierOperation::MultiplyTotal,
                operand: ModifierOperand::Current,
                serializable: false,
            }],
        }
    }

    #[test]
    fn update_attributes_round_trip_and_bound() {
        round_trip(&UpdateAttributes {
            entity_runtime_id: 1,
            attributes: vec![movement_attribute()],
            tick: 0,
        });
        let over = encode(&UpdateAttributes {
            entity_runtime_id: 1,
            attributes: vec![movement_attribute(); MAX_ATTRIBUTES + 1],
            tick: 0,
        });
        assert!(matches!(
            decode_body::<UpdateAttributes>(&over),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }

    #[test]
    fn update_abilities_round_trip_and_range() {
        let abilities = UpdateAbilities {
            entity_unique_id: 1,
            player_permissions: PlayerPermissions::Member,
            command_permissions: CommandPermissions::Any,
            layers: vec![AbilityLayer {
                layer_type: AbilityLayerType::Base,
                abilities: 0x3_FFFF,
                values: 0x1F,
                fly_speed: 0.05,
                vertical_fly_speed: 1.0,
                walk_speed: 0.1,
            }],
        };
        let mut bytes = round_trip(&abilities);
        if let Some(b) = bytes.get_mut(9) {
            *b = 6;
        }
        assert_eq!(
            decode_body::<UpdateAbilities>(&bytes),
            Err(DecodeError::InvalidValue("CommandPermissions"))
        );
    }
}
