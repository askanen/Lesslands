use std::collections::{HashMap, HashSet};
use std::fmt;

use lesslands_types::{BlockPos, ChunkPos};

use crate::block_states::StateId;
use crate::chunk::{Chunk, ChunkError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RegionId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RegionBounds {
    pub min: ChunkPos,
    pub max: ChunkPos,
}

impl RegionBounds {
    pub const ALL: Self = Self {
        min: ChunkPos::new(i32::MIN, i32::MIN),
        max: ChunkPos::new(i32::MAX, i32::MAX),
    };

    pub fn contains(&self, pos: ChunkPos) -> bool {
        (self.min.x..=self.max.x).contains(&pos.x) && (self.min.z..=self.max.z).contains(&pos.z)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegionError {
    NotOwned { region: RegionId, pos: ChunkPos },
    Full { region: RegionId, max: usize },
    NotLoaded(ChunkPos),
    EditLimit { region: RegionId, max: usize },
    Block(ChunkError),
}

impl fmt::Display for RegionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOwned { region, pos } => write!(
                f,
                "chunk {},{} is not owned by region {}",
                pos.x, pos.z, region.0
            ),
            Self::Full { region, max } => {
                write!(f, "region {} already holds {max} chunks", region.0)
            }
            Self::NotLoaded(pos) => write!(f, "chunk {},{} is not loaded", pos.x, pos.z),
            Self::EditLimit { region, max } => {
                write!(f, "region {} already keeps {max} edited chunks", region.0)
            }
            Self::Block(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for RegionError {}

#[derive(Debug)]
pub struct Region {
    id: RegionId,
    bounds: RegionBounds,
    max_chunks: usize,
    chunks: HashMap<ChunkPos, Chunk>,
    max_edited: usize,
    edited: HashSet<ChunkPos>,
    parked: HashMap<ChunkPos, Chunk>,
    dirty: HashSet<ChunkPos>,
}

impl Region {
    pub fn new(id: RegionId, bounds: RegionBounds, max_chunks: usize) -> Self {
        Self {
            id,
            bounds,
            max_chunks,
            chunks: HashMap::new(),
            max_edited: max_chunks,
            edited: HashSet::new(),
            parked: HashMap::new(),
            dirty: HashSet::new(),
        }
    }

    pub fn set_max_edited(&mut self, max: usize) {
        self.max_edited = max;
    }

    pub fn edited(&self) -> usize {
        self.edited.len()
    }

    pub fn is_edited(&self, pos: ChunkPos) -> bool {
        self.edited.contains(&pos)
    }

    pub fn is_dirty(&self, pos: ChunkPos) -> bool {
        self.dirty.contains(&pos)
    }

    pub fn dirty_count(&self) -> usize {
        self.dirty.len()
    }

    pub fn dirty_chunks(&self) -> Vec<ChunkPos> {
        let mut out: Vec<ChunkPos> = self.dirty.iter().copied().collect();
        out.sort_unstable();
        out
    }

    pub fn mark_dirty(&mut self, pos: ChunkPos) -> bool {
        if !self.chunks.contains_key(&pos) && !self.parked.contains_key(&pos) {
            return false;
        }
        self.dirty.insert(pos);
        true
    }

    pub fn clean(&mut self, pos: ChunkPos) -> Option<&Chunk> {
        let chunk = self.chunks.get(&pos)?;
        self.dirty.remove(&pos).then_some(chunk)
    }

    pub fn block(&self, pos: BlockPos) -> Option<StateId> {
        self.chunks
            .get(&pos.chunk())?
            .block(pos.local_x(), pos.y, pos.local_z())
    }

    pub fn set_block(&mut self, pos: BlockPos, state: StateId) -> Result<StateId, RegionError> {
        let chunk_pos = pos.chunk();
        let fresh = !self.edited.contains(&chunk_pos);
        if fresh && self.edited.len() >= self.max_edited {
            return Err(RegionError::EditLimit {
                region: self.id,
                max: self.max_edited,
            });
        }
        let chunk = self
            .chunks
            .get_mut(&chunk_pos)
            .ok_or(RegionError::NotLoaded(chunk_pos))?;
        let (x, z) = (pos.local_x(), pos.local_z());
        let old = chunk
            .block(x, pos.y, z)
            .ok_or(RegionError::Block(ChunkError::OutOfRange(pos.y)))?;
        chunk
            .set_block(x, pos.y, z, state)
            .map_err(RegionError::Block)?;
        if fresh {
            self.edited.insert(chunk_pos);
        }
        self.dirty.insert(chunk_pos);
        Ok(old)
    }

    pub fn evict(&mut self, pos: ChunkPos) -> bool {
        let Some(chunk) = self.chunks.remove(&pos) else {
            return false;
        };
        if self.edited.contains(&pos) {
            self.parked.insert(pos, chunk);
        } else {
            self.dirty.remove(&pos);
        }
        true
    }

    pub fn whole_world(max_chunks: usize) -> Self {
        Self::new(RegionId(0), RegionBounds::ALL, max_chunks)
    }

    pub fn id(&self) -> RegionId {
        self.id
    }

    pub fn bounds(&self) -> RegionBounds {
        self.bounds
    }

    pub fn owns(&self, pos: ChunkPos) -> bool {
        self.bounds.contains(pos)
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        self.chunks.get(&pos)
    }

    pub fn chunk_mut(&mut self, pos: ChunkPos) -> Option<&mut Chunk> {
        self.chunks.get_mut(&pos)
    }

    fn check(&self, pos: ChunkPos) -> Result<(), RegionError> {
        if !self.owns(pos) {
            return Err(RegionError::NotOwned {
                region: self.id,
                pos,
            });
        }
        Ok(())
    }

    fn check_room(&self) -> Result<(), RegionError> {
        if self.chunks.len() >= self.max_chunks {
            return Err(RegionError::Full {
                region: self.id,
                max: self.max_chunks,
            });
        }
        Ok(())
    }

    pub fn insert(&mut self, chunk: Chunk) -> Result<Option<Chunk>, RegionError> {
        let pos = chunk.pos();
        self.check(pos)?;
        if !self.chunks.contains_key(&pos) {
            self.check_room()?;
        }
        Ok(self.chunks.insert(pos, chunk))
    }

    pub fn restore(&mut self, pos: ChunkPos) -> Result<Option<&mut Chunk>, RegionError> {
        self.check(pos)?;
        if !self.chunks.contains_key(&pos) {
            if !self.parked.contains_key(&pos) {
                return Ok(None);
            }
            self.check_room()?;
            if let Some(chunk) = self.parked.remove(&pos) {
                self.chunks.insert(pos, chunk);
            }
        }
        Ok(self.chunks.get_mut(&pos))
    }

    pub fn adopt(&mut self, chunk: Chunk) -> Result<&mut Chunk, RegionError> {
        let pos = chunk.pos();
        self.check(pos)?;
        if !self.chunks.contains_key(&pos) {
            self.check_room()?;
            let kept = self.parked.remove(&pos).unwrap_or(chunk);
            self.chunks.insert(pos, kept);
        }
        self.chunks.get_mut(&pos).ok_or(RegionError::NotLoaded(pos))
    }

    pub fn unload(&mut self, pos: ChunkPos) -> Option<Chunk> {
        self.edited.remove(&pos);
        self.parked.remove(&pos);
        self.dirty.remove(&pos);
        self.chunks.remove(&pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_states::BlockStates;
    use crate::flat::FlatGenerator;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn bounds_and_capacity() -> TestResult {
        let states = BlockStates::vanilla()?;
        let generator = FlatGenerator::vanilla(&states)?;
        let bounds = RegionBounds {
            min: ChunkPos::new(-1, -1),
            max: ChunkPos::new(1, 1),
        };
        let mut region = Region::new(RegionId(3), bounds, 2);
        let outside = ChunkPos::new(2, 0);
        assert_eq!(
            region.adopt(generator.generate(outside)).map(|_| ()),
            Err(RegionError::NotOwned {
                region: RegionId(3),
                pos: outside
            })
        );
        assert_eq!(
            region.insert(generator.generate(outside)).map(|_| ()),
            Err(RegionError::NotOwned {
                region: RegionId(3),
                pos: outside
            })
        );
        region.adopt(generator.generate(ChunkPos::new(0, 0)))?;
        region.adopt(generator.generate(ChunkPos::new(-1, 1)))?;
        region.adopt(generator.generate(ChunkPos::new(0, 0)))?;
        assert_eq!(region.len(), 2);
        assert!(matches!(
            region.adopt(generator.generate(ChunkPos::new(1, 1))),
            Err(RegionError::Full { max: 2, .. })
        ));
        assert!(
            region
                .insert(generator.generate(ChunkPos::new(0, 0)))?
                .is_some()
        );
        assert!(region.unload(ChunkPos::new(0, 0)).is_some());
        assert!(region.chunk(ChunkPos::new(0, 0)).is_none());
        assert!(region.chunk(ChunkPos::new(-1, 1)).is_some());
        Ok(())
    }

    #[test]
    fn edits_survive_eviction_and_are_capped() -> TestResult {
        let states = BlockStates::vanilla()?;
        let generator = FlatGenerator::vanilla(&states)?;
        let mut region = Region::whole_world(16);
        region.set_max_edited(1);
        let grass = BlockPos::new(-3, -61, 5);
        let air = states.air();
        assert_eq!(
            region.set_block(grass, air),
            Err(RegionError::NotLoaded(grass.chunk()))
        );
        region.adopt(generator.generate(grass.chunk()))?;
        let before = region.block(grass);
        assert_eq!(region.set_block(grass, air)?, before.ok_or("no block")?);
        assert_eq!(region.block(grass), Some(air));
        assert!(region.is_edited(grass.chunk()));
        assert!(matches!(
            region.set_block(BlockPos::new(-3, 400, 5), air),
            Err(RegionError::Block(_))
        ));

        let other = BlockPos::new(40, -61, 0);
        region.adopt(generator.generate(other.chunk()))?;
        assert!(matches!(
            region.set_block(other, air),
            Err(RegionError::EditLimit { max: 1, .. })
        ));
        assert_eq!(region.block(other), before);

        assert!(region.evict(grass.chunk()));
        assert!(region.evict(other.chunk()));
        assert!(!region.evict(other.chunk()));
        assert_eq!(region.block(grass), None);
        assert_eq!(region.len(), 0);
        region.adopt(generator.generate(grass.chunk()))?;
        assert_eq!(region.block(grass), Some(air));
        region.adopt(generator.generate(other.chunk()))?;
        assert_eq!(region.block(other), before);

        assert!(region.unload(grass.chunk()).is_some());
        assert_eq!(region.edited(), 0);
        region.adopt(generator.generate(grass.chunk()))?;
        assert_eq!(region.block(grass), before);
        Ok(())
    }

    #[test]
    fn restore_brings_back_parked_chunks_only() -> TestResult {
        let states = BlockStates::vanilla()?;
        let generator = FlatGenerator::vanilla(&states)?;
        let mut region = Region::whole_world(1);
        let grass = BlockPos::new(2, -61, 2);
        let air = states.air();
        assert!(region.restore(grass.chunk())?.is_none());
        region.adopt(generator.generate(grass.chunk()))?;
        assert!(region.restore(grass.chunk())?.is_some());
        region.set_block(grass, air)?;
        assert!(region.evict(grass.chunk()));
        let far = ChunkPos::new(9, 9);
        region.adopt(generator.generate(far))?;
        assert!(matches!(
            region.restore(grass.chunk()),
            Err(RegionError::Full { max: 1, .. })
        ));
        assert!(region.evict(far));
        assert!(region.restore(far)?.is_none());
        assert!(region.restore(grass.chunk())?.is_some());
        assert_eq!(region.block(grass), Some(air));
        Ok(())
    }

    #[test]
    fn edits_mark_chunks_dirty_until_cleaned() -> TestResult {
        let states = BlockStates::vanilla()?;
        let generator = FlatGenerator::vanilla(&states)?;
        let mut region = Region::whole_world(8);
        let air = states.air();
        let a = BlockPos::new(1, -61, 1);
        let b = BlockPos::new(-20, -61, 33);
        region.adopt(generator.generate(a.chunk()))?;
        region.adopt(generator.generate(b.chunk()))?;
        assert_eq!(region.dirty_count(), 0);
        assert!(region.clean(a.chunk()).is_none());
        region.set_block(b, air)?;
        region.set_block(a, air)?;
        assert_eq!(region.dirty_chunks(), {
            let mut v = vec![a.chunk(), b.chunk()];
            v.sort_unstable();
            v
        });
        let saved = region.clean(a.chunk()).cloned().ok_or("not dirty")?;
        assert_eq!(saved.block(1, -61, 1), Some(air));
        assert!(!region.is_dirty(a.chunk()));
        assert!(region.is_edited(a.chunk()));
        assert!(region.clean(a.chunk()).is_none());
        assert!(region.mark_dirty(a.chunk()));
        assert!(!region.mark_dirty(ChunkPos::new(500, 500)));

        assert!(region.evict(b.chunk()));
        assert!(region.is_dirty(b.chunk()));
        assert!(region.clean(b.chunk()).is_none());
        region.adopt(generator.generate(b.chunk()))?;
        assert!(region.clean(b.chunk()).is_some());

        let c = ChunkPos::new(7, 7);
        region.adopt(generator.generate(c))?;
        assert!(region.mark_dirty(c));
        assert!(region.evict(c));
        assert!(!region.is_dirty(c));

        assert!(region.unload(a.chunk()).is_some());
        assert_eq!(region.dirty_count(), 0);
        Ok(())
    }

    #[test]
    fn whole_world_owns_everything() {
        let region = Region::whole_world(16);
        assert!(region.owns(ChunkPos::new(i32::MIN, i32::MAX)));
        assert!(region.owns(ChunkPos::new(0, 0)));
    }
}
