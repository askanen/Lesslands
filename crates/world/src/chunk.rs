use std::fmt;

use lesslands_types::{BlockPos, ChunkPos};

use crate::block_entity::{BlockEntity, BlockEntityError, MAX_BLOCK_ENTITIES};
use crate::block_states::StateId;
use crate::storage::{LocalPos, PalettedStorage};

pub const MIN_Y: i32 = -64;
pub const MAX_Y: i32 = 319;
pub const SECTION_COUNT: usize = 24;
pub const MIN_SECTION: i8 = -4;
pub const MAX_SECTION: i8 = 19;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BiomeId(pub u16);

pub const PLAINS: BiomeId = BiomeId(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkError {
    OutOfRange(i32),
    ColumnOutOfRange { x: u8, z: u8 },
}

impl fmt::Display for ChunkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange(y) => write!(f, "y {y} outside {MIN_Y}..={MAX_Y}"),
            Self::ColumnOutOfRange { x, z } => write!(f, "column {x} {z} outside 0..=15"),
        }
    }
}

fn local(x: u8, y: i32, z: u8) -> Option<LocalPos> {
    (x < 16 && z < 16).then(|| LocalPos::new(x, (y & 15) as u8, z))
}

impl std::error::Error for ChunkError {}

pub fn section_of(y: i32) -> Option<usize> {
    if !(MIN_Y..=MAX_Y).contains(&y) {
        return None;
    }
    usize::try_from((y - MIN_Y) >> 4).ok()
}

pub fn section_index(section: usize) -> Option<i8> {
    i8::try_from(section)
        .ok()
        .and_then(|s| s.checked_add(MIN_SECTION))
        .filter(|&s| s <= MAX_SECTION)
}

