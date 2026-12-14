use super::common::{
    BlockPos, Vec2, Vec3, read_bytes, read_list, read_optional, wire_enum, write_list,
    write_optional,
};
use super::item::ItemInstance;
use super::limits::{
    MAX_BLOCK_ACTIONS, MAX_INVENTORY_ACTIONS, MAX_LEGACY_SET_ITEM_SLOTS, MAX_LEGACY_SLOTS_LEN,
};
use super::stack_request::StackRequest;
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

wire_enum!(InputFlag: i32 {
    Ascend = 0,
    Descend = 1,
    NorthJump = 2,
    JumpDown = 3,
    SprintDown = 4,
    ChangeHeight = 5,
    Jumping = 6,
    AutoJumpingInWater = 7,
    Sneaking = 8,
    SneakDown = 9,
    Up = 10,
    Down = 11,
    Left = 12,
    Right = 13,
    UpLeft = 14,
    UpRight = 15,
    WantUp = 16,
    WantDown = 17,
    WantDownSlow = 18,
    WantUpSlow = 19,
    Sprinting = 20,
    AscendBlock = 21,
    DescendBlock = 22,
    SneakToggleDown = 23,
    PersistSneak = 24,
    StartSprinting = 25,
    StopSprinting = 26,
    StartSneaking = 27,
    StopSneaking = 28,
    StartSwimming = 29,
    StopSwimming = 30,
    StartJumping = 31,
    StartGliding = 32,
    StopGliding = 33,
    PerformItemInteraction = 34,
    PerformBlockActions = 35,
    PerformItemStackRequest = 36,
    HandledTeleport = 37,
    Emoting = 38,
    MissedSwing = 39,
    StartCrawling = 40,
    StopCrawling = 41,
    StartFlying = 42,
    StopFlying = 43,
    ClientAckServerData = 44,
    ClientPredictedVehicle = 45,
    PaddlingLeft = 46,
    PaddlingRight = 47,
    BlockBreakingDelayEnabled = 48,
    HorizontalCollision = 49,
    VerticalCollision = 50,
    DownLeft = 51,
    DownRight = 52,
    StartUsingItem = 53,
    CameraRelativeMovementEnabled = 54,
    RotControlledByMoveDirection = 55,
    StartSpinAttack = 56,
    StopSpinAttack = 57,
    IsHotbarTouchOnly = 58,
    JumpReleasedRaw = 59,
    JumpPressedRaw = 60,
    JumpCurrentRaw = 61,
    SneakReleasedRaw = 62,
    SneakPressedRaw = 63,
    SneakCurrentRaw = 64,
    SwapOffhand = 65,
});

pub const INPUT_FLAG_COUNT: usize = 66;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct InputFlags(u128);

impl InputFlags {
    pub fn contains(self, flag: InputFlag) -> bool {
        self.0 >> flag.to_raw() & 1 == 1
    }

    pub fn insert(&mut self, flag: InputFlag) {
        self.0 |= 1 << flag.to_raw();
    }

    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let n = r.list_len(INPUT_FLAG_COUNT, 1)?;
        let mut flags = Self::default();
        for _ in 0..n {
            let flag = InputFlag::from_raw(r.var_i32()?)?;
            if flags.contains(flag) {
                return Err(DecodeError::InvalidValue("duplicate input flag"));
            }
            flags.insert(flag);
        }
        Ok(flags)
    }

    fn encode(self, w: &mut Writer) {
        w.var_u32(self.0.count_ones());
        for id in 0..INPUT_FLAG_COUNT as i32 {
            if self.0 >> id & 1 == 1 {
                w.var_i32(id);
            }
        }
    }
}

wire_enum!(InputMode: u32 {
    Undefined = 0,
    Mouse = 1,
    Touch = 2,
    GamePad = 3,
    MotionController = 4,
    GamePadAndMouse = 5,
});

wire_enum!(PlayMode: u32 {
    Normal = 0,
    Teaser = 1,
    Screen = 2,
    Viewer = 3,
    Reality = 4,
    Placement = 5,
    LivingRoom = 6,
    ExitLevel = 7,
    ExitLevelLivingRoom = 8,
});

