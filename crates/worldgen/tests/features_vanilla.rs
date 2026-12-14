#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use lesslands_types::ChunkPos;
use lesslands_world::BlockStates;
use lesslands_world::chunk::{MAX_Y, MIN_Y};
use lesslands_worldgen::Generator;
use lesslands_worldgen::vanilla::VanillaGenerator;

const ALLOWED: [&str; 33] = [
    "minecraft:air",
    "minecraft:andesite",
    "minecraft:bedrock",
    "minecraft:clay",
    "minecraft:coal_ore",
    "minecraft:copper_ore",
    "minecraft:deepslate_coal_ore",
    "minecraft:deepslate_copper_ore",
    "minecraft:deepslate_diamond_ore",
    "minecraft:deepslate_emerald_ore",
    "minecraft:deepslate_gold_ore",
    "minecraft:deepslate_iron_ore",
    "minecraft:deepslate_lapis_ore",
    "minecraft:deepslate_redstone_ore",
    "minecraft:diamond_ore",
    "minecraft:diorite",
    "minecraft:dirt",
    "minecraft:emerald_ore",
    "minecraft:gold_ore",
    "minecraft:granite",
    "minecraft:gravel",
    "minecraft:ice",
    "minecraft:infested_deepslate",
    "minecraft:infested_stone",
    "minecraft:iron_ore",
    "minecraft:lapis_ore",
    "minecraft:redstone_ore",
    "minecraft:sand",
    "minecraft:sandstone",
    "minecraft:snow_layer",
    "minecraft:tuff",
    "minecraft:brown_mushroom",
    "minecraft:red_mushroom",
];

#[test]
fn a_decorated_vanilla_chunk_keeps_its_terrain_and_gains_ores() {
    let states = BlockStates::vanilla().expect("states");
    let generator = VanillaGenerator::new(&states, 12345).expect("generator");
    let spawn = generator.spawn();
    let pos = ChunkPos::new(spawn.x >> 4, spawn.z >> 4);
    let terrain = generator.terrain_chunk(pos).expect("terrain");
    let chunk = generator.generate(pos).expect("chunk");
    assert_eq!(chunk.pos(), pos);
    let mut changed: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    for y in MIN_Y..=MAX_Y {
        for x in 0..16 {
            for z in 0..16 {
                let after = chunk.block(x, y, z).expect("block");
                let state = states.state(after).expect("valid state");
                *found.entry(state.name.to_string()).or_insert(0) += 1;
                let before = terrain.block(x, y, z).expect("block");
                if before != after {
                    let from = states.state(before).expect("valid state");
                    *changed
                        .entry((from.name.to_string(), state.name.to_string()))
                        .or_insert(0) += 1;
                }
                if y == MIN_Y {
                    assert_eq!(&*state.name, "minecraft:bedrock");
                }
            }
        }
    }
    for (from, to) in changed.keys() {
        assert!(
            from == "minecraft:stone" || from == "minecraft:air" || from == "minecraft:water",
            "{from} -> {to}"
        );
        assert!(ALLOWED.contains(&to.as_str()), "{from} -> {to}");
    }
    for ore in ["minecraft:coal_ore", "minecraft:iron_ore"] {
        assert!(found.get(ore).copied().unwrap_or(0) > 0, "{ore}: {found:?}");
    }
    for x in 0..16u8 {
        for z in 0..16u8 {
            for y in MIN_Y..=MAX_Y {
                assert_eq!(chunk.biome(x, y, z), terrain.biome(x, y, z));
            }
        }
    }
}
