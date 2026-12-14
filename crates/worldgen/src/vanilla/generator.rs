use std::fmt;
use std::sync::{Arc, Mutex};

use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::chunk::SECTION_COUNT;
use lesslands_world::storage::VOLUME;
use lesslands_world::{BiomeId, Bits, BlockStates, Chunk, LocalPos, PalettedStorage, SubChunk};

use super::biomes::{BIOMES, Biome};
use super::features::Features;
use super::{BiomeList, CLIMATE, OVERWORLD, Overworld, ROUTER};
use crate::climate::{TreeError, Warm};
use crate::density::{CompileError, EvalError, Evaluator, GraphError, Grid, Instance, Precision};
use crate::generator::{GenerateError, Generator};
use crate::pipeline::{self, Staged};
use crate::terrain::{self, Block, Palette, Shape, Stage, Terrain, TerrainChunk};

pub const QUARTS_Y: usize = (OVERWORLD.height / 4) as usize;
pub const SPAWN_SEARCH_CHUNKS: i32 = 32;
pub const SHAPE: Shape = Shape {
    min_y: OVERWORLD.min_y,
    height: OVERWORLD.height,
    sea_level: OVERWORLD.sea_level,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VanillaError {
    Graph(GraphError),
    Compile(CompileError),
    Tree(TreeError),
    MissingBlock(&'static str),
    Rules(&'static str),
    Feature(&'static str),
}

impl fmt::Display for VanillaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Graph(e) => write!(f, "overworld graph: {e}"),
            Self::Compile(e) => write!(f, "overworld program: {e}"),
            Self::Tree(e) => write!(f, "overworld biome list: {e}"),
            Self::MissingBlock(name) => write!(f, "block data lacks {name}"),
            Self::Rules(why) => write!(f, "overworld material rules: {why}"),
            Self::Feature(why) => write!(f, "feature data: {why}"),
        }
    }
}

impl std::error::Error for VanillaError {}

#[derive(Debug, Default)]
struct Scratch {
    terrain: Evaluator,
    climate: Evaluator,
    pipeline: terrain::Scratch,
}

#[derive(Debug)]
pub struct VanillaGenerator {
    seed: i64,
    precision: Precision,
    terrain: Instance,
    climate: Instance,
    biomes: BiomeList<i64>,
    pipeline: Terrain,
    palette: Palette,
    features: Arc<Features>,
    pool: Mutex<Vec<Scratch>>,
}

pub fn bedrock_biome(biome: Biome) -> BiomeId {
    BiomeId(biome.bedrock().1)
}

impl VanillaGenerator {
    pub fn new(states: &BlockStates, seed: i64) -> Result<Self, VanillaError> {
        Self::with_precision(states, seed, Precision::Single)
    }

    pub fn with_precision(
        states: &BlockStates,
        seed: i64,
        precision: Precision,
    ) -> Result<Self, VanillaError> {
        let overworld = Overworld::new().map_err(VanillaError::Graph)?;
        let terrain = overworld.compile(&[ROUTER.final_density], precision)?;
        let climate = overworld.compile(&CLIMATE, precision)?;
        Ok(Self {
            seed,
            precision,
            terrain: Instance::new(terrain, seed),
            climate: Instance::new(climate, seed),
            biomes: BiomeList::quantized().map_err(VanillaError::Tree)?,
            pipeline: Terrain::new(SHAPE, precision, seed)?,
            palette: Palette::resolve(states).map_err(|e| VanillaError::MissingBlock(e.0))?,
            features: Arc::new(Features::new(states)?),
            pool: Mutex::new(Vec::new()),
        })
    }

    pub fn reseeded(&self, seed: i64) -> Self {
        Self {
            seed,
            precision: self.precision,
            terrain: Instance::new(self.terrain.program().clone(), seed),
            climate: Instance::new(self.climate.program().clone(), seed),
            biomes: self.biomes.clone(),
            pipeline: self.pipeline.reseeded(seed),
            palette: self.palette.clone(),
            features: Arc::clone(&self.features),
            pool: Mutex::new(Vec::new()),
        }
    }

    pub fn terrain(&self, pos: ChunkPos, stage: Stage) -> Result<TerrainChunk, GenerateError> {
        let mut scratch = self.scratch();
        let result = self.terrain_chunk(&mut scratch, pos, stage).map(|(t, _)| t);
        self.recycle(scratch);
        result
    }

    fn terrain_chunk(
        &self,
        scratch: &mut Scratch,
        pos: ChunkPos,
        stage: Stage,
    ) -> Result<(TerrainChunk, Vec<Biome>), GenerateError> {
        let quarts = self.chunk_biomes(&mut scratch.climate, pos)?;
        let Scratch {
            terrain, pipeline, ..
        } = scratch;
        let density = self.run_terrain(terrain, pos)?;
        let chunk = self
            .pipeline
            .build(pipeline, pos, density, &quarts, QUARTS_Y, stage)?;
        Ok((chunk, quarts))
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }

    pub fn precision(&self) -> Precision {
        self.precision
    }

    pub fn features(&self) -> &Features {
        &self.features
    }

    pub fn undecorated(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
        let mut scratch = self.scratch();
        let result = self.build(&mut scratch, pos);
        self.recycle(scratch);
        result
    }

    fn scratch(&self) -> Scratch {
        self.pool
            .lock()
            .ok()
            .and_then(|mut pool| pool.pop())
            .unwrap_or_default()
    }

    fn recycle(&self, scratch: Scratch) {
        if let Ok(mut pool) = self.pool.lock()
            && pool.len() < 64
        {
            pool.push(scratch);
        }
    }

    pub fn density(&self, pos: ChunkPos) -> Result<Vec<f64>, GenerateError> {
        let mut scratch = self.scratch();
        let result = self
            .run_terrain(&mut scratch.terrain, pos)
            .map(<[f64]>::to_vec);
        self.recycle(scratch);
        result
    }

    fn run_terrain<'a>(
        &self,
        evaluator: &'a mut Evaluator,
        pos: ChunkPos,
    ) -> Result<&'a [f64], GenerateError> {
        let grid = Grid::new(
            [pos.x * 16, OVERWORLD.min_y, pos.z * 16],
            [1, 1, 1],
            [16, OVERWORLD.height as u32, 16],
        )
        .map_err(|_| GenerateError::Failed("chunk outside the generation limits"))?;
        evaluator.run(&self.terrain, &grid).map_err(eval_error)?;
        evaluator
            .output(0)
            .ok_or(GenerateError::Failed("missing terrain output"))
    }

    pub fn quart_biomes(&self, pos: ChunkPos) -> Result<Vec<Biome>, GenerateError> {
        let mut scratch = self.scratch();
        let result = self.chunk_biomes(&mut scratch.climate, pos);
        self.recycle(scratch);
        result
    }

    pub fn climate(&self, qx: i32, qy: i32, qz: i32) -> Result<[f64; 6], GenerateError> {
        let mut evaluator = Evaluator::new();
        let grid = Grid::point(qx * 4, qy * 4, qz * 4)
            .map_err(|_| GenerateError::Failed("position outside the generation limits"))?;
        evaluator.run(&self.climate, &grid).map_err(eval_error)?;
        let mut out = [0.0; 6];
        for (i, value) in out.iter_mut().enumerate() {
            *value = evaluator
                .output(i)
                .and_then(|v| v.first())
                .copied()
                .ok_or(GenerateError::Failed("missing climate output"))?;
        }
        Ok(out)
    }

    pub fn biome_at(&self, qx: i32, qy: i32, qz: i32) -> Result<Biome, GenerateError> {
        let climate = self.climate(qx, qy, qz)?;
        Ok(self
            .biomes
            .find(&BiomeList::<i64>::target(climate), &mut Warm::default()))
    }

    fn chunk_biomes(
        &self,
        evaluator: &mut Evaluator,
        pos: ChunkPos,
    ) -> Result<Vec<Biome>, GenerateError> {
        let grid = Grid::new(
            [pos.x * 16, OVERWORLD.min_y, pos.z * 16],
            [4, 4, 4],
            [4, QUARTS_Y as u32, 4],
        )
        .map_err(|_| GenerateError::Failed("chunk outside the generation limits"))?;
        evaluator.run(&self.climate, &grid).map_err(eval_error)?;
        let fields: Vec<&[f64]> = (0..CLIMATE.len())
            .map(|i| evaluator.output(i).unwrap_or(&[]))
            .collect();
        let lanes = grid.lanes();
        let mut warm = Warm::default();
        let mut out = Vec::with_capacity(lanes);
        for lane in 0..lanes {
            let mut climate = [0.0; 6];
            for (value, field) in climate.iter_mut().zip(&fields) {
                *value = field.get(lane).copied().unwrap_or(0.0);
            }
            out.push(
                self.biomes
                    .find(&BiomeList::<i64>::target(climate), &mut warm),
            );
        }
        Ok(out)
    }

    pub fn surface(&self, x: i32, z: i32) -> Result<Option<i32>, GenerateError> {
        let mut scratch = self.scratch();
        let result = self.column_top(&mut scratch.terrain, x, z);
        self.recycle(scratch);
        result
    }

    fn column_top(
        &self,
        evaluator: &mut Evaluator,
        x: i32,
        z: i32,
    ) -> Result<Option<i32>, GenerateError> {
        let grid = Grid::new(
            [x, OVERWORLD.min_y, z],
            [1, 1, 1],
            [1, OVERWORLD.height as u32, 1],
        )
        .map_err(|_| GenerateError::Failed("column outside the generation limits"))?;
        evaluator.run(&self.terrain, &grid).map_err(eval_error)?;
        let column = evaluator
            .output(0)
            .ok_or(GenerateError::Failed("missing terrain output"))?;
        Ok(column
            .iter()
            .rposition(|d| *d > 0.0)
            .map(|top| OVERWORLD.min_y + top as i32))
    }

    pub fn spawn(&self) -> BlockPos {
        let fallback = BlockPos::new(0, OVERWORLD.sea_level + 1, 0);
        let mut scratch = self.scratch();
        let mut found = None;
        'search: for ring in 0..=SPAWN_SEARCH_CHUNKS {
            for cz in -ring..=ring {
                for cx in -ring..=ring {
                    if cx.abs() != ring && cz.abs() != ring {
                        continue;
                    }
                    let (x, z) = (cx * 16 + 8, cz * 16 + 8);
                    match self.column_top(&mut scratch.terrain, x, z) {
                        Ok(Some(y)) if y >= OVERWORLD.sea_level => {
                            found = Some(BlockPos::new(x, y + 1, z));
                            break 'search;
                        }
                        Ok(_) => {}
                        Err(_) => break 'search,
                    }
                }
            }
        }
        self.recycle(scratch);
        found.unwrap_or(fallback)
    }
}