wire_enum!(InteractionModel: i32 {
    Touch = 0,
    Crosshair = 1,
    Classic = 2,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlayerAction(i32);

impl PlayerAction {
    pub const START_BREAK: Self = Self(0);
    pub const ABORT_BREAK: Self = Self(1);
    pub const STOP_BREAK: Self = Self(2);
    pub const CRACK_BREAK: Self = Self(18);
    pub const PREDICT_DESTROY_BLOCK: Self = Self(26);
    pub const CONTINUE_DESTROY_BLOCK: Self = Self(27);

    const COUNT: i32 = 39;

    pub fn from_raw(raw: i32) -> Result<Self, DecodeError> {
        if (0..Self::COUNT).contains(&raw) {
            Ok(Self(raw))
        } else {
            Err(DecodeError::InvalidValue("PlayerAction"))
        }
    }

    pub const fn to_raw(self) -> i32 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerBlockAction {
    pub action: PlayerAction,
    pub position: BlockPos,
    pub face: i32,
}

impl PlayerBlockAction {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            action: PlayerAction::from_raw(r.var_i32()?)?,
            position: BlockPos::decode(r)?,
            face: r.var_i32()?,
        })
    }

    fn encode(&self, w: &mut Writer) {
        w.var_i32(self.action.to_raw());
        self.position.encode(w);
        w.var_i32(self.face);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacySetItemSlot {
    pub container_id: u8,
    pub slots: Vec<u8>,
}

impl LegacySetItemSlot {
    pub(crate) fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            container_id: r.u8()?,
            slots: read_bytes(r, MAX_LEGACY_SLOTS_LEN)?,
        })
    }

    pub(crate) fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.u8(self.container_id);
        w.byte_array(&self.slots)
    }
}

wire_enum!(InventorySourceType: u32 {
    Container = 0,
    Global = 1,
    World = 2,
    Creative = 3,
    Todo = 99_999,
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryAction {
    pub source_type: InventorySourceType,
    pub window_id: Option<i8>,
    pub source_flags: Option<u32>,
    pub slot: u32,
    pub old_item: ItemInstance,
    pub new_item: ItemInstance,
}

impl InventoryAction {
    pub(crate) const MIN_SIZE: usize = 4 + 2 * ItemInstance::MIN_SIZE;

    pub(crate) fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            source_type: InventorySourceType::from_raw(r.var_u32()?)?,
            window_id: read_optional(r, |r| r.i8())?,
            source_flags: read_optional(r, |r| r.var_u32())?,
            slot: r.var_u32()?,
            old_item: ItemInstance::decode(r)?,
            new_item: ItemInstance::decode(r)?,
        })
    }

    pub(crate) fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u32(self.source_type.to_raw());
        write_optional(w, self.window_id.as_ref(), |w, id| {
            w.i8(*id);
            Ok(())
        })?;
        write_optional(w, self.source_flags.as_ref(), |w, f| {
            w.var_u32(*f);
            Ok(())
        })?;
        w.var_u32(self.slot);
        self.old_item.encode(w)?;
        self.new_item.encode(w)
    }
}

wire_enum!(UseItemAction: i32 {
    ClickBlock = 0,
    ClickAir = 1,
    BreakBlock = 2,
    UseAsAttack = 3,
});

wire_enum!(TriggerType: u8 {
    Unknown = 0,
    PlayerInput = 1,
    SimulationTick = 2,
});

wire_enum!(PredictedResult: u8 {
    Failure = 0,
    Success = 1,
});

#[derive(Debug, Clone, PartialEq)]
pub struct UseItemTransaction {
    pub legacy_request_id: i32,
    pub legacy_set_item_slots: Option<Vec<LegacySetItemSlot>>,
    pub actions: Vec<InventoryAction>,
    pub action_type: UseItemAction,
    pub trigger_type: TriggerType,
    pub block_position: BlockPos,
    pub block_face: u8,
    pub hotbar_slot: i32,
    pub hand: u8,
    pub held_item: ItemInstance,
    pub position: Vec3,
    pub clicked_position: Vec3,
    pub block_runtime_id: u32,
    pub client_prediction: PredictedResult,
    pub client_cooldown_state: u8,
}

