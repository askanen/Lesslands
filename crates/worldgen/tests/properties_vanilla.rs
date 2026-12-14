#![forbid(unsafe_code)]

use std::sync::OnceLock;

use lesslands_types::ChunkPos;
use lesslands_world::{BlockStates, Chunk};
use lesslands_worldgen::density::{Evaluator, Grid, Instance, Precision};
use lesslands_worldgen::vanilla::{OVERWORLD, Overworld, ROUTER, VanillaGenerator};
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

fn name(chunk: &Chunk, x: u8, y: i32, z: u8) -> String {
    chunk
        .block(x, y, z)
        .and_then(|id| states().state(id))
        .map(|s| s.name.to_string())
        .unwrap_or_default()
}

#[test]
fn chunks_have_a_bedrock_floor_sea_water_and_biomes() {
    let generator = VanillaGenerator::new(states(), 12345).expect("generator");
    let chunk = generator
        .terrain_chunk(ChunkPos::new(-160, -160))
        .expect("chunk");
    for x in [0u8, 7, 15] {
        for z in [0u8, 9, 15] {
            assert_eq!(name(&chunk, x, OVERWORLD.min_y, z), "minecraft:bedrock");
            assert_eq!(
                name(&chunk, x, OVERWORLD.sea_level - 1, z),
                "minecraft:water"
            );
            assert_eq!(name(&chunk, x, OVERWORLD.sea_level, z), "minecraft:air");
            let top = chunk.highest_block(x, z).expect("top");
            assert_eq!(top, OVERWORLD.sea_level - 1);
        }
    }
    let ocean =
        lesslands_worldgen::vanilla::bedrock_biome(lesslands_worldgen::vanilla::Biome::Ocean);
    assert_eq!(chunk.biome(3, 60, 3), Some(ocean));
}

#[test]
fn spawn_is_on_land_above_sea_level() {
    let generator = VanillaGenerator::new(states(), 12345).expect("generator");
    let spawn = generator.spawn();
    assert!(spawn.y > OVERWORLD.sea_level, "{spawn:?}");
    assert_eq!(
        generator.surface(spawn.x, spawn.z).expect("surface"),
        Some(spawn.y - 1)
    );
    let chunk = generator
        .terrain_chunk(ChunkPos::new(spawn.x >> 4, spawn.z >> 4))
        .expect("chunk");
    let (x, z) = ((spawn.x & 15) as u8, (spawn.z & 15) as u8);
    assert_eq!(chunk.highest_block(x, z), Some(spawn.y - 1));
}

#[test]
fn one_thread_equals_many() {
    let generator = VanillaGenerator::new(states(), -4_172_144_997_902_289_642).expect("generator");
    let positions: Vec<ChunkPos> = (0..8)
        .map(|i| ChunkPos::new(i * 3 - 9, 40 - i * 5))
        .collect();
    let alone: Vec<Chunk> = positions
        .iter()
        .map(|p| generator.terrain_chunk(*p).expect("chunk"))
        .collect();
    let crowd: Vec<Chunk> = std::thread::scope(|scope| {
        let handles: Vec<_> = positions
            .iter()
            .rev()
            .map(|p| {
                let generator = &generator;
                let p = *p;
                scope.spawn(move || generator.terrain_chunk(p).expect("chunk"))
            })
            .collect();
        let mut out: Vec<Chunk> = handles
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect();
        out.reverse();
        out
    });
    assert!(alone == crowd);
}

fn density(instance: &Instance, origin: [i32; 2], size: [u32; 2]) -> Vec<f64> {
    let grid = Grid::new(
        [origin[0], OVERWORLD.min_y, origin[1]],
        [1, 1, 1],
        [size[0], OVERWORLD.height as u32, size[1]],
    )
    .expect("grid");
    let mut evaluator = Evaluator::new();
    evaluator.run(instance, &grid).expect("run");
    evaluator.output(0).expect("output").to_vec()
}

proptest! {
    #![proptest_config(config(4))]

    #[test]
    fn same_seed_same_chunk(seed in any::<i64>(), x in -RADIUS_CHUNKS..RADIUS_CHUNKS, z in -RADIUS_CHUNKS..RADIUS_CHUNKS) {
        let a = VanillaGenerator::new(states(), seed).expect("generator");
        let b = VanillaGenerator::new(states(), seed).expect("generator");
        let pos = ChunkPos::new(x, z);
        let first = a.terrain_chunk(pos).expect("chunk");
        prop_assert_eq!(first.pos(), pos);
        prop_assert!(first == b.terrain_chunk(pos).expect("chunk"));
        prop_assert!(first == a.terrain_chunk(pos).expect("chunk"));
    }

    #[test]
    fn seams_are_continuous_across_chunk_borders(seed in any::<i64>(), x in -100_000i32..100_000, z in -100_000i32..100_000, single in any::<bool>()) {
        let precision = if single { Precision::Single } else { Precision::Double };
        let overworld = Overworld::new().expect("graph");
        let instance = Instance::new(overworld.compile(&[ROUTER.final_density], precision).expect("compile"), seed);
        let height = OVERWORLD.height as usize;
        let wide = density(&instance, [x * 16, z * 16], [32, 32]);
        for (dx, dz) in [(0usize, 0usize), (1, 0), (0, 1), (1, 1)] {
            let own = density(&instance, [(x + dx as i32) * 16, (z + dz as i32) * 16], [16, 16]);
            for lx in 0..16 {
                for lz in 0..16 {
                    let a = &own[(lx * 16 + lz) * height..(lx * 16 + lz + 1) * height];
                    let wx = dx * 16 + lx;
                    let wz = dz * 16 + lz;
                    let b = &wide[(wx * 32 + wz) * height..(wx * 32 + wz + 1) * height];
                    prop_assert!(a.iter().zip(b).all(|(p, q)| p.to_bits() == q.to_bits()));
                }
            }
        }
    }
}

#[test]
fn a_reseeded_generator_equals_a_new_one() {
    let template = VanillaGenerator::new(states(), 1).expect("generator");
    let fresh = VanillaGenerator::new(states(), 8_675_309).expect("generator");
    let pos = ChunkPos::new(-17, 33);
    assert!(
        template
            .reseeded(8_675_309)
            .terrain_chunk(pos)
            .expect("chunk")
            == fresh.terrain_chunk(pos).expect("chunk")
    );
}
