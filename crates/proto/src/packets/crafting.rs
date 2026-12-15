use super::common::{Uuid, read_list, read_optional, read_string, write_list, write_optional};
use super::item::ItemStack;
use super::limits::MAX_SHORT_STRING_LEN;
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

pub const MAX_RECIPES: usize = 16_384;
pub const MAX_RECIPE_INPUTS: usize = 64;
pub const MAX_RECIPE_OUTPUTS: usize = 16;
pub const MAX_RECIPE_ID_LEN: usize = 1024;
pub const MAX_SHAPE_SIDE: i32 = 3;
pub const ANY_METADATA: i32 = 32_767;

const DESCRIPTOR_INVALID: u32 = 0;
const DESCRIPTOR_PRESENT: u32 = 1;
const KIND_NAME: &str = "name";
const KIND_MOLANG: &str = "tags";
const KIND_ITEM_TAG: &str = "item_tag";
const MIN_INPUT_SIZE: usize = 3;
const MIN_ITEM_SIZE: usize = 5;
const MIN_SHAPED_SIZE: usize = 24;
const MIN_SHAPELESS_SIZE: usize = 22;
const MIN_MULTI_SIZE: usize = 17;

pub mod furnace_data {
    pub const COOK_TIME: i32 = 0;
    pub const LIT_TIME: i32 = 1;
    pub const LIT_DURATION: i32 = 2;
}

pub mod container_type {
    pub const CONTAINER: u8 = 0;
    pub const WORKBENCH: u8 = 1;
    pub const FURNACE: u8 = 2;
    pub const BLAST_FURNACE: u8 = 27;
    pub const SMOKER: u8 = 28;
}

