use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use lesslands_types::ChunkPos;
use lesslands_world::chunk::{MAX_Y, MIN_Y};
use lesslands_world::{Chunk, PropertyValue};

use super::hills::Hills;
use super::*;
use crate::decorate::{Area, Snapshot, View, WINDOW, window};
use crate::pipeline::{self, Staged};
use crate::testkit::TestResult;
use crate::vanilla::Biome;

fn area(hills: &Hills, center: ChunkPos) -> Result<Area, GenerateFailure> {
    let snapshots: Vec<Arc<Snapshot>> = window(center)
        .into_iter()
        .map(|p| hills.terrain(p).map(Arc::new))
        .collect::<Result<_, _>>()
        .map_err(|_| GenerateFailure)?;
    snapshots.try_into().map_err(|_| GenerateFailure)
}

#[derive(Debug)]
struct GenerateFailure;

impl std::fmt::Display for GenerateFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("generation failed")
    }
}

impl std::error::Error for GenerateFailure {}

fn names(hills: &Hills, chunk: &Chunk) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for y in MIN_Y..=MAX_Y {
        for x in 0..16 {
            for z in 0..16 {
                if let Some(state) = chunk.block(x, y, z).and_then(|s| hills.states.state(s)) {
                    *out.entry(state.name.to_string()).or_insert(0) += 1;
                }
            }
        }
    }
    out
}

fn count(names: &BTreeMap<String, usize>, suffix: &str) -> usize {
    names
        .iter()
        .filter(|(n, _)| n.ends_with(suffix))
        .map(|(_, c)| *c)
        .sum()
}

#[test]
fn every_block_resolves_to_a_bedrock_state() -> TestResult {
    let hills = Hills::shared().ok_or("no hills")?;
    let features = &hills.features;
    assert_eq!(features.blocks.len(), BLOCKS.len());
    for ((java, bedrock, _), resolved) in BLOCKS.iter().zip(&features.blocks) {
        let state = hills.states.state(resolved.state).ok_or("state")?;
        assert_eq!(&*state.name, *bedrock, "{java}");
        let prop = |key: &str| {
            state
                .properties
                .iter()
                .find(|(k, _)| &**k == key)
                .map(|(_, v)| v.clone())
        };
        if java.ends_with("_leaves") {
            assert_eq!(
                prop("persistent_bit"),
                Some(PropertyValue::Byte(0)),
                "{java}"
            );
        }
        if java.ends_with("_log") {
            assert_eq!(prop("pillar_axis"), Some(PropertyValue::String("y".into())));
            assert!(resolved.axes.is_some(), "{java}");
        }
        if prop("upper_block_bit").is_some() {
            assert_eq!(prop("upper_block_bit"), Some(PropertyValue::Byte(0)));
            assert!(resolved.upper.is_some(), "{java}");
        }
    }
    Ok(())
}

#[test]
fn biome_lists_follow_the_global_step_order() {
    for (biome, steps) in BIOME_STEPS.iter().enumerate() {
        for (step, list) in steps.iter().enumerate() {
            let order = ORDER.get(step).copied().unwrap_or(&[]);
            let positions: Vec<usize> = list
                .iter()
                .map(|p| order.iter().position(|o| o == p).unwrap_or(usize::MAX))
                .collect();
            assert!(
                positions.iter().all(|p| *p != usize::MAX),
                "biome {biome} step {step}"
            );
            assert!(
                positions.windows(2).all(|w| matches!(w, [a, b] if a < b)),
                "biome {biome} step {step}"
            );
        }
    }
    assert_eq!(BIOME_STEPS.len(), crate::vanilla::biomes::BIOMES.len());
}

#[test]
fn supported_features_cover_the_survival_basics() -> TestResult {
    let hills = Hills::shared().ok_or("no hills")?;
    let supported: HashSet<&str> = hills.features.supported().collect();
    for name in [
        "minecraft:ore_coal_upper",
        "minecraft:ore_iron_middle",
        "minecraft:ore_copper",
        "minecraft:ore_gold",
        "minecraft:ore_redstone",
        "minecraft:ore_lapis",
        "minecraft:ore_diamond",
        "minecraft:ore_emerald",
        "minecraft:trees_plains",
        "minecraft:trees_birch",
        "minecraft:trees_taiga",
        "minecraft:trees_savanna",
        "minecraft:trees_jungle",
        "minecraft:patch_grass_plain",
        "minecraft:flower_default",
        "minecraft:patch_sugar_cane",
        "minecraft:patch_pumpkin",
        "minecraft:disk_sand",
        "minecraft:disk_clay",
        "minecraft:disk_gravel",
        "minecraft:freeze_top_layer",
    ] {
        assert!(supported.contains(name), "{name}");
    }
    Ok(())
}