fn eval_error(error: EvalError) -> GenerateError {
    match error {
        EvalError::Grid(_) => GenerateError::Failed("chunk outside the generation limits"),
        _ => GenerateError::Failed("terrain evaluation failed"),
    }
}

fn pack<T: Copy + Eq>(values: &[T]) -> Option<PalettedStorage<T>> {
    let mut palette: Vec<T> = Vec::new();
    let mut indices = Vec::with_capacity(VOLUME);
    for value in values.iter().take(VOLUME) {
        let index = match palette.iter().position(|p| p == value) {
            Some(i) => i,
            None => {
                palette.push(*value);
                palette.len() - 1
            }
        };
        indices.push(index as u32);
    }
    let first = *palette.first()?;
    if palette.len() == 1 {
        return Some(PalettedStorage::uniform(first));
    }
    let bits = Bits::for_palette_len(palette.len())?;
    let per_word = bits.per_word().max(1);
    let mut words = vec![0u32; bits.word_count()];
    for (position, index) in indices.iter().enumerate() {
        let shift = (position % per_word) as u32 * u32::from(bits.get());
        if let Some(word) = words.get_mut(position / per_word) {
            *word |= index << shift;
        }
    }
    PalettedStorage::from_parts(bits, words, palette).ok()
}

impl VanillaGenerator {
    fn build(&self, scratch: &mut Scratch, pos: ChunkPos) -> Result<Chunk, GenerateError> {
        let (chunk, quarts) = self.terrain_chunk(scratch, pos, Stage::Carvers)?;
        let height = OVERWORLD.height as usize;
        let air = self.palette.state(Block::Air);
        let failed = GenerateError::Failed("could not pack a section");
        let mut sections: Vec<SubChunk> = Vec::with_capacity(SECTION_COUNT);
        let mut biomes: Vec<PalettedStorage<BiomeId>> = Vec::with_capacity(SECTION_COUNT);
        let mut states = vec![air; VOLUME];
        let mut ids = vec![BiomeId(0); VOLUME];
        for section in 0..SECTION_COUNT {
            for local in LocalPos::all() {
                let (x, y, z) = (
                    usize::from(local.x()),
                    usize::from(local.y()),
                    usize::from(local.z()),
                );
                let level = section * 16 + y;
                let block = chunk
                    .blocks
                    .get((x * 16 + z) * height + level)
                    .copied()
                    .unwrap_or(Block::Air);
                if let Some(slot) = states.get_mut(local.index()) {
                    *slot = self.palette.state(block);
                }
                let quart = ((x >> 2) * 4 + (z >> 2)) * QUARTS_Y + (level >> 2);
                let biome = quarts.get(quart).copied().unwrap_or(Biome::Plains);
                if let Some(slot) = ids.get_mut(local.index()) {
                    *slot = bedrock_biome(biome);
                }
            }
            sections.push(SubChunk {
                blocks: pack(&states).ok_or(failed)?,
                liquid: None,
            });
            biomes.push(pack(&ids).ok_or(failed)?);
        }
        let sections: [SubChunk; SECTION_COUNT] = sections.try_into().map_err(|_| failed)?;
        let biomes: [PalettedStorage<BiomeId>; SECTION_COUNT] =
            biomes.try_into().map_err(|_| failed)?;
        Ok(Chunk::from_sections(pos, air, sections, biomes))
    }
}

impl Generator for VanillaGenerator {
    fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
        pipeline::alone(self, pos)
    }

    fn staged(&self) -> Option<&dyn Staged> {
        Some(self)
    }
}

pub fn all_bedrock_biomes() -> impl Iterator<Item = (Biome, BiomeId)> {
    BIOMES.into_iter().map(|b| (b, bedrock_biome(b)))
}
