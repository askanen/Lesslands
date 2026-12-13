use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;

use lesslands_types::ChunkPos;

use crate::chunk::Chunk;
use crate::flat::FlatGenerator;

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
}

impl Region {
    pub fn new(id: RegionId, bounds: RegionBounds, max_chunks: usize) -> Self {
        Self {
            id,
            bounds,
            max_chunks,
            chunks: HashMap::new(),
        }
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

    pub fn load_or_generate(
        &mut self,
        pos: ChunkPos,
        generator: &FlatGenerator,
    ) -> Result<&mut Chunk, RegionError> {
        self.check(pos)?;
        let full = self.chunks.len() >= self.max_chunks;
        match self.chunks.entry(pos) {
            Entry::Occupied(e) => Ok(e.into_mut()),
            Entry::Vacant(_) if full => Err(RegionError::Full {
                region: self.id,
                max: self.max_chunks,
            }),
            Entry::Vacant(e) => Ok(e.insert(generator.generate(pos))),
        }
    }

    pub fn unload(&mut self, pos: ChunkPos) -> Option<Chunk> {
        self.chunks.remove(&pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_states::BlockStates;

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
            region.load_or_generate(outside, &generator).map(|_| ()),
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
        region.load_or_generate(ChunkPos::new(0, 0), &generator)?;
        region.load_or_generate(ChunkPos::new(-1, 1), &generator)?;
        region.load_or_generate(ChunkPos::new(0, 0), &generator)?;
        assert_eq!(region.len(), 2);
        assert!(matches!(
            region.load_or_generate(ChunkPos::new(1, 1), &generator),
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
    fn whole_world_owns_everything() {
        let region = Region::whole_world(16);
        assert!(region.owns(ChunkPos::new(i32::MIN, i32::MAX)));
        assert!(region.owns(ChunkPos::new(0, 0)));
    }
}
