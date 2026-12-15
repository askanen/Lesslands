use super::common::{BlockPos, Vec3, read_list, read_optional, write_list, write_optional};
use super::item::ItemInstance;
use super::limits::{MAX_CONTAINER_SLOTS, MAX_INVENTORY_ACTIONS, MAX_LEGACY_SET_ITEM_SLOTS};
use super::player_auth_input::{InventoryAction, LegacySetItemSlot, UseItemTransaction};
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

pub mod window {
    pub const INVENTORY: u32 = 0;
    pub const OFFHAND: u32 = 119;
    pub const ARMOUR: u32 = 120;
    pub const UI: u32 = 124;
}

pub mod container {
    pub const ARMOR: u8 = 6;
    pub const LEVEL_ENTITY: u8 = 7;
    pub const COMBINED_HOTBAR_AND_INVENTORY: u8 = 12;
    pub const CRAFTING_INPUT: u8 = 13;
    pub const HOTBAR: u8 = 28;
    pub const INVENTORY: u8 = 29;
    pub const OFFHAND: u8 = 34;
    pub const BARREL: u8 = 58;
    pub const CURSOR: u8 = 59;
    pub const CREATED_OUTPUT: u8 = 60;
}

pub mod container_type {
    pub const INVENTORY: u8 = 0xFF;
    pub const NONE: u8 = 0xF7;
}

pub mod interact_action {
    pub const LEAVE_VEHICLE: u8 = 3;
    pub const MOUSE_OVER_ENTITY: u8 = 4;
    pub const NPC_OPEN: u8 = 5;
    pub const OPEN_INVENTORY: u8 = 6;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct FullContainerName {
    pub container_id: u8,
    pub dynamic_id: Option<u32>,
}

impl FullContainerName {
    pub const MIN_SIZE: usize = 2;

