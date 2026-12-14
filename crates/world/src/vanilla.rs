use std::collections::HashSet;
use std::fmt;

use crate::chunk::BiomeId;
use crate::nbt::{self, Encoding, NbtError, TAG_COMPOUND, TAG_STRING, Tag};

pub const VANILLA_ITEMS: &[u8] = include_bytes!("../../../data/vanilla_items.nbt");
pub const VOXEL_SHAPES: &[u8] = include_bytes!("../../../data/voxel_shapes.nbt");
pub const DATA_DRIVEN_BLOCKS: &[u8] = include_bytes!("../../../data/data_driven_blocks.nbt");
pub const ENTITY_IDENTIFIERS: &[u8] = include_bytes!("../../../data/entity_identifiers.nbt");
pub const BIOME_DEFINITIONS: &[u8] = include_bytes!("../../../data/biome_definitions.nbt");

pub const MAX_ITEMS: usize = 8192;
pub const MAX_VOXEL_SHAPES: usize = 4096;
pub const MAX_VOXEL_NAMES: usize = 8192;
pub const MAX_VOXEL_STORAGE: usize = 256_048;
pub const MAX_VOXEL_COORDINATES: usize = 128;
pub const MAX_BLOCKS: usize = 4096;
pub const MAX_BLOCK_PROPERTIES_LEN: usize = 64 * 1024;
pub const MAX_ITEM_DATA_LEN: usize = 64 * 1024;
pub const MAX_ACTOR_IDENTIFIERS_LEN: usize = 1024 * 1024;
pub const MAX_BIOMES: usize = 1024;
pub const MAX_BIOME_TAGS: usize = 64;
pub const MAX_NAME_LEN: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VanillaError {
    Nbt(&'static str, NbtError),
    Field(&'static str, &'static str),
    OutOfRange(&'static str, &'static str),
    TooMany(&'static str),
    Duplicate(&'static str),
    TooLarge(&'static str),
}

impl fmt::Display for VanillaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nbt(file, e) => write!(f, "{file}: {e}"),
            Self::Field(file, field) => write!(f, "{file}: missing or mistyped field {field}"),
            Self::OutOfRange(file, field) => write!(f, "{file}: field {field} out of range"),
            Self::TooMany(file) => write!(f, "{file}: too many entries"),
            Self::Duplicate(file) => write!(f, "{file}: duplicate entry"),
            Self::TooLarge(file) => write!(f, "{file}: entry too large"),
        }
    }
}

impl std::error::Error for VanillaError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemEntry {
    pub name: Box<str>,
    pub runtime_id: i16,
    pub component_based: bool,
    pub version: i32,
    pub data: Vec<u8>,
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

#[derive(Debug, Clone, PartialEq)]
pub struct VoxelShapes {
    pub shapes: Vec<VoxelShape>,
    pub names: Vec<(Box<str>, u16)>,
    pub custom_shape_count: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockDefinition {
    pub name: Box<str>,
    pub properties: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Biome {
    pub name: Box<str>,
    pub id: BiomeId,
    pub temperature: f32,
    pub downfall: f32,
    pub depth: f32,
    pub scale: f32,
    pub map_water_colour: i32,
    pub rain: bool,
    pub tags: Vec<Box<str>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vanilla {
    pub items: Vec<ItemEntry>,
    pub voxel_shapes: VoxelShapes,
    pub blocks: Vec<BlockDefinition>,
    pub actor_identifiers: Vec<u8>,
    pub biomes: Vec<Biome>,
}

impl Vanilla {
    pub fn load() -> Result<Self, VanillaError> {
        Ok(Self {
            items: items(VANILLA_ITEMS)?,
            voxel_shapes: voxel_shapes(VOXEL_SHAPES)?,
            blocks: data_driven_blocks(DATA_DRIVEN_BLOCKS)?,
            actor_identifiers: actor_identifiers(ENTITY_IDENTIFIERS)?,
            biomes: biomes(BIOME_DEFINITIONS)?,
        })
    }

    pub fn biome(&self, id: BiomeId) -> Option<&Biome> {
        self.biomes.iter().find(|b| b.id == id)
    }
}

const ITEMS: &str = "vanilla_items.nbt";
const VOXELS: &str = "voxel_shapes.nbt";
const BLOCKS: &str = "data_driven_blocks.nbt";
const ACTORS: &str = "entity_identifiers.nbt";
const BIOMES: &str = "biome_definitions.nbt";

fn root(file: &'static str, data: &[u8], encoding: Encoding) -> Result<Tag, VanillaError> {
    nbt::read(data, encoding)
        .map(|(_, tag)| tag)
        .map_err(|e| VanillaError::Nbt(file, e))
}

fn network(file: &'static str, tag: &Tag, max: usize) -> Result<Vec<u8>, VanillaError> {
    let bytes = nbt::write("", tag, Encoding::NetworkLittleEndian)
        .map_err(|e| VanillaError::Nbt(file, e))?;
    if bytes.len() > max {
        return Err(VanillaError::TooLarge(file));
    }
    Ok(bytes)
}

fn field<'a>(
    file: &'static str,
    tag: &'a Tag,
    name: &'static str,
) -> Result<&'a Tag, VanillaError> {
    tag.get(name).ok_or(VanillaError::Field(file, name))
}

fn int(file: &'static str, tag: &Tag, name: &'static str) -> Result<i32, VanillaError> {
    match field(file, tag, name)? {
        Tag::Int(v) => Ok(*v),
        _ => Err(VanillaError::Field(file, name)),
    }
}

fn short(file: &'static str, tag: &Tag, name: &'static str) -> Result<i16, VanillaError> {
    match field(file, tag, name)? {
        Tag::Short(v) => Ok(*v),
        _ => Err(VanillaError::Field(file, name)),
    }
}

fn byte(file: &'static str, tag: &Tag, name: &'static str) -> Result<u8, VanillaError> {
    match field(file, tag, name)? {
        Tag::Byte(v) => Ok(*v),
        _ => Err(VanillaError::Field(file, name)),
    }
}

fn float(file: &'static str, tag: &Tag, name: &'static str) -> Result<f32, VanillaError> {
    match field(file, tag, name)? {
        Tag::Float(v) => Ok(*v),
        _ => Err(VanillaError::Field(file, name)),
    }
}

fn name(file: &'static str, tag: &Tag, key: &'static str) -> Result<Box<str>, VanillaError> {
    match field(file, tag, key)? {
        Tag::String(v) if !v.is_empty() && v.len() <= MAX_NAME_LEN => Ok(v.clone()),
        Tag::String(_) => Err(VanillaError::OutOfRange(file, key)),
        _ => Err(VanillaError::Field(file, key)),
    }
}

fn list<'a>(
    file: &'static str,
    tag: &'a Tag,
    key: &'static str,
    element: u8,
    max: usize,
) -> Result<&'a [Tag], VanillaError> {
    match field(file, tag, key)? {
        Tag::List(t, items) if items.is_empty() || *t == element => {
            if items.len() > max {
                return Err(VanillaError::TooMany(file));
            }
            Ok(items)
        }
        _ => Err(VanillaError::Field(file, key)),
    }
}

pub fn items(data: &[u8]) -> Result<Vec<ItemEntry>, VanillaError> {
    let root = root(ITEMS, data, Encoding::NetworkLittleEndian)?;
    let entries = root.entries().ok_or(VanillaError::Field(ITEMS, "root"))?;
    if entries.len() > MAX_ITEMS {
        return Err(VanillaError::TooMany(ITEMS));
    }
    let mut ids = HashSet::new();
    let mut out = Vec::with_capacity(entries.len());
    for (item, entry) in entries {
        if item.is_empty() || item.len() > MAX_NAME_LEN {
            return Err(VanillaError::OutOfRange(ITEMS, "name"));
        }
        let runtime_id = i16::try_from(int(ITEMS, entry, "runtime_id")?)
            .map_err(|_| VanillaError::OutOfRange(ITEMS, "runtime_id"))?;
        let component_based = match byte(ITEMS, entry, "component_based")? {
            0 => false,
            1 => true,
            _ => return Err(VanillaError::OutOfRange(ITEMS, "component_based")),
        };
        let version = int(ITEMS, entry, "version")?;
        if !(0..=2).contains(&version) {
            return Err(VanillaError::OutOfRange(ITEMS, "version"));
        }
        let data = match entry.get("data") {
            None => Tag::Compound(Vec::new()),
            Some(tag @ Tag::Compound(_)) => tag.clone(),
            Some(_) => return Err(VanillaError::Field(ITEMS, "data")),
        };
        if !ids.insert(runtime_id) {
            return Err(VanillaError::Duplicate(ITEMS));
        }
        out.push(ItemEntry {
            name: item.clone(),
            runtime_id,
            component_based,
            version,
            data: network(ITEMS, &data, MAX_ITEM_DATA_LEN)?,
        });
    }
    out.sort_by_key(|i| i.runtime_id);
    Ok(out)
}

fn coordinates(tag: &Tag, key: &'static str) -> Result<Vec<f32>, VanillaError> {
    list(VOXELS, tag, key, nbt::TAG_FLOAT, MAX_VOXEL_COORDINATES)?
        .iter()
        .map(|t| match t {
            Tag::Float(v) => Ok(*v),
            _ => Err(VanillaError::Field(VOXELS, key)),
        })
        .collect()
}

fn size(cells: &Tag, key: &'static str) -> Result<u8, VanillaError> {
    byte(VOXELS, cells, key)
}

pub fn voxel_shapes(data: &[u8]) -> Result<VoxelShapes, VanillaError> {
    let root = root(VOXELS, data, Encoding::NetworkLittleEndian)?;
    let mut shapes = Vec::new();
    for shape in list(VOXELS, &root, "shapes", TAG_COMPOUND, MAX_VOXEL_SHAPES)? {
        let cells = field(VOXELS, shape, "cells")?;
        let storage = list(VOXELS, cells, "storage", nbt::TAG_BYTE, MAX_VOXEL_STORAGE)?
            .iter()
            .map(|t| match t {
                Tag::Byte(v) => Ok(*v),
                _ => Err(VanillaError::Field(VOXELS, "storage")),
            })
            .collect::<Result<Vec<u8>, _>>()?;
        shapes.push(VoxelShape {
            x_size: size(cells, "x_size")?,
            y_size: size(cells, "y_size")?,
            z_size: size(cells, "z_size")?,
            storage,
            x_coordinates: coordinates(shape, "x_coordinates")?,
            y_coordinates: coordinates(shape, "y_coordinates")?,
            z_coordinates: coordinates(shape, "z_coordinates")?,
        });
    }
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    for entry in list(VOXELS, &root, "name_map", TAG_COMPOUND, MAX_VOXEL_NAMES)? {
        let shape = name(VOXELS, entry, "name")?;
        let id = u16::try_from(short(VOXELS, entry, "id")?)
            .ok()
            .filter(|&id| usize::from(id) < shapes.len())
            .ok_or(VanillaError::OutOfRange(VOXELS, "id"))?;
        if !seen.insert(shape.clone()) {
            return Err(VanillaError::Duplicate(VOXELS));
        }
        names.push((shape, id));
    }
    let custom_shape_count = u16::try_from(short(VOXELS, &root, "custom_shape_count")?)
        .map_err(|_| VanillaError::OutOfRange(VOXELS, "custom_shape_count"))?;
    Ok(VoxelShapes {
        shapes,
        names,
        custom_shape_count,
    })
}

pub fn data_driven_blocks(data: &[u8]) -> Result<Vec<BlockDefinition>, VanillaError> {
    let root = root(BLOCKS, data, Encoding::LittleEndian)?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for block in list(BLOCKS, &root, "blocks", TAG_COMPOUND, MAX_BLOCKS)? {
        let block_name = name(BLOCKS, block, "name")?;
        let components = match field(BLOCKS, block, "components")? {
            tag @ Tag::Compound(_) => tag,
            _ => return Err(VanillaError::Field(BLOCKS, "components")),
        };
        if !seen.insert(block_name.clone()) {
            return Err(VanillaError::Duplicate(BLOCKS));
        }
        out.push(BlockDefinition {
            name: block_name,
            properties: network(BLOCKS, components, MAX_BLOCK_PROPERTIES_LEN)?,
        });
    }
    Ok(out)
}

pub fn actor_identifiers(data: &[u8]) -> Result<Vec<u8>, VanillaError> {
    let root = root(ACTORS, data, Encoding::BigEndian)?;
    let mut seen = HashSet::new();
    for entry in list(ACTORS, &root, "idlist", TAG_COMPOUND, MAX_ITEMS)? {
        if !seen.insert(name(ACTORS, entry, "id")?) {
            return Err(VanillaError::Duplicate(ACTORS));
        }
    }
    network(ACTORS, &root, MAX_ACTOR_IDENTIFIERS_LEN)
}

pub fn biomes(data: &[u8]) -> Result<Vec<Biome>, VanillaError> {
    let root = root(BIOMES, data, Encoding::NetworkLittleEndian)?;
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    let mut out = Vec::new();
    for biome in list(BIOMES, &root, "biomes", TAG_COMPOUND, MAX_BIOMES)? {
        let id = u16::try_from(int(BIOMES, biome, "id")?)
            .map_err(|_| VanillaError::OutOfRange(BIOMES, "id"))?;
        let tags = list(BIOMES, biome, "tags", TAG_STRING, MAX_BIOME_TAGS)?
            .iter()
            .map(|t| match t {
                Tag::String(s) if !s.is_empty() && s.len() <= MAX_NAME_LEN => Ok(s.clone()),
                _ => Err(VanillaError::OutOfRange(BIOMES, "tags")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let entry = Biome {
            name: name(BIOMES, biome, "name")?,
            id: BiomeId(id),
            temperature: float(BIOMES, biome, "temperature")?,
            downfall: float(BIOMES, biome, "downfall")?,
            depth: float(BIOMES, biome, "depth")?,
            scale: float(BIOMES, biome, "scale")?,
            map_water_colour: int(BIOMES, biome, "map_water_colour")?,
            rain: byte(BIOMES, biome, "rain")? != 0,
            tags,
        };
        if !names.insert(entry.name.clone()) || !ids.insert(id) {
            return Err(VanillaError::Duplicate(BIOMES));
        }
        out.push(entry);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )]

    use super::*;
    use crate::chunk::PLAINS;

    fn vanilla() -> Vanilla {
        Vanilla::load().expect("embedded vanilla data")
    }

    #[test]
    fn embedded_data_has_the_expected_sizes() {
        let v = vanilla();
        assert_eq!(v.items.len(), 2109);
        assert_eq!(v.items.iter().filter(|i| i.component_based).count(), 79);
        assert_eq!(v.voxel_shapes.shapes.len(), 287);
        assert_eq!(v.voxel_shapes.names.len(), 220);
        assert_eq!(v.voxel_shapes.custom_shape_count, 0);
        assert_eq!(v.blocks.len(), 125);
        assert_eq!(v.biomes.len(), 90);
        assert!(v.actor_identifiers.len() < 16 * 1024);
    }

    #[test]
    fn known_item_ids_match() {
        let v = vanilla();
        for (item, id) in [
            ("minecraft:grass_block", 2),
            ("minecraft:dirt", 3),
            ("minecraft:bedrock", 7),
        ] {
            let found = v.items.iter().find(|i| &*i.name == item).expect(item);
            assert_eq!(found.runtime_id, id, "{item}");
        }
        assert!(
            v.items
                .windows(2)
                .all(|w| w[0].runtime_id < w[1].runtime_id)
        );
    }

    #[test]
    fn data_driven_blocks_are_known_block_states() {
        let states = crate::BlockStates::vanilla().expect("block states");
        for block in &vanilla().blocks {
            assert!(
                states.default_state(&block.name).is_some(),
                "{}",
                block.name
            );
        }
    }

    #[test]
    fn flat_world_biome_is_defined() {
        let v = vanilla();
        let plains = v.biome(PLAINS).expect("plains");
        assert_eq!(&*plains.name, "plains");
        assert!(plains.rain);
    }

    #[test]
    fn actor_identifiers_are_network_nbt_with_vanilla_entities() {
        let v = vanilla();
        let (_, root) =
            nbt::read(&v.actor_identifiers, Encoding::NetworkLittleEndian).expect("network nbt");
        let ids = root.get("idlist").and_then(Tag::elements).expect("idlist");
        assert_eq!(ids.len(), 139);
        for wanted in ["minecraft:player", "minecraft:boat", "minecraft:item"] {
            assert!(
                ids.iter()
                    .any(|e| matches!(e.get("id"), Some(Tag::String(s)) if &**s == wanted)),
                "{wanted}"
            );
        }
    }

    #[test]
    fn item_data_is_unchanged_network_nbt() {
        let (_, root) = nbt::read(VANILLA_ITEMS, Encoding::NetworkLittleEndian).expect("items");
        let v = vanilla();
        for item in &v.items {
            let source = root
                .get(&item.name)
                .and_then(|e| e.get("data"))
                .expect("data");
            assert_eq!(
                nbt::read(&item.data, Encoding::NetworkLittleEndian),
                Ok(("".into(), source.clone()))
            );
        }
    }

    #[test]
    fn broken_files_are_rejected() {
        assert!(matches!(items(&[]), Err(VanillaError::Nbt(..))));
        let wrong = nbt::write(
            "",
            &Tag::Compound(vec![(
                "minecraft:x".into(),
                Tag::Compound(vec![
                    ("runtime_id".into(), Tag::Int(40_000)),
                    ("component_based".into(), Tag::Byte(0)),
                    ("version".into(), Tag::Int(0)),
                ]),
            )]),
            Encoding::NetworkLittleEndian,
        )
        .expect("write");
        assert_eq!(
            items(&wrong),
            Err(VanillaError::OutOfRange(ITEMS, "runtime_id"))
        );
        let no_shapes =
            nbt::write("", &Tag::Compound(vec![]), Encoding::NetworkLittleEndian).expect("write");
        assert_eq!(
            voxel_shapes(&no_shapes),
            Err(VanillaError::Field(VOXELS, "shapes"))
        );
        assert!(matches!(
            data_driven_blocks(VANILLA_ITEMS),
            Err(VanillaError::Nbt(..))
        ));
        assert_eq!(
            biomes(&no_shapes),
            Err(VanillaError::Field(BIOMES, "biomes"))
        );
    }
}
