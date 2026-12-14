use std::sync::{Arc, OnceLock};

use lesslands_types::ChunkPos;
use lesslands_world::chunk::MIN_Y;
use lesslands_world::{BlockStates, Chunk, StateId};

use super::Features;
use crate::check::mix;
use crate::decorate::{Area, Logs, Snapshot, View, WriteLog, merge};
use crate::generator::{GenerateError, Generator};
use crate::pipeline::{self, Staged};
use crate::vanilla::{Biome, bedrock_biome};

pub const SEA: i32 = 62;
pub const BIOMES: [Biome; 12] = [
    Biome::Plains,
    Biome::Forest,
    Biome::Taiga,
    Biome::SnowyPlains,
    Biome::Savanna,
    Biome::Jungle,
    Biome::BirchForest,
    Biome::DarkForest,
    Biome::Swamp,
    Biome::FlowerForest,
    Biome::OldGrowthSpruceTaiga,
    Biome::SnowyTaiga,
];

pub struct Hills {
    pub features: Arc<Features>,
    pub states: &'static BlockStates,
    seed: i64,
    stone: StateId,
    dirt: StateId,
    grass: StateId,
    sand: StateId,
    water: StateId,
    bedrock: StateId,
    only: Option<Biome>,
}

pub fn states() -> Option<&'static BlockStates> {
    static CELL: OnceLock<Option<BlockStates>> = OnceLock::new();
    CELL.get_or_init(|| BlockStates::vanilla().ok()).as_ref()
}

impl Hills {
    pub fn new(seed: i64, only: Option<Biome>) -> Option<Self> {
        let states = states()?;
        let find = |n: &str| states.default_state(n);
        Some(Self {
            features: Arc::new(Features::new(states).ok()?),
            states,
            seed,
            stone: find("minecraft:stone")?,
            dirt: find("minecraft:dirt")?,
            grass: find("minecraft:grass_block")?,
            sand: find("minecraft:sand")?,
            water: find("minecraft:water")?,
            bedrock: find("minecraft:bedrock")?,
            only,
        })
    }

    pub fn reseeded(&self, seed: i64, only: Option<Biome>) -> Self {
        Self {
            features: Arc::clone(&self.features),
            seed,
            only,
            ..*self
        }
    }

    pub fn shared() -> Option<&'static Self> {
        static CELL: OnceLock<Option<Hills>> = OnceLock::new();
        CELL.get_or_init(|| Self::new(99, None)).as_ref()
    }

    pub fn biome(&self, pos: ChunkPos) -> Biome {
        self.only.unwrap_or_else(|| {
            let cell = ChunkPos::new(pos.x.div_euclid(3), pos.z.div_euclid(3));
            BIOMES
                .get((mix(cell, 3) % BIOMES.len() as u64) as usize)
                .copied()
                .unwrap_or(Biome::Plains)
        })
    }

    pub fn height(&self, x: i32, z: i32) -> i32 {
        let cell = ChunkPos::new(x.div_euclid(6), z.div_euclid(6));
        SEA - 3 + (mix(cell, 11) % 9) as i32
    }

    fn column(&self, chunk: &mut Chunk, x: u8, z: u8) -> Result<(), GenerateError> {
        let pos = chunk.pos();
        let h = self.height(pos.x * 16 + i32::from(x), pos.z * 16 + i32::from(z));
        let failed = |_| GenerateError::Failed("column");
        chunk.set_block(x, MIN_Y, z, self.bedrock).map_err(failed)?;
        for y in MIN_Y + 1..=h {
            let state = if y <= h - 4 {
                self.stone
            } else if y < h {
                self.dirt
            } else if h >= SEA {
                self.grass
            } else {
                self.sand
            };
            chunk.set_block(x, y, z, state).map_err(failed)?;
        }
        for y in h + 1..=SEA {
            chunk.set_block(x, y, z, self.water).map_err(failed)?;
        }
        Ok(())
    }
}

impl Staged for Hills {
    fn terrain(&self, pos: ChunkPos) -> Result<Snapshot, GenerateError> {
        let mut chunk = Chunk::new(pos, self.states.air(), bedrock_biome(self.biome(pos)));
        for x in 0..16 {
            for z in 0..16 {
                self.column(&mut chunk, x, z)?;
            }
        }
        Ok(Snapshot::new(chunk))
    }

    fn decorate(&self, pos: ChunkPos, area: &Area) -> Result<WriteLog, GenerateError> {
        let mut view = View::new(area, self.features.traits());
        if view.center() != pos {
            return Err(GenerateError::WrongPosition);
        }
        self.features.decorate(self.seed, &mut view);
        view.into_log().ok_or(GenerateError::Failed("overflow"))
    }

    fn finish(
        &self,
        _pos: ChunkPos,
        terrain: &Snapshot,
        logs: &Logs,
    ) -> Result<Chunk, GenerateError> {
        let mut chunk = merge(terrain, logs, self.features.traits());
        self.features.freeze(&mut chunk);
        Ok(chunk)
    }
}

impl Generator for Hills {
    fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
        pipeline::alone(self, pos)
    }

    fn staged(&self) -> Option<&dyn Staged> {
        Some(self)
    }
}