pub fn section_from_index(index: i8) -> Option<usize> {
    usize::try_from(i16::from(index) - i16::from(MIN_SECTION))
        .ok()
        .filter(|&s| s < SECTION_COUNT)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubChunk {
    pub blocks: PalettedStorage<StateId>,
    pub liquid: Option<PalettedStorage<StateId>>,
}

impl SubChunk {
    pub fn empty(air: StateId) -> Self {
        Self {
            blocks: PalettedStorage::uniform(air),
            liquid: None,
        }
    }

    pub fn is_empty(&self, air: StateId) -> bool {
        self.blocks.is_uniform(air) && self.liquid.as_ref().is_none_or(|l| l.is_uniform(air))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pos: ChunkPos,
    air: StateId,
    sections: Vec<SubChunk>,
    biomes: Vec<PalettedStorage<BiomeId>>,
    block_entities: Vec<BlockEntity>,
}

impl Chunk {
    pub fn new(pos: ChunkPos, air: StateId, biome: BiomeId) -> Self {
        Self {
            pos,
            air,
            sections: vec![SubChunk::empty(air); SECTION_COUNT],
            biomes: vec![PalettedStorage::uniform(biome); SECTION_COUNT],
            block_entities: Vec::new(),
        }
    }

    pub fn from_sections(
        pos: ChunkPos,
        air: StateId,
        sections: [SubChunk; SECTION_COUNT],
        biomes: [PalettedStorage<BiomeId>; SECTION_COUNT],
    ) -> Self {
        Self {
            pos,
            air,
            sections: sections.into(),
            biomes: biomes.into(),
            block_entities: Vec::new(),
        }
    }

    pub fn pos(&self) -> ChunkPos {
        self.pos
    }

    pub(crate) fn set_pos(&mut self, pos: ChunkPos) {
        self.pos = pos;
    }

    pub fn air(&self) -> StateId {
        self.air
    }

    pub fn sections(&self) -> &[SubChunk] {
        &self.sections
    }

    pub fn section(&self, section: usize) -> Option<&SubChunk> {
        self.sections.get(section)
    }

    pub fn section_mut(&mut self, section: usize) -> Option<&mut SubChunk> {
        self.sections.get_mut(section)
    }

    pub fn biomes(&self) -> &[PalettedStorage<BiomeId>] {
        &self.biomes
    }

    pub fn block_entities(&self) -> &[BlockEntity] {
        &self.block_entities
    }

    pub fn block_entity(&self, pos: BlockPos) -> Option<&BlockEntity> {
        self.block_entities.iter().find(|e| e.pos == pos)
    }

    pub fn set_block_entity(&mut self, entity: BlockEntity) -> Result<(), BlockEntityError> {
        if entity.pos.chunk() != self.pos {
            return Err(BlockEntityError::OutsideChunk);
        }
        entity.validate()?;
        let full = self.block_entities.len() >= MAX_BLOCK_ENTITIES;
        match self.block_entities.iter_mut().find(|e| e.pos == entity.pos) {
            Some(slot) => *slot = entity,
            None if full => return Err(BlockEntityError::TooMany),
            None => self.block_entities.push(entity),
        }
        Ok(())
    }

    pub fn remove_block_entity(&mut self, pos: BlockPos) -> Option<BlockEntity> {
        let i = self.block_entities.iter().position(|e| e.pos == pos)?;
        Some(self.block_entities.swap_remove(i))
    }

    pub fn filled_sections(&self) -> usize {
        self.sections
            .iter()
            .rposition(|s| !s.is_empty(self.air))
            .map_or(0, |i| i + 1)
    }

    pub fn block(&self, x: u8, y: i32, z: u8) -> Option<StateId> {
        let pos = local(x, y, z)?;
        let section = self.sections.get(section_of(y)?)?;
        Some(section.blocks.get(pos))
    }

    pub fn liquid(&self, x: u8, y: i32, z: u8) -> Option<StateId> {
        let pos = local(x, y, z)?;
        let section = self.sections.get(section_of(y)?)?;
        Some(section.liquid.as_ref().map_or(self.air, |l| l.get(pos)))
    }

    pub fn set_block(&mut self, x: u8, y: i32, z: u8, state: StateId) -> Result<(), ChunkError> {
        let pos = local(x, y, z).ok_or(ChunkError::ColumnOutOfRange { x, z })?;
        let section = section_of(y)
            .and_then(|s| self.sections.get_mut(s))
            .ok_or(ChunkError::OutOfRange(y))?;
        section.blocks.set(pos, state);
        Ok(())
    }

    pub fn biome(&self, x: u8, y: i32, z: u8) -> Option<BiomeId> {
        let pos = local(x, y, z)?;
        let storage = self.biomes.get(section_of(y)?)?;
        Some(storage.get(pos))
    }

    pub fn set_biome(&mut self, x: u8, y: i32, z: u8, biome: BiomeId) -> Result<(), ChunkError> {
        let pos = local(x, y, z).ok_or(ChunkError::ColumnOutOfRange { x, z })?;
        let storage = section_of(y)
            .and_then(|s| self.biomes.get_mut(s))
            .ok_or(ChunkError::OutOfRange(y))?;
        storage.set(pos, biome);
        Ok(())
    }

    pub fn highest_block(&self, x: u8, z: u8) -> Option<i32> {
        local(x, 0, z)?;
        self.sections
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, s)| !s.blocks.is_uniform(self.air))
            .find_map(|(i, s)| {
                (0..16u8)
                    .rev()
                    .find(|&y| s.blocks.get(LocalPos::new(x, y, z)) != self.air)
                    .map(|y| MIN_Y + (i as i32) * 16 + i32::from(y))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_entity::NamedStack;

    const AIR: StateId = StateId(0);
    const STONE: StateId = StateId(1);

    #[test]
    fn block_entities_stay_inside_their_chunk_and_replace_by_position() {
        let mut chunk = Chunk::new(ChunkPos::new(1, -1), AIR, BiomeId(0));
        let pos = BlockPos::new(17, 5, -3);
        let mut e = BlockEntity::new(pos, "minecraft:furnace");
        assert_eq!(chunk.set_block_entity(e.clone()), Ok(()));
        e.items.push((
            2,
            NamedStack {
                name: "minecraft:iron_ingot".into(),
                count: 1,
                damage: 0,
            },
        ));
        assert_eq!(chunk.set_block_entity(e.clone()), Ok(()));
        assert_eq!(chunk.block_entities().len(), 1);
        assert_eq!(chunk.block_entity(pos), Some(&e));
        assert_eq!(
            chunk.set_block_entity(BlockEntity::new(BlockPos::new(0, 5, 0), "x")),
            Err(BlockEntityError::OutsideChunk)
        );
        for i in 1..MAX_BLOCK_ENTITIES as i32 {
            let p = BlockPos::new(16 + (i & 15), MIN_Y + (i >> 8), -16 + ((i >> 4) & 15));
            assert_eq!(
                chunk.set_block_entity(BlockEntity::new(p, "x")),
                Ok(()),
                "{i}"
            );
        }
        assert_eq!(
            chunk.set_block_entity(BlockEntity::new(BlockPos::new(16, 200, -16), "x")),
            Err(BlockEntityError::TooMany)
        );
        assert_eq!(chunk.remove_block_entity(pos), Some(e));
        assert_eq!(chunk.remove_block_entity(pos), None);
    }

    #[test]
    fn audit_wsg13_columns_past_15_are_refused_instead_of_wrapping() {
        let mut chunk = Chunk::new(ChunkPos::new(0, 0), AIR, BiomeId(0));
        assert_eq!(
            chunk.set_block(16, 0, 0, STONE),
            Err(ChunkError::ColumnOutOfRange { x: 16, z: 0 })
        );
        assert_eq!(
            chunk.set_biome(0, 0, 255, BiomeId(3)),
            Err(ChunkError::ColumnOutOfRange { x: 0, z: 255 })
        );
        assert_eq!(chunk.block(0, 0, 0), Some(AIR));
        assert_eq!(chunk.block(16, 0, 0), None);
        assert_eq!(chunk.biome(0, 0, 16), None);
        assert_eq!(chunk.highest_block(17, 0), None);
        assert_eq!(chunk.set_block(15, 0, 15, STONE), Ok(()));
        assert_eq!(chunk.block(15, 0, 15), Some(STONE));
        assert_eq!(chunk.block(31, 0, 15), None);
    }

    #[test]
    fn section_math() {
        assert_eq!(section_of(-64), Some(0));
        assert_eq!(section_of(-49), Some(0));
        assert_eq!(section_of(-48), Some(1));
        assert_eq!(section_of(319), Some(23));
        assert_eq!(section_of(320), None);
        assert_eq!(section_of(-65), None);
        assert_eq!(section_of(i32::MIN), None);
        assert_eq!(section_index(0), Some(-4));
        assert_eq!(section_index(23), Some(19));
        assert_eq!(section_index(24), None);
        assert_eq!(section_from_index(-4), Some(0));
        assert_eq!(section_from_index(19), Some(23));
        assert_eq!(section_from_index(20), None);
        assert_eq!(section_from_index(-5), None);
    }

    #[test]
    fn blocks_and_biomes() {
        let mut c = Chunk::new(ChunkPos::new(1, -1), AIR, PLAINS);
        assert_eq!(c.filled_sections(), 0);
        assert_eq!(c.set_block(3, -64, 4, STONE), Ok(()));
        assert_eq!(c.set_block(3, 100, 4, STONE), Ok(()));
        assert_eq!(
            c.set_block(0, 320, 0, STONE),
            Err(ChunkError::OutOfRange(320))
        );
        assert_eq!(c.block(3, -64, 4), Some(STONE));
        assert_eq!(c.block(3, -63, 4), Some(AIR));
        assert_eq!(c.block(3, 1000, 4), None);
        assert_eq!(c.liquid(3, -64, 4), Some(AIR));
        assert_eq!(c.liquid(3, 1000, 4), None);
        assert_eq!(c.liquid(16, 0, 4), None);
        if let Some(section) = c.section_mut(0) {
            let mut liquid = PalettedStorage::uniform(AIR);
            liquid.set(LocalPos::new(3, 0, 4), STONE);
            section.liquid = Some(liquid);
        }
        assert_eq!(c.liquid(3, -64, 4), Some(STONE));
        assert_eq!(c.liquid(3, -63, 4), Some(AIR));
        assert_eq!(c.block(3, -64, 4), Some(STONE));
        assert_eq!(c.filled_sections(), section_of(100).map_or(0, |s| s + 1));
        assert_eq!(c.highest_block(3, 4), Some(100));
        assert_eq!(c.highest_block(0, 0), None);
        assert_eq!(c.set_biome(0, 0, 0, BiomeId(7)), Ok(()));
        assert_eq!(c.biome(0, 0, 0), Some(BiomeId(7)));
        assert_eq!(c.biome(1, 0, 0), Some(PLAINS));
    }
}