impl UseItemTransaction {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let legacy_request_id = r.var_i32()?;
        let legacy_set_item_slots = read_optional(r, |r| {
            read_list(r, MAX_LEGACY_SET_ITEM_SLOTS, 2, LegacySetItemSlot::decode)
        })?;
        let actions = read_list(
            r,
            MAX_INVENTORY_ACTIONS,
            InventoryAction::MIN_SIZE,
            InventoryAction::decode,
        )?;
        Ok(Self {
            legacy_request_id,
            legacy_set_item_slots,
            actions,
            ..Self::decode_data(r)?
        })
    }

    pub(crate) fn decode_data(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let action_type = UseItemAction::from_raw(r.var_i32()?)?;
        Ok(Self {
            legacy_request_id: 0,
            legacy_set_item_slots: None,
            actions: Vec::new(),
            action_type,
            trigger_type: TriggerType::from_raw(r.u8()?)?,
            block_position: BlockPos::decode(r)?,
            block_face: r.u8()?,
            hotbar_slot: r.var_i32()?,
            hand: r.u8()?,
            held_item: ItemInstance::decode(r)?,
            position: Vec3::decode(r)?,
            clicked_position: Vec3::decode(r)?,
            block_runtime_id: r.var_u32()?,
            client_prediction: PredictedResult::from_raw(r.u8()?)?,
            client_cooldown_state: r.u8()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.legacy_request_id);
        write_optional(w, self.legacy_set_item_slots.as_ref(), |w, slots| {
            write_list(w, slots, |w, s| s.encode(w))
        })?;
        write_list(w, &self.actions, |w, a| a.encode(w))?;
        self.encode_data(w)
    }

    pub(crate) fn encode_data(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.action_type.to_raw());
        w.u8(self.trigger_type.to_raw());
        self.block_position.encode(w);
        w.u8(self.block_face);
        w.var_i32(self.hotbar_slot);
        w.u8(self.hand);
        self.held_item.encode(w)?;
        self.position.encode(w);
        self.clicked_position.encode(w);
        w.var_u32(self.block_runtime_id);
        w.u8(self.client_prediction.to_raw());
        w.u8(self.client_cooldown_state);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerAuthInput {
    pub pitch: f32,
    pub yaw: f32,
    pub position: Vec3,
    pub move_vector: Vec2,
    pub head_yaw: f32,
    pub input_flags: InputFlags,
    pub input_mode: InputMode,
    pub play_mode: PlayMode,
    pub interaction_model: InteractionModel,
    pub interact_pitch: f32,
    pub interact_yaw: f32,
    pub tick: u64,
    pub delta: Vec3,
    pub item_interaction: Option<Box<UseItemTransaction>>,
    pub item_stack_request: Option<Box<StackRequest>>,
    pub block_actions: Option<Vec<PlayerBlockAction>>,
    pub vehicle_rotation: Option<Vec2>,
    pub client_predicted_vehicle: Option<i64>,
    pub analogue_move_vector: Vec2,
    pub camera_orientation: Vec3,
    pub raw_move_vector: Vec2,
}

impl Packet for PlayerAuthInput {
    const ID: u32 = 144;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let pitch = r.f32_le()?;
        let yaw = r.f32_le()?;
        let position = Vec3::decode(r)?;
        let move_vector = Vec2::decode(r)?;
        let head_yaw = r.f32_le()?;
        let input_flags = InputFlags::decode(r)?;
        let input_mode = InputMode::from_raw(r.var_u32()?)?;
        let play_mode = PlayMode::from_raw(r.var_u32()?)?;
        let interaction_model = InteractionModel::from_raw(r.var_i32()?)?;
        let interact_pitch = r.f32_le()?;
        let interact_yaw = r.f32_le()?;
        let tick = r.var_u64()?;
        let delta = Vec3::decode(r)?;
        let item_interaction = read_optional(r, |r| UseItemTransaction::decode(r).map(Box::new))?;
        let item_stack_request = read_optional(r, |r| StackRequest::decode(r).map(Box::new))?;
        let block_actions = read_optional(r, |r| {
            read_list(r, MAX_BLOCK_ACTIONS, 5, PlayerBlockAction::decode)
        })?;
        Ok(Self {
            pitch,
            yaw,
            position,
            move_vector,
            head_yaw,
            input_flags,
            input_mode,
            play_mode,
            interaction_model,
            interact_pitch,
            interact_yaw,
            tick,
            delta,
            item_interaction,
            item_stack_request,
            block_actions,
            vehicle_rotation: read_optional(r, Vec2::decode)?,
            client_predicted_vehicle: read_optional(r, |r| r.var_i64())?,
            analogue_move_vector: Vec2::decode(r)?,
            camera_orientation: Vec3::decode(r)?,
            raw_move_vector: Vec2::decode(r)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.f32_le(self.pitch);
        w.f32_le(self.yaw);
        self.position.encode(w);
        self.move_vector.encode(w);
        w.f32_le(self.head_yaw);
        self.input_flags.encode(w);
        w.var_u32(self.input_mode.to_raw());
        w.var_u32(self.play_mode.to_raw());
        w.var_i32(self.interaction_model.to_raw());
        w.f32_le(self.interact_pitch);
        w.f32_le(self.interact_yaw);
        w.var_u64(self.tick);
        self.delta.encode(w);
        write_optional(w, self.item_interaction.as_ref(), |w, t| t.encode(w))?;
        write_optional(w, self.item_stack_request.as_ref(), |w, q| q.encode(w))?;
        write_optional(w, self.block_actions.as_ref(), |w, actions| {
            write_list(w, actions, |w, a| {
                a.encode(w);
                Ok(())
            })
        })?;
        write_optional(w, self.vehicle_rotation.as_ref(), |w, v| {
            v.encode(w);
            Ok(())
        })?;
        write_optional(w, self.client_predicted_vehicle.as_ref(), |w, id| {
            w.var_i64(*id);
            Ok(())
        })?;
        self.analogue_move_vector.encode(w);
        self.camera_orientation.encode(w);
        self.raw_move_vector.encode(w);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::{encode, round_trip};

    fn idle() -> PlayerAuthInput {
        let mut input_flags = InputFlags::default();
        input_flags.insert(InputFlag::VerticalCollision);
        PlayerAuthInput {
            pitch: 0.0,
            yaw: 45.0,
            position: Vec3 {
                x: 0.5,
                y: -57.38,
                z: 0.5,
            },
            move_vector: Vec2::default(),
            head_yaw: 45.0,
            input_flags,
            input_mode: InputMode::Mouse,
            play_mode: PlayMode::Normal,
            interaction_model: InteractionModel::Crosshair,
            interact_pitch: 0.0,
            interact_yaw: 45.0,
            tick: 1234,
            delta: Vec3 {
                x: 0.0,
                y: -0.0784,
                z: 0.0,
            },
            item_interaction: None,
            item_stack_request: None,
            block_actions: None,
            vehicle_rotation: None,
            client_predicted_vehicle: None,
            analogue_move_vector: Vec2::default(),
            camera_orientation: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            raw_move_vector: Vec2::default(),
        }
    }

    fn action() -> InventoryAction {
        InventoryAction {
            source_type: InventorySourceType::World,
            window_id: None,
            source_flags: Some(0),
            slot: 0,
            old_item: ItemInstance::default(),
            new_item: ItemInstance::default(),
        }
    }

    fn transaction() -> UseItemTransaction {
        UseItemTransaction {
            legacy_request_id: 0,
            legacy_set_item_slots: Some(vec![LegacySetItemSlot {
                container_id: 28,
                slots: vec![0, 1],
            }]),
            actions: vec![action()],
            action_type: UseItemAction::BreakBlock,
            trigger_type: TriggerType::PlayerInput,
            block_position: BlockPos { x: 0, y: -61, z: 0 },
            block_face: 1,
            hotbar_slot: 0,
            hand: 0,
            held_item: ItemInstance::default(),
            position: Vec3::default(),
            clicked_position: Vec3::default(),
            block_runtime_id: 7,
            client_prediction: PredictedResult::Success,
            client_cooldown_state: 0,
        }
    }

    #[test]
    fn idle_input_round_trip() {
        round_trip(&idle());
    }

    #[test]
    fn full_input_round_trip() {
        let mut input = idle();
        for f in [
            InputFlag::Ascend,
            InputFlag::PerformItemInteraction,
            InputFlag::PerformBlockActions,
            InputFlag::SwapOffhand,
        ] {
            input.input_flags.insert(f);
        }
        input.item_interaction = Some(Box::new(transaction()));
        input.block_actions = Some(vec![PlayerBlockAction {
            action: PlayerAction::START_BREAK,
            position: BlockPos { x: 1, y: -61, z: 2 },
            face: 1,
        }]);
        input.vehicle_rotation = Some(Vec2 { x: 1.0, y: 2.0 });
        input.client_predicted_vehicle = Some(-9);
        round_trip(&input);
        assert_eq!(input.input_flags.len(), 5);
    }

    fn with_flags(ids: &[i32]) -> Vec<u8> {
        let bytes = encode(&idle());
        let mut w = Writer::new();
        w.bytes(bytes.get(..32).unwrap_or_default());
        w.var_u32(ids.len() as u32);
        for id in ids {
            w.var_i32(*id);
        }
        w.bytes(bytes.get(34..).unwrap_or_default());
        w.into_inner()
    }

    #[test]
    fn input_flags_are_validated() {
        assert_eq!(
            decode_body::<PlayerAuthInput>(&with_flags(&[50])),
            Ok(idle())
        );
        assert_eq!(
            decode_body::<PlayerAuthInput>(&with_flags(&[50, 50])),
            Err(DecodeError::InvalidValue("duplicate input flag"))
        );
        assert_eq!(
            decode_body::<PlayerAuthInput>(&with_flags(&[66])),
            Err(DecodeError::InvalidValue("InputFlag"))
        );
        assert_eq!(
            decode_body::<PlayerAuthInput>(&with_flags(&[-1])),
            Err(DecodeError::InvalidValue("InputFlag"))
        );
        let too_many: Vec<i32> = (0..=INPUT_FLAG_COUNT as i32).collect();
        assert!(matches!(
            decode_body::<PlayerAuthInput>(&with_flags(&too_many)),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }

    #[test]
    fn unordered_flags_are_accepted() {
        let mut expected = idle();
        expected.input_flags.insert(InputFlag::Up);
        assert_eq!(
            decode_body::<PlayerAuthInput>(&with_flags(&[50, 10])),
            Ok(expected)
        );
    }

    #[test]
    fn enums_out_of_range_are_rejected() {
        let mut bytes = encode(&idle());
        if let Some(mode) = bytes.get_mut(34) {
            *mode = 6;
        }
        assert_eq!(
            decode_body::<PlayerAuthInput>(&bytes),
            Err(DecodeError::InvalidValue("InputMode"))
        );
        let mut bytes = encode(&idle());
        if let Some(mode) = bytes.get_mut(35) {
            *mode = 9;
        }
        assert_eq!(
            decode_body::<PlayerAuthInput>(&bytes),
            Err(DecodeError::InvalidValue("PlayMode"))
        );
        let mut bytes = encode(&idle());
        if let Some(model) = bytes.get_mut(36) {
            *model = 6;
        }
        assert_eq!(
            decode_body::<PlayerAuthInput>(&bytes),
            Err(DecodeError::InvalidValue("InteractionModel"))
        );
    }

    fn tail_offset() -> usize {
        encode(&idle()).len() - (5 + 8 + 12 + 8)
    }

    fn with_tail(optional_section: &[u8]) -> Vec<u8> {
        let bytes = encode(&idle());
        let at = tail_offset();
        let mut w = Writer::new();
        w.bytes(bytes.get(..at).unwrap_or_default());
        w.bytes(optional_section);
        w.bytes(bytes.get(at + 5..).unwrap_or_default());
        w.into_inner()
    }

    #[test]
    fn item_stack_request_is_decoded() {
        assert_eq!(
            decode_body::<PlayerAuthInput>(&with_tail(&[0, 0, 0, 0, 0])),
            Ok(idle())
        );
        let mut expected = idle();
        expected.item_stack_request = Some(Box::new(StackRequest {
            request_id: -1,
            actions: Vec::new(),
            filter_strings: Vec::new(),
            filter_cause: 0,
        }));
        assert_eq!(
            decode_body::<PlayerAuthInput>(&with_tail(&[0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0])),
            Ok(expected)
        );
        assert!(decode_body::<PlayerAuthInput>(&with_tail(&[0, 1, 1, 0, 0, 0, 0, 0])).is_err());
    }

    #[test]
    fn block_actions_are_bounded() {
        let mut w = Writer::new();
        w.bytes(&[0, 0, 1]);
        w.var_u32(MAX_BLOCK_ACTIONS as u32 + 1);
        w.bytes(&[0; 5 * (MAX_BLOCK_ACTIONS + 1) + 2]);
        assert!(matches!(
            decode_body::<PlayerAuthInput>(&with_tail(w.as_slice())),
            Err(DecodeError::LengthTooLarge { .. })
        ));
        let mut w = Writer::new();
        w.bytes(&[0, 0, 1, 1]);
        w.var_i32(39);
        w.bytes(&[0, 0, 0, 0, 0, 0]);
        assert_eq!(
            decode_body::<PlayerAuthInput>(&with_tail(w.as_slice())),
            Err(DecodeError::InvalidValue("PlayerAction"))
        );
    }

    #[test]
    fn transaction_bounds() {
        let mut input = idle();
        let mut t = transaction();
        t.actions = vec![action(); MAX_INVENTORY_ACTIONS + 1];
        input.item_interaction = Some(Box::new(t));
        assert!(matches!(
            decode_body::<PlayerAuthInput>(&encode(&input)),
            Err(DecodeError::LengthTooLarge { .. })
        ));
        let mut t = transaction();
        t.legacy_set_item_slots = Some(vec![LegacySetItemSlot {
            container_id: 0,
            slots: vec![0; MAX_LEGACY_SLOTS_LEN + 1],
        }]);
        input.item_interaction = Some(Box::new(t));
        assert!(matches!(
            decode_body::<PlayerAuthInput>(&encode(&input)),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }
}
