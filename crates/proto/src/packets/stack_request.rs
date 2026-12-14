use super::common::{
    read_bytes, read_list, read_optional, read_string, write_list, write_optional,
};
use super::inventory::FullContainerName;
use super::limits::{
    MAX_FILTER_STRINGS, MAX_ITEM_USER_DATA_LEN, MAX_RESPONSE_CONTAINERS, MAX_RESPONSE_SLOTS,
    MAX_SHORT_STRING_LEN, MAX_STACK_ACTIONS, MAX_STACK_INGREDIENTS, MAX_STACK_REQUESTS,
    MAX_STACK_RESULTS,
};
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

pub mod status {
    pub const OK: u8 = 0;
    pub const ERROR: u8 = 1;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SlotRef {
    pub container: FullContainerName,
    pub slot: u8,
    pub stack_network_id: i32,
}

impl SlotRef {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            container: FullContainerName::decode(r)?,
            slot: r.u8()?,
            stack_network_id: r.i32_le()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.container.encode(w)?;
        w.u8(self.slot);
        w.i32_le(self.stack_network_id);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemDescriptor {
    Invalid,
    Default { name: String, metadata: i32 },
    MoLang { expression: String, version: i16 },
    ItemTag { tag: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescriptorCount {
    pub descriptor: ItemDescriptor,
    pub count: u16,
}

impl DescriptorCount {
    const MIN_SIZE: usize = 4;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let variant = r.var_u32()?;
        r.u8()?;
        let descriptor = match variant {
            0 => ItemDescriptor::Invalid,
            1 => ItemDescriptor::Default {
                name: read_string(r, MAX_SHORT_STRING_LEN)?,
                metadata: r.var_i32()?,
            },
            2 => ItemDescriptor::MoLang {
                expression: read_string(r, MAX_SHORT_STRING_LEN)?,
                version: r.i16_le()?,
            },
            3 => ItemDescriptor::ItemTag {
                tag: read_string(r, MAX_SHORT_STRING_LEN)?,
            },
            _ => return Err(DecodeError::InvalidValue("item descriptor")),
        };
        Ok(Self {
            descriptor,
            count: r.u16_le()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        let variant: u8 = match self.descriptor {
            ItemDescriptor::Invalid => 0,
            ItemDescriptor::Default { .. } => 1,
            ItemDescriptor::MoLang { .. } => 2,
            ItemDescriptor::ItemTag { .. } => 3,
        };
        w.var_u32(u32::from(variant));
        w.u8(variant);
        match &self.descriptor {
            ItemDescriptor::Invalid => {}
            ItemDescriptor::Default { name, metadata } => {
                w.string(name)?;
                w.var_i32(*metadata);
            }
            ItemDescriptor::MoLang {
                expression,
                version,
            } => {
                w.string(expression)?;
                w.i16_le(*version);
            }
            ItemDescriptor::ItemTag { tag } => w.string(tag)?,
        }
        w.u16_le(self.count);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultItem {
    pub identifier: Option<(String, i32)>,
    pub count: i16,
    pub block_runtime_id: u32,
    pub user_data: Vec<u8>,
}

impl ResultItem {
    const MIN_SIZE: usize = 6;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let variant = r.var_u32()?;
        r.u8()?;
        let identifier = match variant {
            0 => None,
            1 => Some((read_string(r, MAX_SHORT_STRING_LEN)?, r.var_i32()?)),
            _ => return Err(DecodeError::InvalidValue("result item descriptor")),
        };
        Ok(Self {
            identifier,
            count: r.i16_le()?,
            block_runtime_id: r.var_u32()?,
            user_data: read_bytes(r, MAX_ITEM_USER_DATA_LEN)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        let variant = u8::from(self.identifier.is_some());
        w.var_u32(u32::from(variant));
        w.u8(variant);
        if let Some((name, metadata)) = &self.identifier {
            w.string(name)?;
            w.var_i32(*metadata);
        }
        w.i16_le(self.count);
        w.var_u32(self.block_runtime_id);
        w.byte_array(&self.user_data)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StackAction {
    Take {
        count: u8,
        source: SlotRef,
        destination: SlotRef,
    },
    Place {
        count: u8,
        source: SlotRef,
        destination: SlotRef,
    },
    Swap {
        source: SlotRef,
        destination: SlotRef,
    },
    Drop {
        count: u8,
        source: SlotRef,
        randomly: bool,
    },
    Destroy {
        count: u8,
        source: SlotRef,
    },
    Consume {
        count: u8,
        source: SlotRef,
    },
    Create {
        results_slot: u8,
    },
    LabTableCombine,
    BeaconPayment {
        primary: i32,
        secondary: i32,
    },
    MineBlock {
        hotbar_slot: i32,
        predicted_durability: i32,
        stack_network_id: i32,
    },
    CraftRecipe {
        recipe_network_id: u32,
        crafts: u8,
    },
    AutoCraftRecipe {
        recipe_network_id: u32,
        crafts: u8,
        ingredients: Vec<DescriptorCount>,
    },
    CraftCreative {
        creative_item_network_id: u32,
        crafts: u8,
    },
    CraftRecipeOptional {
        recipe_network_id: u32,
        filter_string_index: i32,
    },
    CraftGrindstone {
        recipe_network_id: i32,
        crafts: u8,
        cost: i32,
    },
    CraftLoom {
        pattern: String,
        times: u8,
    },
    CraftDiscPress {
        track: String,
        crafts: u8,
    },
    CraftNonImplemented,
    CraftResultsDeprecated {
        results: Vec<ResultItem>,
        times: u8,
    },
}

impl StackAction {
    const MIN_SIZE: usize = 2;
    const LAST_VARIANT: u32 = 18;

    pub fn variant(&self) -> u32 {
        match self {
            Self::Take { .. } => 0,
            Self::Place { .. } => 1,
            Self::Swap { .. } => 2,
            Self::Drop { .. } => 3,
            Self::Destroy { .. } => 4,
            Self::Consume { .. } => 5,
            Self::Create { .. } => 6,
            Self::LabTableCombine => 7,
            Self::BeaconPayment { .. } => 8,
            Self::MineBlock { .. } => 9,
            Self::CraftRecipe { .. } => 10,
            Self::AutoCraftRecipe { .. } => 11,
            Self::CraftCreative { .. } => 12,
            Self::CraftRecipeOptional { .. } => 13,
            Self::CraftGrindstone { .. } => 14,
            Self::CraftLoom { .. } => 15,
            Self::CraftDiscPress { .. } => 16,
            Self::CraftNonImplemented => 17,
            Self::CraftResultsDeprecated { .. } => 18,
        }
    }

    fn legacy_id(variant: u32) -> u8 {
        let id = if variant >= 7 { variant + 2 } else { variant };
        u8::try_from(id).unwrap_or(u8::MAX)
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let variant = r.var_u32()?;
        r.u8()?;
        if variant > Self::LAST_VARIANT {
            return Err(DecodeError::InvalidValue("stack request action"));
        }
        Ok(match variant {
            0 => Self::Take {
                count: r.u8()?,
                source: SlotRef::decode(r)?,
                destination: SlotRef::decode(r)?,
            },
            1 => Self::Place {
                count: r.u8()?,
                source: SlotRef::decode(r)?,
                destination: SlotRef::decode(r)?,
            },
            2 => Self::Swap {
                source: SlotRef::decode(r)?,
                destination: SlotRef::decode(r)?,
            },
            3 => Self::Drop {
                count: r.u8()?,
                source: SlotRef::decode(r)?,
                randomly: r.bool()?,
            },
            4 => Self::Destroy {
                count: r.u8()?,
                source: SlotRef::decode(r)?,
            },
            5 => Self::Consume {
                count: r.u8()?,
                source: SlotRef::decode(r)?,
            },
            6 => Self::Create {
                results_slot: r.u8()?,
            },
            7 => Self::LabTableCombine,
            8 => Self::BeaconPayment {
                primary: r.var_i32()?,
                secondary: r.var_i32()?,
            },
            9 => Self::MineBlock {
                hotbar_slot: r.var_i32()?,
                predicted_durability: r.var_i32()?,
                stack_network_id: r.i32_le()?,
            },
            10 => Self::CraftRecipe {
                recipe_network_id: r.var_u32()?,
                crafts: r.u8()?,
            },
            11 => Self::AutoCraftRecipe {
                recipe_network_id: r.var_u32()?,
                crafts: r.u8()?,
                ingredients: read_list(
                    r,
                    MAX_STACK_INGREDIENTS,
                    DescriptorCount::MIN_SIZE,
                    DescriptorCount::decode,
                )?,
            },
            12 => Self::CraftCreative {
                creative_item_network_id: r.var_u32()?,
                crafts: r.u8()?,
            },
            13 => Self::CraftRecipeOptional {
                recipe_network_id: r.var_u32()?,
                filter_string_index: r.i32_le()?,
            },
            14 => Self::CraftGrindstone {
                recipe_network_id: r.i32_le()?,
                crafts: r.u8()?,
                cost: r.var_i32()?,
            },
            15 => Self::CraftLoom {
                pattern: read_string(r, MAX_SHORT_STRING_LEN)?,
                times: r.u8()?,
            },
            16 => Self::CraftDiscPress {
                track: read_string(r, MAX_SHORT_STRING_LEN)?,
                crafts: r.u8()?,
            },
            17 => Self::CraftNonImplemented,
            _ => Self::CraftResultsDeprecated {
                results: read_list(
                    r,
                    MAX_STACK_RESULTS,
                    ResultItem::MIN_SIZE,
                    ResultItem::decode,
                )?,
                times: r.u8()?,
            },
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        let variant = self.variant();
        w.var_u32(variant);
        w.u8(Self::legacy_id(variant));
        match self {
            Self::Take {
                count,
                source,
                destination,
            }
            | Self::Place {
                count,
                source,
                destination,
            } => {
                w.u8(*count);
                source.encode(w)?;
                destination.encode(w)?;
            }
            Self::Swap {
                source,
                destination,
            } => {
                source.encode(w)?;
                destination.encode(w)?;
            }
            Self::Drop {
                count,
                source,
                randomly,
            } => {
                w.u8(*count);
                source.encode(w)?;
                w.bool(*randomly);
            }
            Self::Destroy { count, source } | Self::Consume { count, source } => {
                w.u8(*count);
                source.encode(w)?;
            }
            Self::Create { results_slot } => w.u8(*results_slot),
            Self::LabTableCombine | Self::CraftNonImplemented => {}
            Self::BeaconPayment { primary, secondary } => {
                w.var_i32(*primary);
                w.var_i32(*secondary);
            }
            Self::MineBlock {
                hotbar_slot,
                predicted_durability,
                stack_network_id,
            } => {
                w.var_i32(*hotbar_slot);
                w.var_i32(*predicted_durability);
                w.i32_le(*stack_network_id);
            }
            Self::CraftRecipe {
                recipe_network_id,
                crafts,
            } => {
                w.var_u32(*recipe_network_id);
                w.u8(*crafts);
            }
            Self::AutoCraftRecipe {
                recipe_network_id,
                crafts,
                ingredients,
            } => {
                w.var_u32(*recipe_network_id);
                w.u8(*crafts);
                write_list(w, ingredients, |w, i| i.encode(w))?;
            }
            Self::CraftCreative {
                creative_item_network_id,
                crafts,
            } => {
                w.var_u32(*creative_item_network_id);
                w.u8(*crafts);
            }
            Self::CraftRecipeOptional {
                recipe_network_id,
                filter_string_index,
            } => {
                w.var_u32(*recipe_network_id);
                w.i32_le(*filter_string_index);
            }
            Self::CraftGrindstone {
                recipe_network_id,
                crafts,
                cost,
            } => {
                w.i32_le(*recipe_network_id);
                w.u8(*crafts);
                w.var_i32(*cost);
            }
            Self::CraftLoom { pattern, times } => {
                w.string(pattern)?;
                w.u8(*times);
            }
            Self::CraftDiscPress { track, crafts } => {
                w.string(track)?;
                w.u8(*crafts);
            }
            Self::CraftResultsDeprecated { results, times } => {
                write_list(w, results, |w, i| i.encode(w))?;
                w.u8(*times);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackRequest {
    pub request_id: i32,
    pub actions: Vec<StackAction>,
    pub filter_strings: Vec<String>,
    pub filter_cause: i32,
}

impl StackRequest {
    pub const MIN_SIZE: usize = 7;

    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            request_id: r.var_i32()?,
            actions: read_list(
                r,
                MAX_STACK_ACTIONS,
                StackAction::MIN_SIZE,
                StackAction::decode,
            )?,
            filter_strings: read_list(r, MAX_FILTER_STRINGS, 1, |r| {
                read_string(r, MAX_SHORT_STRING_LEN)
            })?,
            filter_cause: r.i32_le()?,
        })
    }

    pub fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.request_id);
        write_list(w, &self.actions, |w, a| a.encode(w))?;
        write_list(w, &self.filter_strings, |w, s| w.string(s))?;
        w.i32_le(self.filter_cause);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemStackRequest {
    pub requests: Vec<StackRequest>,
}

impl Packet for ItemStackRequest {
    const ID: u32 = 147;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            requests: read_list(
                r,
                MAX_STACK_REQUESTS,
                StackRequest::MIN_SIZE,
                StackRequest::decode,
            )?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        write_list(w, &self.requests, |w, q| q.encode(w))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotInfo {
    pub slot: u8,
    pub hotbar_slot: u8,
    pub count: u8,
    pub stack_network_id: Option<i32>,
    pub custom_name: String,
    pub filtered_custom_name: Option<String>,
    pub durability_correction: i32,
}

impl SlotInfo {
    const MIN_SIZE: usize = 7;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let info = Self {
            slot: r.u8()?,
            hotbar_slot: r.u8()?,
            count: r.u8()?,
            stack_network_id: read_optional(r, |r| r.var_i32())?,
            custom_name: read_string(r, MAX_SHORT_STRING_LEN)?,
            filtered_custom_name: read_optional(r, |r| read_string(r, MAX_SHORT_STRING_LEN))?,
            durability_correction: r.var_i32()?,
        };
        if i16::try_from(info.durability_correction).is_err() {
            return Err(DecodeError::InvalidValue("durability correction"));
        }
        Ok(info)
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.u8(self.slot);
        w.u8(self.hotbar_slot);
        w.u8(self.count);
        write_optional(w, self.stack_network_id.as_ref(), |w, id| {
            w.var_i32(*id);
            Ok(())
        })?;
        w.string(&self.custom_name)?;
        write_optional(w, self.filtered_custom_name.as_deref(), |w, s| w.string(s))?;
        w.var_i32(self.durability_correction);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerInfo {
    pub container: FullContainerName,
    pub slots: Vec<SlotInfo>,
}

impl ContainerInfo {
    const MIN_SIZE: usize = FullContainerName::MIN_SIZE + 1;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            container: FullContainerName::decode(r)?,
            slots: read_list(r, MAX_RESPONSE_SLOTS, SlotInfo::MIN_SIZE, SlotInfo::decode)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.container.encode(w)?;
        write_list(w, &self.slots, |w, s| s.encode(w))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackResponse {
    pub status: u8,
    pub request_id: i32,
    pub containers: Option<Vec<ContainerInfo>>,
}

impl StackResponse {
    const MIN_SIZE: usize = 3;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            status: r.u8()?,
            request_id: r.var_i32()?,
            containers: read_optional(r, |r| {
                read_list(
                    r,
                    MAX_RESPONSE_CONTAINERS,
                    ContainerInfo::MIN_SIZE,
                    ContainerInfo::decode,
                )
            })?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.u8(self.status);
        w.var_i32(self.request_id);
        write_optional(w, self.containers.as_deref(), |w, c| {
            write_list(w, c, |w, i| i.encode(w))
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemStackResponse {
    pub responses: Vec<StackResponse>,
}

impl Packet for ItemStackResponse {
    const ID: u32 = 148;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            responses: read_list(
                r,
                MAX_STACK_REQUESTS,
                StackResponse::MIN_SIZE,
                StackResponse::decode,
            )?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        write_list(w, &self.responses, |w, q| q.encode(w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::round_trip;
    use crate::packets::inventory::container;

    fn slot(container_id: u8, slot: u8, id: i32) -> SlotRef {
        SlotRef {
            container: FullContainerName::of(container_id),
            slot,
            stack_network_id: id,
        }
    }

    pub(crate) fn every_action() -> Vec<StackAction> {
        vec![
            StackAction::Take {
                count: 3,
                source: slot(container::HOTBAR, 0, 5),
                destination: slot(container::CURSOR, 0, 0),
            },
            StackAction::Place {
                count: 1,
                source: slot(container::CURSOR, 0, -3),
                destination: slot(container::INVENTORY, 9, 0),
            },
            StackAction::Swap {
                source: slot(container::HOTBAR, 1, 2),
                destination: slot(container::OFFHAND, 1, 0),
            },
            StackAction::Drop {
                count: 1,
                source: slot(container::HOTBAR, 0, 5),
                randomly: false,
            },
            StackAction::Destroy {
                count: 1,
                source: slot(container::CURSOR, 0, 4),
            },
            StackAction::Consume {
                count: 1,
                source: slot(container::CRAFTING_INPUT, 28, 4),
            },
            StackAction::Create { results_slot: 0 },
            StackAction::LabTableCombine,
            StackAction::BeaconPayment {
                primary: 1,
                secondary: -1,
            },
            StackAction::MineBlock {
                hotbar_slot: 0,
                predicted_durability: 58,
                stack_network_id: 5,
            },
            StackAction::CraftRecipe {
                recipe_network_id: 7,
                crafts: 1,
            },
            StackAction::AutoCraftRecipe {
                recipe_network_id: 7,
                crafts: 2,
                ingredients: vec![
                    DescriptorCount {
                        descriptor: ItemDescriptor::Invalid,
                        count: 0,
                    },
                    DescriptorCount {
                        descriptor: ItemDescriptor::Default {
                            name: "minecraft:oak_planks".into(),
                            metadata: 0,
                        },
                        count: 4,
                    },
                    DescriptorCount {
                        descriptor: ItemDescriptor::MoLang {
                            expression: "q.any_tag('x')".into(),
                            version: 10,
                        },
                        count: 1,
                    },
                    DescriptorCount {
                        descriptor: ItemDescriptor::ItemTag {
                            tag: "minecraft:planks".into(),
                        },
                        count: 1,
                    },
                ],
            },
            StackAction::CraftCreative {
                creative_item_network_id: 1,
                crafts: 64,
            },
            StackAction::CraftRecipeOptional {
                recipe_network_id: 1,
                filter_string_index: 0,
            },
            StackAction::CraftGrindstone {
                recipe_network_id: 1,
                crafts: 1,
                cost: 3,
            },
            StackAction::CraftLoom {
                pattern: "bo".into(),
                times: 1,
            },
            StackAction::CraftDiscPress {
                track: "record.otherside".into(),
                crafts: 1,
            },
            StackAction::CraftNonImplemented,
            StackAction::CraftResultsDeprecated {
                results: vec![
                    ResultItem {
                        identifier: Some(("minecraft:stick".into(), 0)),
                        count: 4,
                        block_runtime_id: 0,
                        user_data: vec![0; 10],
                    },
                    ResultItem {
                        identifier: None,
                        count: 0,
                        block_runtime_id: 0,
                        user_data: Vec::new(),
                    },
                ],
                times: 1,
            },
        ]
    }

    #[test]
    fn every_action_round_trips() {
        let p = ItemStackRequest {
            requests: vec![StackRequest {
                request_id: -1,
                actions: every_action(),
                filter_strings: vec!["name".into()],
                filter_cause: 3,
            }],
        };
        round_trip(&p);
    }

    #[test]
    fn variants_skip_the_two_container_actions() {
        for action in every_action() {
            let mut w = Writer::new();
            assert_eq!(action.encode(&mut w), Ok(()));
            let bytes = w.into_inner();
            let variant = action.variant();
            assert_eq!(bytes.first().copied(), Some(variant as u8));
            let legacy = if variant >= 7 { variant + 2 } else { variant };
            assert_eq!(bytes.get(1).copied(), Some(legacy as u8));
        }
    }

    #[test]
    fn mine_block_layout_matches_gophertunnel() {
        let mut w = Writer::new();
        let action = StackAction::MineBlock {
            hotbar_slot: 1,
            predicted_durability: 2,
            stack_network_id: 3,
        };
        assert_eq!(action.encode(&mut w), Ok(()));
        assert_eq!(w.into_inner(), [9, 11, 2, 4, 3, 0, 0, 0]);
    }

    #[test]
    fn unknown_variants_and_legacy_bytes() {
        let mut w = Writer::new();
        w.var_u32(1);
        w.var_i32(-1);
        w.var_u32(1);
        w.var_u32(19);
        w.u8(21);
        w.var_u32(0);
        w.i32_le(0);
        assert_eq!(
            decode_body::<ItemStackRequest>(w.as_slice()),
            Err(DecodeError::InvalidValue("stack request action"))
        );
        let mut w = Writer::new();
        w.var_u32(1);
        w.var_i32(-1);
        w.var_u32(1);
        w.var_u32(7);
        w.u8(0);
        w.var_u32(0);
        w.i32_le(0);
        let decoded = decode_body::<ItemStackRequest>(w.as_slice());
        assert_eq!(
            decoded.map(|p| p.requests.first().and_then(|q| q.actions.first().cloned())),
            Ok(Some(StackAction::LabTableCombine))
        );
    }

    #[test]
    fn responses_round_trip_and_bound_durability() {
        let response = ItemStackResponse {
            responses: vec![
                StackResponse {
                    status: status::OK,
                    request_id: -1,
                    containers: Some(vec![ContainerInfo {
                        container: FullContainerName::of(container::HOTBAR),
                        slots: vec![SlotInfo {
                            slot: 0,
                            hotbar_slot: 0,
                            count: 3,
                            stack_network_id: Some(9),
                            custom_name: String::new(),
                            filtered_custom_name: None,
                            durability_correction: 0,
                        }],
                    }]),
                },
                StackResponse {
                    status: status::ERROR,
                    request_id: -3,
                    containers: None,
                },
            ],
        };
        round_trip(&response);
        let mut w = Writer::new();
        w.var_u32(1);
        w.u8(0);
        w.var_i32(1);
        w.bool(true);
        w.var_u32(1);
        w.u8(28);
        w.bool(false);
        w.var_u32(1);
        w.bytes(&[0, 0, 1, 0, 0, 0]);
        w.var_i32(40_000);
        assert_eq!(
            decode_body::<ItemStackResponse>(w.as_slice()),
            Err(DecodeError::InvalidValue("durability correction"))
        );
    }
}
