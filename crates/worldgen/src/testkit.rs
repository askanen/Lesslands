use std::sync::OnceLock;

use lesslands_types::ChunkPos;
use lesslands_world::chunk::MIN_Y;
use lesslands_world::{BiomeId, BlockStates, Chunk, FlatGenerator, StateId};

use crate::generator::{GenerateError, Generator};

pub type TestResult = Result<(), Box<dyn std::error::Error>>;

pub struct Patterned {
    flat: FlatGenerator,
    marks: Vec<StateId>,
}

fn mix(pos: ChunkPos) -> u64 {
    let mut z = (u64::from(pos.x as u32) << 32 | u64::from(pos.z as u32))
        .wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Patterned {
    fn build() -> Option<Self> {
        let states = BlockStates::vanilla().ok()?;
        let flat = FlatGenerator::vanilla(&states).ok()?;
        let marks = [
            "minecraft:stone",
            "minecraft:glass",
            "minecraft:oak_planks",
            "minecraft:gold_block",
        ]
        .iter()
        .filter_map(|n| states.default_state(n))
        .collect::<Vec<_>>();
        (marks.len() == 4).then_some(Self { flat, marks })
    }
}

pub fn patterned() -> Option<&'static Patterned> {
    static CELL: OnceLock<Option<Patterned>> = OnceLock::new();
    CELL.get_or_init(Patterned::build).as_ref()
}

pub fn flat() -> Option<&'static FlatGenerator> {
    patterned().map(|p| &p.flat)
}

pub fn chunk(pos: ChunkPos) -> Option<Chunk> {
    flat().map(|f| f.generate(pos))
}

impl Generator for Patterned {
    fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
        let mut chunk = self.flat.generate(pos);
        let h = mix(pos);
        let x = (h & 15) as u8;
        let z = ((h >> 4) & 15) as u8;
        let y = MIN_Y + 4 + ((h >> 8) % 300) as i32;
        let mark = self
            .marks
            .get(((h >> 20) % 4) as usize)
            .copied()
            .ok_or(GenerateError::Failed("no marks"))?;
        chunk
            .set_block(x, y, z, mark)
            .map_err(|_| GenerateError::Failed("mark"))?;
        chunk
            .set_biome(z, y, x, BiomeId((h >> 32) as u16 % 90))
            .map_err(|_| GenerateError::Failed("biome"))?;
        Ok(chunk)
    }
}

pub fn states() -> Option<&'static BlockStates> {
    static CELL: OnceLock<Option<BlockStates>> = OnceLock::new();
    CELL.get_or_init(|| BlockStates::vanilla().ok()).as_ref()
}

pub fn spill() -> Option<&'static crate::check::Spill> {
    static CELL: OnceLock<Option<crate::check::Spill>> = OnceLock::new();
    CELL.get_or_init(|| states().and_then(crate::check::Spill::new))
        .as_ref()
}
