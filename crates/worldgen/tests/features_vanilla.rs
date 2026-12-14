#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use lesslands_types::ChunkPos;
use lesslands_world::chunk::{MAX_Y, MIN_Y};
use lesslands_world::{BlockStates, PropertyValue};
use lesslands_worldgen::Generator;
use lesslands_worldgen::vanilla::VanillaGenerator;

#[test]
fn a_decorated_vanilla_chunk_keeps_its_terrain_and_gains_ores() {
    let states = BlockStates::vanilla().expect("states");
    let generator = VanillaGenerator::new(&states, 12345).expect("generator");
    let spawn = generator.spawn();
    let pos = ChunkPos::new(spawn.x >> 4, spawn.z >> 4);
    let terrain = generator.undecorated(pos).expect("terrain");
    let chunk = generator.generate(pos).expect("chunk");
    assert_eq!(chunk.pos(), pos);
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    let mut changed = 0usize;
    for y in MIN_Y..=MAX_Y {
        for x in 0..16 {
            for z in 0..16 {
                let after = chunk.block(x, y, z).expect("block");
                let state = states.state(after).expect("valid state");
                let name = state.name.trim_start_matches("minecraft:").to_string();
                let before = terrain.block(x, y, z).expect("block");
                if before != after {
                    changed += 1;
                    let from = states.state(before).expect("valid state");
                    assert_ne!(&*from.name, "minecraft:bedrock", "bedrock -> {name}");
                }
                if name.ends_with("leaves") {
                    assert!(
                        state
                            .properties
                            .iter()
                            .any(|(k, v)| &**k == "persistent_bit" && *v == PropertyValue::Byte(0)),
                        "{name} at {x} {y} {z}"
                    );
                }
                *found.entry(name).or_insert(0) += 1;
            }
        }
    }
    assert!(changed > 0 && changed < 16 * 16 * 384 / 10, "{changed}");
    let count = |pred: &dyn Fn(&str) -> bool| -> usize {
        found.iter().filter(|(n, _)| pred(n)).map(|(_, c)| *c).sum()
    };
    assert!(
        count(&|n| n.ends_with("_ore") && !n.starts_with("deepslate_")) > 0,
        "{found:?}"
    );
    assert!(
        count(&|n| n.starts_with("deepslate_") && n.ends_with("_ore")) > 0,
        "{found:?}"
    );
    for x in 0..16u8 {
        for z in 0..16u8 {
            for y in MIN_Y..=MAX_Y {
                assert_eq!(chunk.biome(x, y, z), terrain.biome(x, y, z));
            }
        }
    }
}
