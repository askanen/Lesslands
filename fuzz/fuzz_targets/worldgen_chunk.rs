#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use lesslands_types::ChunkPos;
use lesslands_world::{BlockStates, Chunk};
use lesslands_worldgen::Generator;
use lesslands_worldgen::density::Precision;
use lesslands_worldgen::vanilla::biomes::BIOMES;
use lesslands_worldgen::vanilla::features::hills::Hills;
use lesslands_worldgen::vanilla::{OVERWORLD, VanillaGenerator};

const RADIUS_CHUNKS: i32 = 30_000_000 / 16;

fn states() -> &'static BlockStates {
    static CELL: OnceLock<BlockStates> = OnceLock::new();
    CELL.get_or_init(|| BlockStates::vanilla().expect("block states"))
}

fn template(precision: Precision) -> &'static VanillaGenerator {
    static DOUBLE: OnceLock<VanillaGenerator> = OnceLock::new();
    static SINGLE: OnceLock<VanillaGenerator> = OnceLock::new();
    let cell = match precision {
        Precision::Double => &DOUBLE,
        Precision::Single => &SINGLE,
    };
    cell.get_or_init(|| VanillaGenerator::with_precision(states(), 0, precision).expect("generator"))
}

fn hills() -> &'static Hills {
    static CELL: OnceLock<Hills> = OnceLock::new();
    CELL.get_or_init(|| Hills::new(0, None).expect("hills"))
}

fn word<const N: usize>(data: &[u8], at: usize) -> [u8; N] {
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = data.get(at + i).copied().unwrap_or(0);
    }
    out
}

fuzz_target!(|data: &[u8]| {
    let seed = i64::from_le_bytes(word::<8>(data, 0));
    let x = i32::from_le_bytes(word::<4>(data, 8)) % RADIUS_CHUNKS;
    let z = i32::from_le_bytes(word::<4>(data, 12)) % RADIUS_CHUNKS;
    let precision = if data.get(16).is_some_and(|b| b & 1 == 1) {
        Precision::Double
    } else {
        Precision::Single
    };
    let pos = ChunkPos::new(x, z);
    let chunk: Chunk = match data.get(17) {
        Some(mode) if mode & 1 == 1 => {
            let only = data.get(18).and_then(|b| BIOMES.get(usize::from(*b))).copied();
            hills().reseeded(seed, only).generate(pos).expect("decorated hills chunk")
        }
        _ => template(precision).reseeded(seed).generate(pos).expect("chunk"),
    };
    assert_eq!(chunk.pos(), pos);
    for section in chunk.sections() {
        for state in section.blocks.palette() {
            assert!(states().state(*state).is_some());
        }
    }
    for (x, z) in [(0u8, 0u8), (15, 15), (7, 3)] {
        let floor = chunk.block(x, OVERWORLD.min_y, z).expect("floor");
        assert_ne!(floor, states().air());
        assert!(chunk.biome(x, OVERWORLD.min_y, z).is_some());
    }
});