pub mod furnace_container {
    pub const FUEL: u8 = 24;
    pub const INGREDIENT: u8 = 25;
    pub const RESULT: u8 = 26;
    pub const BLAST_FURNACE_INGREDIENT: u8 = 45;
    pub const SMOKER_INGREDIENT: u8 = 46;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeDescriptor {
    Invalid,
    Default { name: String, metadata: i32 },
    MoLang { expression: String },
    ItemTag { tag: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeInput {
    pub descriptor: RecipeDescriptor,
    pub count: i32,
}

impl RecipeInput {
    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let descriptor = match r.var_u32()? {
            DESCRIPTOR_INVALID => {
                r.var_i32()?;
                RecipeDescriptor::Invalid
            }
            DESCRIPTOR_PRESENT => match r.string(MAX_SHORT_STRING_LEN)? {
                KIND_NAME => RecipeDescriptor::Default {
                    name: read_string(r, MAX_SHORT_STRING_LEN)?,
                    metadata: r.var_i32()?,
                },
                KIND_MOLANG => {
                    let expression = read_string(r, MAX_RECIPE_ID_LEN)?;
                    r.var_i32()?;
                    RecipeDescriptor::MoLang { expression }
                }
                KIND_ITEM_TAG => {
                    let tag = read_string(r, MAX_SHORT_STRING_LEN)?;
                    r.var_i32()?;
                    RecipeDescriptor::ItemTag { tag }
                }
                _ => return Err(DecodeError::InvalidValue("recipe descriptor kind")),
            },
            _ => return Err(DecodeError::InvalidValue("recipe descriptor variant")),
        };
        Ok(Self {
            descriptor,
            count: r.var_i32()?,
        })
    }

    pub fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        match &self.descriptor {
            RecipeDescriptor::Invalid => {
                w.var_u32(DESCRIPTOR_INVALID);
                w.var_i32(ANY_METADATA);
            }
            RecipeDescriptor::Default { name, metadata } => {
                w.var_u32(DESCRIPTOR_PRESENT);
                w.string(KIND_NAME)?;
                w.string(name)?;
                w.var_i32(*metadata);
            }
            RecipeDescriptor::MoLang { expression } => {
                w.var_u32(DESCRIPTOR_PRESENT);
                w.string(KIND_MOLANG)?;
                w.string(expression)?;
                w.var_i32(ANY_METADATA);
            }
            RecipeDescriptor::ItemTag { tag } => {
                w.var_u32(DESCRIPTOR_PRESENT);
                w.string(KIND_ITEM_TAG)?;
                w.string(tag)?;
                w.var_i32(ANY_METADATA);
            }
        }
        w.var_i32(self.count);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockRequirement {
    pub context: i32,
    pub ingredients: Vec<RecipeInput>,
}

impl UnlockRequirement {
    const CONTEXT_NONE: i32 = 0;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let context = r.var_i32()?;
        let present = r.bool()?;
        if present != (context == Self::CONTEXT_NONE) {
            return Err(DecodeError::InvalidValue("unlock requirement"));
        }
        let ingredients = if present {
            read_list(r, MAX_RECIPE_INPUTS, MIN_INPUT_SIZE, RecipeInput::decode)?
        } else {
            Vec::new()
        };
        Ok(Self {
            context,
            ingredients,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.context);
        let present = self.context == Self::CONTEXT_NONE;
        w.bool(present);
        if present {
            write_list(w, &self.ingredients, |w, i| i.encode(w))?;
        }
        Ok(())
    }
}

fn read_inputs(r: &mut Reader<'_>) -> Result<Vec<RecipeInput>, DecodeError> {
    read_list(r, MAX_RECIPE_INPUTS, MIN_INPUT_SIZE, RecipeInput::decode)
}

fn read_outputs(r: &mut Reader<'_>) -> Result<Vec<ItemStack>, DecodeError> {
    read_list(r, MAX_RECIPE_OUTPUTS, MIN_ITEM_SIZE, ItemStack::decode)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapedRecipe {
    pub recipe_id: String,
    pub width: i32,
    pub height: i32,
    pub input: Vec<RecipeInput>,
    pub output: Vec<ItemStack>,
    pub uuid: Uuid,
    pub block: String,
    pub priority: i32,
    pub assume_symmetry: bool,
    pub unlock: Option<UnlockRequirement>,
    pub network_id: u32,
}

impl ShapedRecipe {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let recipe_id = read_string(r, MAX_RECIPE_ID_LEN)?;
        let width = r.var_i32()?;
        let height = r.var_i32()?;
        if !(1..=MAX_SHAPE_SIDE).contains(&width) || !(1..=MAX_SHAPE_SIDE).contains(&height) {
            return Err(DecodeError::InvalidValue("recipe shape"));
        }
        let input = read_inputs(r)?;
        if usize::try_from(width * height).ok() != Some(input.len()) {
            return Err(DecodeError::InvalidValue("recipe shape"));
        }
        Ok(Self {
            recipe_id,
            width,
            height,
            input,
            output: read_outputs(r)?,
            uuid: Uuid::decode(r)?,
            block: read_string(r, MAX_SHORT_STRING_LEN)?,
            priority: r.var_i32()?,
            assume_symmetry: r.bool()?,
            unlock: read_optional(r, UnlockRequirement::decode)?,
            network_id: r.var_u32()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.string(&self.recipe_id)?;
        w.var_i32(self.width);
        w.var_i32(self.height);
        write_list(w, &self.input, |w, i| i.encode(w))?;
        write_list(w, &self.output, |w, i| i.encode(w))?;
        self.uuid.encode(w);
        w.string(&self.block)?;
        w.var_i32(self.priority);
        w.bool(self.assume_symmetry);
        write_optional(w, self.unlock.as_ref(), |w, u| u.encode(w))?;
        w.var_u32(self.network_id);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapelessRecipe {
    pub recipe_id: String,
    pub input: Vec<RecipeInput>,
    pub output: Vec<ItemStack>,
    pub uuid: Uuid,
    pub block: String,
    pub priority: i32,
    pub unlock: Option<UnlockRequirement>,
    pub network_id: u32,
}

impl ShapelessRecipe {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            recipe_id: read_string(r, MAX_RECIPE_ID_LEN)?,
            input: read_inputs(r)?,
            output: read_outputs(r)?,
            uuid: Uuid::decode(r)?,
            block: read_string(r, MAX_SHORT_STRING_LEN)?,
            priority: r.var_i32()?,
            unlock: read_optional(r, UnlockRequirement::decode)?,
            network_id: r.var_u32()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.string(&self.recipe_id)?;
        write_list(w, &self.input, |w, i| i.encode(w))?;
        write_list(w, &self.output, |w, i| i.encode(w))?;
        self.uuid.encode(w);
        w.string(&self.block)?;
        w.var_i32(self.priority);
        write_optional(w, self.unlock.as_ref(), |w, u| u.encode(w))?;
        w.var_u32(self.network_id);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MultiRecipe {
    pub uuid: Uuid,
    pub network_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CraftingData {
    pub shaped: Vec<ShapedRecipe>,
    pub shapeless: Vec<ShapelessRecipe>,
    pub multi: Vec<MultiRecipe>,
    pub user_data_shapeless: Vec<ShapelessRecipe>,
    pub clear_recipes: bool,
}

fn empty_section(r: &mut Reader<'_>) -> Result<(), DecodeError> {
    if r.var_u32()? == 0 {
        Ok(())
    } else {
        Err(DecodeError::InvalidValue("unsupported recipe section"))
    }
}

const UNSUPPORTED_SECTIONS: usize = 7;

impl Packet for CraftingData {
    const ID: u32 = 52;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let shaped = read_list(r, MAX_RECIPES, MIN_SHAPED_SIZE, ShapedRecipe::decode)?;
        let shapeless = read_list(r, MAX_RECIPES, MIN_SHAPELESS_SIZE, ShapelessRecipe::decode)?;
        let multi = read_list(r, MAX_RECIPES, MIN_MULTI_SIZE, |r| {
            Ok(MultiRecipe {
                uuid: Uuid::decode(r)?,
                network_id: r.var_u32()?,
            })
        })?;
        let user_data_shapeless =
            read_list(r, MAX_RECIPES, MIN_SHAPELESS_SIZE, ShapelessRecipe::decode)?;
        for _ in 0..UNSUPPORTED_SECTIONS {
            empty_section(r)?;
        }
        Ok(Self {
            shaped,
            shapeless,
            multi,
            user_data_shapeless,
            clear_recipes: r.bool()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        write_list(w, &self.shaped, |w, r| r.encode(w))?;
        write_list(w, &self.shapeless, |w, r| r.encode(w))?;
        write_list(w, &self.multi, |w, r| {
            r.uuid.encode(w);
            w.var_u32(r.network_id);
            Ok(())
        })?;
        write_list(w, &self.user_data_shapeless, |w, r| r.encode(w))?;
        for _ in 0..UNSUPPORTED_SECTIONS {
            w.var_u32(0);
        }
        w.bool(self.clear_recipes);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerSetData {
    pub window_id: u8,
    pub key: i32,
    pub value: i32,
}

impl Packet for ContainerSetData {
    const ID: u32 = 51;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            window_id: r.u8()?,
            key: r.var_i32()?,
            value: r.var_i32()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.u8(self.window_id);
        w.var_i32(self.key);
        w.var_i32(self.value);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::{encode, round_trip};

    fn sample() -> CraftingData {
        let planks = ItemStack {
            network_id: 5,
            count: 4,
            metadata: 0,
            block_runtime_id: 77,
            user_data: vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        };
        CraftingData {
            shaped: vec![ShapedRecipe {
                recipe_id: "lesslands:1".into(),
                width: 1,
                height: 2,
                input: vec![
                    RecipeInput {
                        descriptor: RecipeDescriptor::ItemTag {
                            tag: "minecraft:planks".into(),
                        },
                        count: 1,
                    },
                    RecipeInput {
                        descriptor: RecipeDescriptor::Invalid,
                        count: 0,
                    },
                ],
                output: vec![planks.clone()],
                uuid: Uuid(3),
                block: "crafting_table".into(),
                priority: -1,
                assume_symmetry: true,
                unlock: Some(UnlockRequirement {
                    context: 0,
                    ingredients: vec![RecipeInput {
                        descriptor: RecipeDescriptor::Default {
                            name: "minecraft:oak_log".into(),
                            metadata: ANY_METADATA,
                        },
                        count: 1,
                    }],
                }),
                network_id: 1,
            }],
            shapeless: vec![ShapelessRecipe {
                recipe_id: "lesslands:2".into(),
                input: vec![RecipeInput {
                    descriptor: RecipeDescriptor::MoLang {
                        expression: "q.any_tag('x')".into(),
                    },
                    count: 1,
                }],
                output: vec![planks],
                uuid: Uuid(u128::MAX - 9),
                block: "crafting_table".into(),
                priority: 0,
                unlock: Some(UnlockRequirement {
                    context: 1,
                    ingredients: Vec::new(),
                }),
                network_id: 2,
            }],
            multi: vec![MultiRecipe {
                uuid: Uuid(1 << 100),
                network_id: 3,
            }],
            user_data_shapeless: Vec::new(),
            clear_recipes: true,
        }
    }

    #[test]
    fn crafting_data_round_trips() {
        round_trip(&sample());
        round_trip(&CraftingData::default());
        round_trip(&ContainerSetData {
            window_id: 3,
            key: furnace_data::LIT_DURATION,
            value: -5,
        });
    }

    #[test]
    fn shapes_and_unknown_sections_are_refused() {
        let mut bad = sample();
        if let Some(r) = bad.shaped.first_mut() {
            r.width = 3;
        }
        assert!(decode_body::<CraftingData>(&encode(&bad)).is_err());
        let mut bytes = encode(&CraftingData::default());
        if let Some(b) = bytes.get_mut(4) {
            *b = 1;
        }
        assert!(decode_body::<CraftingData>(&bytes).is_err());
        assert!(UnlockRequirement::decode(&mut Reader::new(&[0, 0])).is_err());
        assert!(UnlockRequirement::decode(&mut Reader::new(&[2, 1, 0])).is_err());
        assert!(UnlockRequirement::decode(&mut Reader::new(&[2, 0])).is_ok());
    }

    #[test]
    fn truncations_never_decode() {
        let bytes = encode(&sample());
        for n in 0..bytes.len() {
            assert!(decode_body::<CraftingData>(bytes.get(..n).unwrap_or_default()).is_err());
        }
    }
}
