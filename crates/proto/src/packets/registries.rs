use super::common::{
    read_list, read_optional, read_rest, read_string, wire_enum, write_list, write_optional,
};
use super::item::ItemStack;
use super::limits::{
    MAX_BIOME_STRINGS, MAX_BIOME_TAGS, MAX_BIOMES, MAX_CREATIVE_GROUPS, MAX_CREATIVE_ITEMS,
    MAX_ITEM_ENTRIES, MAX_LARGE_NBT_LEN, MAX_NBT_LEN, MAX_SHORT_STRING_LEN, MAX_VOXEL_COORDINATES,
    MAX_VOXEL_NAMES, MAX_VOXEL_SHAPES, MAX_VOXEL_STORAGE,
};
use super::nbt::read_network_nbt;
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

wire_enum!(ItemVersion: i32 {
    Legacy = 0,
    DataDriven = 1,
    None = 2,
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemEntry {
    pub name: String,
    pub runtime_id: i16,
    pub component_based: bool,
    pub version: ItemVersion,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemRegistry {
    pub items: Vec<ItemEntry>,
}

impl Packet for ItemRegistry {
    const ID: u32 = 162;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            items: read_list(r, MAX_ITEM_ENTRIES, 6, |r| {
                Ok(ItemEntry {
                    name: read_string(r, MAX_SHORT_STRING_LEN)?,
                    runtime_id: r.i16_le()?,
                    component_based: r.bool()?,
                    version: ItemVersion::from_raw(r.var_i32()?)?,
                    data: read_network_nbt(r, MAX_NBT_LEN)?,
                })
            })?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        write_list(w, &self.items, |w, i| {
            w.string(&i.name)?;
            w.i16_le(i.runtime_id);
            w.bool(i.component_based);
            w.var_i32(i.version.to_raw());
            w.bytes(&i.data);
            Ok(())
        })
    }
}

wire_enum!(CreativeCategory: u8 {
    All = 0,
    Construction = 1,
    Nature = 2,
    Equipment = 3,
    Items = 4,
    ItemCommandOnly = 5,
    Undefined = 6,
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreativeGroup {
    pub category: CreativeCategory,
    pub name: String,
    pub icon: ItemStack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreativeItem {
    pub creative_network_id: u32,
    pub item: ItemStack,
    pub group_index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreativeContent {
    pub groups: Vec<CreativeGroup>,
    pub items: Vec<CreativeItem>,
}

impl Packet for CreativeContent {
    const ID: u32 = 145;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            groups: read_list(r, MAX_CREATIVE_GROUPS, 8, |r| {
                Ok(CreativeGroup {
                    category: CreativeCategory::from_raw(r.u8()?)?,
                    name: read_string(r, MAX_SHORT_STRING_LEN)?,
                    icon: ItemStack::decode(r)?,
                })
            })?,
            items: read_list(r, MAX_CREATIVE_ITEMS, 8, |r| {
                Ok(CreativeItem {
                    creative_network_id: r.var_u32()?,
                    item: ItemStack::decode(r)?,
                    group_index: r.var_u32()?,
                })
            })?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        write_list(w, &self.groups, |w, g| {
            w.u8(g.category.to_raw());
            w.string(&g.name)?;
            g.icon.encode(w)
        })?;
        write_list(w, &self.items, |w, i| {
            w.var_u32(i.creative_network_id);
            i.item.encode(w)?;
            w.var_u32(i.group_index);
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BiomeDefinition {
    pub name_index: i16,
    pub biome_id: i16,
    pub temperature: f32,
    pub downfall: f32,
    pub foliage_snow: f32,
    pub depth: f32,
    pub scale: f32,
    pub map_water_colour: i32,
    pub rain: bool,
    pub tags: Option<Vec<u16>>,
}

impl BiomeDefinition {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let def = Self {
            name_index: r.i16_le()?,
            biome_id: r.i16_le()?,
            temperature: r.f32_le()?,
            downfall: r.f32_le()?,
            foliage_snow: r.f32_le()?,
            depth: r.f32_le()?,
            scale: r.f32_le()?,
            map_water_colour: r.i32_le()?,
            rain: r.bool()?,
            tags: read_optional(r, |r| read_list(r, MAX_BIOME_TAGS, 2, |r| r.u16_le()))?,
        };
        if r.bool()? {
            return Err(DecodeError::InvalidValue(
                "biome chunk generation unsupported",
            ));
        }
        Ok(def)
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.i16_le(self.name_index);
        w.i16_le(self.biome_id);
        for v in [
            self.temperature,
            self.downfall,
            self.foliage_snow,
            self.depth,
            self.scale,
        ] {
            w.f32_le(v);
        }
        w.i32_le(self.map_water_colour);
        w.bool(self.rain);
        write_optional(w, self.tags.as_ref(), |w, tags| {
            write_list(w, tags, |w, t| {
                w.u16_le(*t);
                Ok(())
            })
        })?;
        w.bool(false);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BiomeDefinitionList {
    pub definitions: Vec<BiomeDefinition>,
    pub strings: Vec<String>,
}

impl Packet for BiomeDefinitionList {
    const ID: u32 = 122;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            definitions: read_list(r, MAX_BIOMES, 31, BiomeDefinition::decode)?,
            strings: read_list(r, MAX_BIOME_STRINGS, 1, |r| {
                read_string(r, MAX_SHORT_STRING_LEN)
            })?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        write_list(w, &self.definitions, |w, d| d.encode(w))?;
        write_list(w, &self.strings, |w, s| w.string(s))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableActorIdentifiers {
    pub serialised_identifiers: Vec<u8>,
}

impl Packet for AvailableActorIdentifiers {
    const ID: u32 = 119;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            serialised_identifiers: read_rest(r, MAX_LARGE_NBT_LEN)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.bytes(&self.serialised_identifiers);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JigsawStructureData {
    pub structure_data: Vec<u8>,
}

impl Packet for JigsawStructureData {
    const ID: u32 = 313;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            structure_data: read_network_nbt(r, MAX_LARGE_NBT_LEN)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.bytes(&self.structure_data);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VoxelShape {
    pub x_size: u8,
    pub y_size: u8,
    pub z_size: u8,
    pub storage: Vec<u8>,
    pub x_coordinates: Vec<f32>,
    pub y_coordinates: Vec<f32>,
    pub z_coordinates: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoxelShapeName {
    pub name: String,
    pub id: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VoxelShapes {
    pub shapes: Vec<VoxelShape>,
    pub names: Vec<VoxelShapeName>,
    pub custom_shape_count: u16,
}

fn read_coordinates(r: &mut Reader<'_>) -> Result<Vec<f32>, DecodeError> {
    read_list(r, MAX_VOXEL_COORDINATES, 4, |r| r.f32_le())
}

fn write_floats(w: &mut Writer, values: &[f32]) -> Result<(), EncodeError> {
    write_list(w, values, |w, v| {
        w.f32_le(*v);
        Ok(())
    })
}

impl Packet for VoxelShapes {
    const ID: u32 = 337;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            shapes: read_list(r, MAX_VOXEL_SHAPES, 7, |r| {
                Ok(VoxelShape {
                    x_size: r.u8()?,
                    y_size: r.u8()?,
                    z_size: r.u8()?,
                    storage: r.byte_array(MAX_VOXEL_STORAGE)?.to_vec(),
                    x_coordinates: read_coordinates(r)?,
                    y_coordinates: read_coordinates(r)?,
                    z_coordinates: read_coordinates(r)?,
                })
            })?,
            names: read_list(r, MAX_VOXEL_NAMES, 3, |r| {
                Ok(VoxelShapeName {
                    name: read_string(r, MAX_SHORT_STRING_LEN)?,
                    id: r.u16_le()?,
                })
            })?,
            custom_shape_count: r.u16_le()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        write_list(w, &self.shapes, |w, s| {
            w.u8(s.x_size);
            w.u8(s.y_size);
            w.u8(s.z_size);
            w.byte_array(&s.storage)?;
            write_floats(w, &s.x_coordinates)?;
            write_floats(w, &s.y_coordinates)?;
            write_floats(w, &s.z_coordinates)
        })?;
        write_list(w, &self.names, |w, n| {
            w.string(&n.name)?;
            w.u16_le(n.id);
            Ok(())
        })?;
        w.u16_le(self.custom_shape_count);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::{encode, round_trip, round_trip_open};
    use crate::packets::nbt::EMPTY_COMPOUND;

    #[test]
    fn item_registry_round_trip_and_bounds() {
        let entry = ItemEntry {
            name: "minecraft:dirt".into(),
            runtime_id: 3,
            component_based: false,
            version: ItemVersion::Legacy,
            data: EMPTY_COMPOUND.to_vec(),
        };
        round_trip(&ItemRegistry {
            items: vec![entry.clone()],
        });
        let bad = encode(&ItemRegistry {
            items: vec![ItemEntry {
                version: ItemVersion::None,
                ..entry.clone()
            }],
        });
        let mut bad = bad;
        if let Some(v) = bad.get_mut(1 + 15 + 2 + 1) {
            *v = 6;
        }
        assert_eq!(
            decode_body::<ItemRegistry>(&bad),
            Err(DecodeError::InvalidValue("ItemVersion"))
        );
        let mut w = Writer::new();
        w.var_u32(MAX_ITEM_ENTRIES as u32 + 1);
        assert!(matches!(
            decode_body::<ItemRegistry>(w.as_slice()),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }

    #[test]
    fn creative_content_round_trip() {
        let stack = ItemStack {
            network_id: 3,
            count: 1,
            metadata: 0,
            block_runtime_id: 0,
            user_data: vec![],
        };
        round_trip(&CreativeContent {
            groups: vec![CreativeGroup {
                category: CreativeCategory::Nature,
                name: "itemGroup.name.dirt".into(),
                icon: stack.clone(),
            }],
            items: vec![CreativeItem {
                creative_network_id: 1,
                item: stack,
                group_index: 0,
            }],
        });
        round_trip(&CreativeContent {
            groups: vec![],
            items: vec![],
        });
        assert_eq!(
            decode_body::<CreativeContent>(&[1, 7, 0, 0, 0, 0, 0, 0, 0]),
            Err(DecodeError::InvalidValue("CreativeCategory"))
        );
    }

    fn plains() -> BiomeDefinition {
        BiomeDefinition {
            name_index: 0,
            biome_id: -1,
            temperature: 0.8,
            downfall: 0.4,
            foliage_snow: 0.0,
            depth: 0.1,
            scale: 0.2,
            map_water_colour: 0x0044_AFF5,
            rain: true,
            tags: Some(vec![1, 2]),
        }
    }

    #[test]
    fn biome_definitions_round_trip() {
        round_trip(&BiomeDefinitionList {
            definitions: vec![
                plains(),
                BiomeDefinition {
                    tags: None,
                    ..plains()
                },
            ],
            strings: vec!["plains".into(), "animal".into(), "overworld".into()],
        });
        let mut bytes = encode(&BiomeDefinitionList {
            definitions: vec![BiomeDefinition {
                tags: None,
                ..plains()
            }],
            strings: vec![],
        });
        if let Some(b) = bytes.get_mut(1 + 30) {
            *b = 1;
        }
        assert_eq!(
            decode_body::<BiomeDefinitionList>(&bytes),
            Err(DecodeError::InvalidValue(
                "biome chunk generation unsupported"
            ))
        );
    }

    #[test]
    fn nbt_carrying_packets_round_trip() {
        round_trip_open(&AvailableActorIdentifiers {
            serialised_identifiers: EMPTY_COMPOUND.to_vec(),
        });
        round_trip(&JigsawStructureData {
            structure_data: EMPTY_COMPOUND.to_vec(),
        });
        assert!(matches!(
            decode_body::<AvailableActorIdentifiers>(&vec![0; MAX_LARGE_NBT_LEN + 1]),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }

    #[test]
    fn voxel_shapes_round_trip_and_bounds() {
        let cube = VoxelShape {
            x_size: 1,
            y_size: 1,
            z_size: 1,
            storage: vec![1],
            x_coordinates: vec![0.0, 1.0],
            y_coordinates: vec![0.0, 1.0],
            z_coordinates: vec![0.0, 1.0],
        };
        round_trip(&VoxelShapes {
            shapes: vec![cube.clone()],
            names: vec![VoxelShapeName {
                name: "minecraft:unit_cube".into(),
                id: 0,
            }],
            custom_shape_count: 0,
        });
        let over = encode(&VoxelShapes {
            shapes: vec![VoxelShape {
                x_coordinates: vec![0.0; MAX_VOXEL_COORDINATES + 1],
                ..cube
            }],
            names: vec![],
            custom_shape_count: 0,
        });
        assert!(matches!(
            decode_body::<VoxelShapes>(&over),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }
}