    pub const fn of(container_id: u8) -> Self {
        Self {
            container_id,
            dynamic_id: None,
        }
    }

    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            container_id: r.u8()?,
            dynamic_id: read_optional(r, |r| r.u32_le())?,
        })
    }

    pub fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.u8(self.container_id);
        write_optional(w, self.dynamic_id.as_ref(), |w, id| {
            w.u32_le(*id);
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryContent {
    pub window_id: u32,
    pub content: Vec<ItemInstance>,
    pub container: FullContainerName,
    pub storage_item: ItemInstance,
}

impl Packet for InventoryContent {
    const ID: u32 = 49;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            window_id: r.var_u32()?,
            content: read_list(
                r,
                MAX_CONTAINER_SLOTS,
                ItemInstance::MIN_SIZE,
                ItemInstance::decode,
            )?,
            container: FullContainerName::decode(r)?,
            storage_item: ItemInstance::decode(r)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u32(self.window_id);
        write_list(w, &self.content, |w, i| i.encode(w))?;
        self.container.encode(w)?;
        self.storage_item.encode(w)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventorySlot {
    pub window_id: u32,
    pub slot: u32,
    pub container: Option<FullContainerName>,
    pub storage_item: Option<ItemInstance>,
    pub new_item: ItemInstance,
}

impl Packet for InventorySlot {
    const ID: u32 = 50;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            window_id: r.var_u32()?,
            slot: r.var_u32()?,
            container: read_optional(r, FullContainerName::decode)?,
            storage_item: read_optional(r, ItemInstance::decode)?,
            new_item: ItemInstance::decode(r)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u32(self.window_id);
        w.var_u32(self.slot);
        write_optional(w, self.container.as_ref(), |w, c| c.encode(w))?;
        write_optional(w, self.storage_item.as_ref(), |w, i| i.encode(w))?;
        self.new_item.encode(w)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MobEquipment {
    pub entity_runtime_id: u64,
    pub new_item: ItemInstance,
    pub inventory_slot: u8,
    pub hotbar_slot: u8,
    pub window_id: u8,
}

impl Packet for MobEquipment {
    const ID: u32 = 31;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_runtime_id: r.var_u64()?,
            new_item: ItemInstance::decode(r)?,
            inventory_slot: r.u8()?,
            hotbar_slot: r.u8()?,
            window_id: r.u8()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u64(self.entity_runtime_id);
        self.new_item.encode(w)?;
        w.u8(self.inventory_slot);
        w.u8(self.hotbar_slot);
        w.u8(self.window_id);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interact {
    pub action: u8,
    pub target_runtime_id: u64,
    pub position: Option<Vec3>,
}

impl Packet for Interact {
    const ID: u32 = 33;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            action: r.u8()?,
            target_runtime_id: r.var_u64()?,
            position: read_optional(r, Vec3::decode)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.u8(self.action);
        w.var_u64(self.target_runtime_id);
        write_optional(w, self.position.as_ref(), |w, p| {
            p.encode(w);
            Ok(())
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerOpen {
    pub window_id: u8,
    pub container_type: u8,
    pub position: BlockPos,
    pub entity_unique_id: i64,
}

impl Packet for ContainerOpen {
    const ID: u32 = 46;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            window_id: r.u8()?,
            container_type: r.u8()?,
            position: BlockPos::decode(r)?,
            entity_unique_id: r.var_i64()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.u8(self.window_id);
        w.u8(self.container_type);
        self.position.encode(w);
        w.var_i64(self.entity_unique_id);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerClose {
    pub window_id: u8,
    pub container_type: u8,
    pub server_side: bool,
}

impl Packet for ContainerClose {
    const ID: u32 = 47;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            window_id: r.u8()?,
            container_type: r.u8()?,
            server_side: r.bool()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.u8(self.window_id);
        w.u8(self.container_type);
        w.bool(self.server_side);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UseItemOnEntity {
    pub target_runtime_id: u64,
    pub action_type: i32,
    pub hotbar_slot: i32,
    pub hand: u8,
    pub held_item: ItemInstance,
    pub position: Vec3,
    pub clicked_position: Vec3,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseItem {
    pub action_type: i32,
    pub hotbar_slot: i32,
    pub held_item: ItemInstance,
    pub head_position: Vec3,
    pub hand: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransactionData {
    Normal,
    Mismatch,
    UseItem(Box<UseItemTransaction>),
    UseItemOnEntity(Box<UseItemOnEntity>),
    ReleaseItem(Box<ReleaseItem>),
}

impl TransactionData {
    fn kind(&self) -> u32 {
        match self {
            Self::Normal => 0,
            Self::Mismatch => 1,
            Self::UseItem(_) => 2,
            Self::UseItemOnEntity(_) => 3,
            Self::ReleaseItem(_) => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct InventoryTransaction {
    pub legacy_request_id: i32,
    pub legacy_set_item_slots: Option<Vec<LegacySetItemSlot>>,
    pub actions: Vec<InventoryAction>,
    pub data: TransactionData,
}

impl Packet for InventoryTransaction {
    const ID: u32 = 30;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let legacy_request_id = r.var_i32()?;
        let legacy_set_item_slots = read_optional(r, |r| {
            read_list(r, MAX_LEGACY_SET_ITEM_SLOTS, 2, LegacySetItemSlot::decode)
        })?;
        let kind = r.var_u32()?;
        let actions = read_list(
            r,
            MAX_INVENTORY_ACTIONS,
            InventoryAction::MIN_SIZE,
            InventoryAction::decode,
        )?;
        let data = match kind {
            0 => TransactionData::Normal,
            1 => TransactionData::Mismatch,
            2 => TransactionData::UseItem(Box::new(UseItemTransaction::decode_data(r)?)),
            3 => TransactionData::UseItemOnEntity(Box::new(UseItemOnEntity {
                target_runtime_id: r.var_u64()?,
                action_type: r.var_i32()?,
                hotbar_slot: r.var_i32()?,
                hand: r.u8()?,
                held_item: ItemInstance::decode(r)?,
                position: Vec3::decode(r)?,
                clicked_position: Vec3::decode(r)?,
            })),
            4 => TransactionData::ReleaseItem(Box::new(ReleaseItem {
                action_type: r.var_i32()?,
                hotbar_slot: r.var_i32()?,
                held_item: ItemInstance::decode(r)?,
                head_position: Vec3::decode(r)?,
                hand: r.u8()?,
            })),
            _ => return Err(DecodeError::InvalidValue("transaction type")),
        };
        Ok(Self {
            legacy_request_id,
            legacy_set_item_slots,
            actions,
            data,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.legacy_request_id);
        write_optional(w, self.legacy_set_item_slots.as_ref(), |w, slots| {
            write_list(w, slots, |w, s| s.encode(w))
        })?;
        w.var_u32(self.data.kind());
        write_list(w, &self.actions, |w, a| a.encode(w))?;
        match &self.data {
            TransactionData::Normal | TransactionData::Mismatch => Ok(()),
            TransactionData::UseItem(t) => t.encode_data(w),
            TransactionData::UseItemOnEntity(t) => {
                w.var_u64(t.target_runtime_id);
                w.var_i32(t.action_type);
                w.var_i32(t.hotbar_slot);
                w.u8(t.hand);
                t.held_item.encode(w)?;
                t.position.encode(w);
                t.clicked_position.encode(w);
                Ok(())
            }
            TransactionData::ReleaseItem(t) => {
                w.var_i32(t.action_type);
                w.var_i32(t.hotbar_slot);
                t.held_item.encode(w)?;
                t.head_position.encode(w);
                w.u8(t.hand);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::round_trip;
    use crate::packets::player_auth_input::InventorySourceType;

    fn dirt() -> ItemInstance {
        ItemInstance {
            network_id: 3,
            count: 12,
            metadata: 0,
            stack_network_id: Some(7),
            block_runtime_id: 99,
            user_data: vec![0; 10],
        }
    }

    #[test]
    fn inventory_packets_round_trip() {
        round_trip(&InventoryContent {
            window_id: window::INVENTORY,
            content: vec![dirt(), ItemInstance::default()],
            container: FullContainerName::default(),
            storage_item: ItemInstance::default(),
        });
        round_trip(&InventorySlot {
            window_id: window::UI,
            slot: 0,
            container: Some(FullContainerName {
                container_id: container::CURSOR,
                dynamic_id: Some(3),
            }),
            storage_item: None,
            new_item: dirt(),
        });
        round_trip(&MobEquipment {
            entity_runtime_id: 1,
            new_item: dirt(),
            inventory_slot: 2,
            hotbar_slot: 2,
            window_id: 0,
        });
        round_trip(&Interact {
            action: interact_action::OPEN_INVENTORY,
            target_runtime_id: 1,
            position: Some(Vec3::default()),
        });
        round_trip(&ContainerOpen {
            window_id: 0,
            container_type: container_type::INVENTORY,
            position: BlockPos { x: 0, y: -60, z: 0 },
            entity_unique_id: -1,
        });
        round_trip(&ContainerClose {
            window_id: 0,
            container_type: container_type::NONE,
            server_side: false,
        });
    }

    fn drop_transaction() -> InventoryTransaction {
        InventoryTransaction {
            legacy_request_id: 0,
            legacy_set_item_slots: None,
            actions: vec![
                InventoryAction {
                    source_type: InventorySourceType::World,
                    window_id: None,
                    source_flags: Some(0),
                    slot: 0,
                    old_item: ItemInstance::default(),
                    new_item: dirt(),
                },
                InventoryAction {
                    source_type: InventorySourceType::Container,
                    window_id: Some(0),
                    source_flags: None,
                    slot: 0,
                    old_item: dirt(),
                    new_item: ItemInstance::default(),
                },
            ],
            data: TransactionData::Normal,
        }
    }

    #[test]
    fn transactions_round_trip() {
        round_trip(&drop_transaction());
        let mut release = drop_transaction();
        release.actions.clear();
        release.data = TransactionData::ReleaseItem(Box::new(ReleaseItem {
            action_type: 0,
            hotbar_slot: 1,
            held_item: dirt(),
            head_position: Vec3::default(),
            hand: 0,
        }));
        round_trip(&release);
        release.data = TransactionData::UseItemOnEntity(Box::new(UseItemOnEntity {
            target_runtime_id: 4,
            action_type: 1,
            hotbar_slot: 0,
            hand: 0,
            held_item: ItemInstance::default(),
            position: Vec3::default(),
            clicked_position: Vec3::default(),
        }));
        round_trip(&release);
    }

    #[test]
    fn unknown_transaction_types_are_rejected() {
        let mut w = Writer::new();
        w.var_i32(0);
        w.bool(false);
        w.var_u32(5);
        w.var_u32(0);
        assert_eq!(
            decode_body::<InventoryTransaction>(w.as_slice()),
            Err(DecodeError::InvalidValue("transaction type"))
        );
    }
}