#[test]
fn decoration_is_deterministic_and_stays_in_its_window() -> TestResult {
    let hills = Hills::shared().ok_or("no hills")?;
    for center in [
        ChunkPos::new(0, 0),
        ChunkPos::new(-7, 3),
        ChunkPos::new(40, -41),
    ] {
        let area = area(hills, center)?;
        let first = hills.decorate(center, &area)?;
        let second = hills.decorate(center, &area)?;
        assert_eq!(first, second);
        assert!(!first.is_empty());
        let targets: Vec<ChunkPos> = first.targets().map(|(p, _)| p).collect();
        assert_eq!(targets, window(center).to_vec());
        for (_, writes) in first.targets() {
            for write in writes {
                assert!(write.x < 16 && write.z < 16);
                assert!((MIN_Y..=MAX_Y).contains(&i32::from(write.y)));
                assert!(hills.states.state(write.state).is_some());
                assert!(usize::from(write.step) < STEPS);
            }
        }
        assert_eq!(WINDOW, targets.len());
    }
    Ok(())
}

#[test]
fn decorated_hills_grow_trees_plants_ores_and_snow() -> TestResult {
    let mut totals: BTreeMap<String, usize> = BTreeMap::new();
    for (biome, seed) in [
        (Biome::Forest, 1),
        (Biome::SnowyTaiga, 2),
        (Biome::Plains, 3),
        (Biome::Jungle, 4),
        (Biome::Savanna, 5),
    ] {
        let hills = Hills::new(seed, Some(biome)).ok_or("no hills")?;
        let mut found = BTreeMap::new();
        for x in 1..4 {
            let chunk = pipeline::alone(&hills, ChunkPos::new(x, 5))?;
            for (name, n) in names(&hills, &chunk) {
                *found.entry(name).or_insert(0) += n;
            }
        }
        match biome {
            Biome::Forest => {
                assert!(count(&found, "_log") > 4, "{found:?}");
                assert!(count(&found, "_leaves") > 20, "{found:?}");
            }
            Biome::SnowyTaiga => {
                assert!(count(&found, "snow_layer") > 50, "{found:?}");
                assert!(count(&found, "spruce_log") > 0, "{found:?}");
            }
            _ => {}
        }
        for (name, n) in found {
            *totals.entry(name).or_insert(0) += n;
        }
    }
    for wanted in [
        "minecraft:coal_ore",
        "minecraft:iron_ore",
        "minecraft:copper_ore",
        "minecraft:short_grass",
        "minecraft:oak_log",
        "minecraft:spruce_log",
        "minecraft:jungle_log",
        "minecraft:acacia_log",
        "minecraft:granite",
        "minecraft:gravel",
    ] {
        assert!(
            totals.get(wanted).copied().unwrap_or(0) > 0,
            "{wanted}: {totals:?}"
        );
    }
    Ok(())
}

#[test]
fn heightmap_placement_reads_the_view() -> TestResult {
    let hills = Hills::new(7, Some(Biome::Plains)).ok_or("no hills")?;
    let center = ChunkPos::new(0, 0);
    let area = area(&hills, center)?;
    let mut view = View::new(&area, hills.features.traits());
    let h = hills.height(5, 5);
    let expected = if h >= super::hills::SEA {
        h + 1
    } else {
        super::hills::SEA + 1
    };
    assert_eq!(view.height(Heightmap::WorldSurface, 5, 5), Some(expected));
    assert_eq!(view.height(Heightmap::OceanFloor, 5, 5), Some(h + 1));
    Ok(())
}

#[test]
fn population_seeds_depend_on_seed_and_position() {
    let a = place::population_seed(1, 0, 0);
    assert_ne!(a, place::population_seed(2, 0, 0));
    assert_ne!(a, place::population_seed(1, 16, 0));
    assert_eq!(a, place::population_seed(1, 0, 0));
}

use crate::decorate::Heightmap;
