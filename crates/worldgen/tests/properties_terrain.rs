#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::sync::OnceLock;

use lesslands_types::ChunkPos;
use lesslands_world::BlockStates;
use lesslands_worldgen::Generator;
use lesslands_worldgen::terrain::{BLOCKS, Block, Palette, Stage, TerrainChunk};
use lesslands_worldgen::vanilla::{OVERWORLD, VanillaGenerator};
use proptest::prelude::*;
use proptest::test_runner::Config;

const RADIUS_CHUNKS: i32 = 30_000_000 / 16;

fn states() -> &'static BlockStates {
    static CELL: OnceLock<BlockStates> = OnceLock::new();
    CELL.get_or_init(|| BlockStates::vanilla().expect("block states"))
}

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

fn count(chunk: &TerrainChunk, low: i32, high: i32, wanted: impl Fn(Block) -> bool) -> usize {
    let mut n = 0;
    for lx in 0..16 {
        for lz in 0..16 {
            for y in low..high {
                if wanted(chunk.block(lx, y, lz)) {
                    n += 1;
                }
            }
        }
    }
    n
}

#[test]
fn every_generator_block_has_its_own_state() {
    let palette = Palette::resolve(states()).expect("palette");
    let mut seen = BTreeSet::new();
    for block in BLOCKS {
        let id = palette.state(*block);
        let state = states().state(id).expect("known state");
        assert_eq!(&*state.name, block.bedrock_name(), "{block:?}");
        assert!(seen.insert(id), "{block:?} shares a state");
    }
}

#[test]
fn terrain_layers_follow_the_rules() {
    let generator = VanillaGenerator::new(states(), 12345).expect("generator");
    let mut veins = 0;
    let mut lava = 0;
    for pos in [
        ChunkPos::new(0, 0),
        ChunkPos::new(-37, 12),
        ChunkPos::new(64, -80),
        ChunkPos::new(7, 7),
        ChunkPos::new(-160, -160),
        ChunkPos::new(150, 3),
    ] {
        let chunk = generator.terrain(pos, Stage::Carvers).expect("terrain");
        let min = OVERWORLD.min_y;
        assert_eq!(count(&chunk, min, min + 2, |b| b != Block::Bedrock), 0);
        assert_eq!(count(&chunk, min + 5, 320, |b| b == Block::Bedrock), 0);
        assert_eq!(count(&chunk, 8, 320, |b| b == Block::Deepslate), 0);
        assert!(count(&chunk, min, 0, |b| b == Block::Stone) < 64);
        assert_eq!(count(&chunk, -9, 320, |b| b == Block::Lava), 0);
        veins += count(&chunk, min, 50, |b| {
            matches!(
                b,
                Block::CopperOre
                    | Block::DeepslateIronOre
                    | Block::RawCopperBlock
                    | Block::RawIronBlock
                    | Block::Granite
                    | Block::Tuff
            )
        });
        lava += count(&chunk, min, -54, |b| b == Block::Lava);
        let carved = chunk.carved.count();
        assert!(carved <= 16 * 16 * 384);
    }
    assert!(veins > 0 || lava > 0, "{veins} {lava}");
}

#[test]
fn terrain_is_the_same_on_one_thread_and_many() {
    let generator = VanillaGenerator::new(states(), 8_675_309).expect("generator");
    let positions: Vec<ChunkPos> = (0..8)
        .map(|i| ChunkPos::new(i * 5 - 20, 13 - i * 3))
        .collect();
    let alone: Vec<TerrainChunk> = positions
        .iter()
        .map(|p| generator.terrain(*p, Stage::Carvers).expect("terrain"))
        .collect();
    let crowd: Vec<TerrainChunk> = std::thread::scope(|scope| {
        let handles: Vec<_> = positions
            .iter()
            .rev()
            .map(|p| {
                let generator = &generator;
                let p = *p;
                scope.spawn(move || generator.terrain(p, Stage::Carvers).expect("terrain"))
            })
            .collect();
        let mut out: Vec<TerrainChunk> = handles
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect();
        out.reverse();
        out
    });
    assert!(alone == crowd);
}

proptest! {
    #![proptest_config(config(4))]

    #[test]
    fn every_written_state_is_known(seed in any::<i64>(), x in -RADIUS_CHUNKS..RADIUS_CHUNKS, z in -RADIUS_CHUNKS..RADIUS_CHUNKS) {
        let generator = VanillaGenerator::new(states(), seed).expect("generator");
        let chunk = generator.generate(ChunkPos::new(x, z)).expect("chunk");
        let palette = Palette::resolve(states()).expect("palette");
        let allowed: BTreeSet<_> = BLOCKS.iter().map(|b| palette.state(*b)).collect();
        for lx in 0..16u8 {
            for lz in 0..16u8 {
                for y in OVERWORLD.min_y..OVERWORLD.min_y + OVERWORLD.height {
                    let id = chunk.block(lx, y, lz);
                    prop_assert!(id.is_some_and(|id| allowed.contains(&id) && states().state(id).is_some()));
                }
            }
        }
    }

    #[test]
    fn terrain_is_deterministic(seed in any::<i64>(), x in -RADIUS_CHUNKS..RADIUS_CHUNKS, z in -RADIUS_CHUNKS..RADIUS_CHUNKS) {
        let a = VanillaGenerator::new(states(), seed).expect("generator");
        let b = VanillaGenerator::new(states(), 1).expect("generator").reseeded(seed);
        let pos = ChunkPos::new(x, z);
        let first = a.terrain(pos, Stage::Carvers).expect("terrain");
        prop_assert!(first == b.terrain(pos, Stage::Carvers).expect("terrain"));
        prop_assert!(first == a.terrain(pos, Stage::Carvers).expect("terrain"));
    }
}
