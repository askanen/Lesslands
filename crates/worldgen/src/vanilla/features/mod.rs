pub mod data;
mod freeze;
#[cfg(any(test, feature = "fuzzing"))]
pub mod hills;
pub(crate) mod place;
mod stage;
mod trees;

use lesslands_world::{BiomeId, BlockStates, PropertyValue, StateId};

use super::biomes::BIOMES;
use super::generator::{VanillaError, bedrock_biome};
use crate::decorate::{Classes, Traits};
use crate::noise::{FbmNoise, FbmParams, Normalize};
use crate::rng::Xoroshiro;
use crate::vanilla::placement::{Block, IntProvider, Modifier, Predicate, Prop, Survive, Tag};

pub use data::{BIOME_STEPS, BLOCKS, CLIMATE, ORDER, PLACED, TAGS};

pub const SOURCE: &str = data::SOURCE;
pub const STEPS: usize = 11;
pub const MAX_DEPTH: u8 = 6;
pub const MAX_POSITIONS: usize = 4096;
pub const TREE_RULE: u8 = 0;
pub const BIOME_INFO_SEED: i64 = 2345;
pub const TEMPERATURE_SEED: i64 = 1234;
pub const FROZEN_SEED: i64 = 3456;

pub type BlockEntry = (
    &'static str,
    &'static str,
    Option<&'static [(&'static str, Prop)]>,
);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Climate {
    pub temperature: f32,
    pub frozen: bool,
    pub precipitation: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseDef {
    pub amplitude: f64,
    pub octave: i32,
    pub octaves: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub name: &'static str,
    pub feature: Feature,
    pub modifiers: &'static [Modifier],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Feature {
    Ore {
        size: i32,
        discard: f32,
        targets: &'static [(RuleTest, Block)],
    },
    Disk {
        provider: StateProvider,
        target: Predicate,
        radius: IntProvider,
        half_height: i32,
    },
    SimpleBlock(StateProvider),
    BlockColumn {
        layers: &'static [(IntProvider, StateProvider)],
        up: bool,
        allowed: Predicate,
        tip: bool,
    },
    Tree(&'static Tree),
    RandomSelector {
        entries: &'static [(f32, u16)],
        default: u16,
    },
    SimpleRandom(&'static [u16]),
    RandomBoolean(u16, u16),
    FreezeTopLayer,
    Unsupported(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleTest {
    Always,
    Tag(Tag),
    Height(i32, i32),
    All(&'static [RuleTest]),
    Any(&'static [RuleTest]),
    Not(&'static RuleTest),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StateProvider {
    Simple(Block),
    Weighted(&'static [(Block, u32)]),
    NoiseThreshold {
        seed: i64,
        noise: NoiseDef,
        scale: f32,
        threshold: f32,
        high_chance: f32,
        default: Block,
        low: &'static [Block],
        high: &'static [Block],
    },
    Noise {
        seed: i64,
        noise: NoiseDef,
        scale: f32,
        states: &'static [Block],
    },
    DualNoise {
        seed: i64,
        noise: NoiseDef,
        scale: f32,
        slow: NoiseDef,
        slow_scale: f32,
        variety: (i32, i32),
        states: &'static [Block],
    },
    RuleBased {
        rules: &'static [(Predicate, StateProvider)],
        fallback: Option<&'static StateProvider>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tree {
    pub trunk: Trunk,
    pub foliage: Foliage,
    pub size: FeatureSize,
    pub log: StateProvider,
    pub leaves: StateProvider,
    pub below: StateProvider,
    pub podzol: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trunk {
    pub kind: TrunkKind,
    pub base: i32,
    pub a: i32,
    pub b: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrunkKind {
    Straight,
    Forking,
    DarkOak,
    Fancy,
    Giant,
    MegaJungle,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Foliage {
    Blob {
        radius: IntProvider,
        offset: IntProvider,
        height: i32,
    },
    Bush {
        radius: IntProvider,
        offset: IntProvider,
        height: i32,
    },
    Fancy {
        radius: IntProvider,
        offset: IntProvider,
        height: i32,
    },
    Spruce {
        radius: IntProvider,
        offset: IntProvider,
        trunk_height: IntProvider,
    },
    Pine {
        radius: IntProvider,
        offset: IntProvider,
        height: IntProvider,
    },
    Acacia {
        radius: IntProvider,
        offset: IntProvider,
    },
    DarkOak {
        radius: IntProvider,
        offset: IntProvider,
    },
    MegaPine {
        radius: IntProvider,
        offset: IntProvider,
        crown: IntProvider,
    },
    Jungle {
        radius: IntProvider,
        offset: IntProvider,
        height: i32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureSize {
    Two {
        limit: i32,
        lower: i32,
        upper: i32,
        clipped: Option<i32>,
    },
    Three {
        limit: i32,
        upper_limit: i32,
        lower: i32,
        middle: i32,
        upper: i32,
        clipped: Option<i32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Resolved {
    state: StateId,
    upper: Option<StateId>,
    axes: Option<[StateId; 3]>,
    survive: Survive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Special {
    air: StateId,
    water: StateId,
    ice: StateId,
    snow: StateId,
    podzol: StateId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Masks {
    air: u64,
    leaves: u64,
    logs: u64,
    tree: u64,
    motion: u64,
    water: u64,
    lava: u64,
    replaceable: u64,
}

#[derive(Debug)]
struct NoiseSlot {
    seed: i64,
    def: NoiseDef,
    noise: FbmNoise,
}

#[derive(Debug)]
pub struct Features {
    blocks: Vec<Resolved>,
    traits: Traits,
    masks: Masks,
    special: Special,
    biomes: Vec<Option<u8>>,
    present: Vec<[u64; 4]>,
    noises: Vec<NoiseSlot>,
    info: FbmNoise,
    temperature: FbmNoise,
    frozen: FbmNoise,
}

fn property(prop: Prop) -> PropertyValue {
    match prop {
        Prop::Byte(b) => PropertyValue::Byte(b),
        Prop::Int(i) => PropertyValue::Int(i),
        Prop::Str(s) => PropertyValue::String(s.into()),
    }
}

fn with_property(
    states: &BlockStates,
    state: StateId,
    key: &str,
    value: PropertyValue,
) -> Option<StateId> {
    let current = states.state(state)?;
    let props: Vec<(&str, PropertyValue)> = current
        .properties
        .iter()
        .map(|(k, v)| {
            if &**k == key {
                (&**k, value.clone())
            } else {
                (&**k, v.clone())
            }
        })
        .collect();
    states.find(&current.name, &props)
}

fn resolve(
    states: &BlockStates,
    bedrock: &'static str,
    props: Option<&[(&str, Prop)]>,
) -> Result<StateId, VanillaError> {
    let base = states
        .default_state(bedrock)
        .ok_or(VanillaError::MissingBlock(bedrock))?;
    let Some(props) = props else {
        return Ok(base);
    };
    let wanted: Vec<(&str, PropertyValue)> =
        props.iter().map(|(k, p)| (*k, property(*p))).collect();
    if let Some(found) = states.find(bedrock, &wanted) {
        return Ok(found);
    }
    let mut state = base;
    for (key, value) in wanted {
        state =
            with_property(states, state, key, value).ok_or(VanillaError::MissingBlock(bedrock))?;
    }
    Ok(state)
}

fn survival(name: &str, bits: u64, masks: &Masks) -> Survive {
    match name {
        "minecraft:reeds" => Survive::SugarCane,
        "minecraft:cactus" => Survive::Cactus,
        "minecraft:waterlily" => Survive::LilyPad,
        "minecraft:deadbush" | "minecraft:short_dry_grass" | "minecraft:tall_dry_grass" => {
            Survive::DryVegetation
        }
        "minecraft:brown_mushroom" | "minecraft:red_mushroom" => Survive::Mushroom,
        "minecraft:cactus_flower" => Survive::Always,
        _ if bits & masks.motion != 0 => Survive::Always,
        _ => Survive::Vegetation,
    }
}

fn mask(tags: &[Tag]) -> u64 {
    tags.iter().fold(0, |acc, t| acc | t.mask())
}

fn fbm(seed: i64, amplitude: f64, octave: i32, octaves: usize) -> Result<FbmNoise, VanillaError> {
    let params = FbmParams::new(amplitude, octave, octaves, Normalize::Enabled, Vec::new())
        .map_err(|_| VanillaError::Feature("noise parameters"))?;
    Ok(FbmNoise::new(&mut Xoroshiro::from_seed(seed), &params))
}

fn collect_noises(provider: &StateProvider, out: &mut Vec<(i64, NoiseDef)>, depth: u8) {
    match *provider {
        StateProvider::NoiseThreshold { seed, noise, .. }
        | StateProvider::Noise { seed, noise, .. } => {
            out.push((seed, noise));
        }
        StateProvider::DualNoise {
            seed, noise, slow, ..
        } => {
            out.push((seed, noise));
            out.push((seed, slow));
        }
        StateProvider::RuleBased { rules, fallback } if depth < MAX_DEPTH => {
            for (_, inner) in rules {
                collect_noises(inner, out, depth + 1);
            }
            if let Some(inner) = fallback {
                collect_noises(inner, out, depth + 1);
            }
        }
        _ => {}
    }
}

impl Features {
    pub fn new(states: &BlockStates) -> Result<Self, VanillaError> {
        let traits = Traits::new(states, &TAGS);
        let masks = Masks {
            air: data::AIR.mask(),
            leaves: data::LEAVES.mask(),
            logs: data::LOGS.mask(),
            tree: mask(&[data::AIR, data::LEAVES, data::REPLACEABLE_BY_TREES]),
            motion: data::BLOCKS_MOTION.mask(),
            water: mask(&[data::WATER, data::FLOWING_WATER]),
            lava: data::LAVA.mask(),
            replaceable: data::REPLACEABLE.mask(),
        };
        let traits = traits
            .with_classes(Classes {
                air: masks.air,
                motion: masks.motion,
                fluid: masks.water | masks.lava,
                leaves: masks.leaves,
                protected: data::FEATURES_CANNOT_REPLACE.mask(),
            })
            .with_rules(vec![masks.tree]);
        let mut blocks = Vec::with_capacity(BLOCKS.len());
        for (_, bedrock, props) in &BLOCKS {
            let state = resolve(states, bedrock, *props)?;
            let has = |key: &str| {
                states
                    .state(state)
                    .is_some_and(|s| s.properties.iter().any(|(k, _)| &**k == key))
            };
            let upper = if has("upper_block_bit") {
                with_property(states, state, "upper_block_bit", PropertyValue::Byte(1))
            } else {
                None
            };
            let axes = if has("pillar_axis") {
                let axis = |a: &str| {
                    with_property(
                        states,
                        state,
                        "pillar_axis",
                        PropertyValue::String(a.into()),
                    )
                };
                match (axis("x"), axis("y"), axis("z")) {
                    (Some(x), Some(y), Some(z)) => Some([x, y, z]),
                    _ => None,
                }
            } else {
                None
            };
            let survive = if upper.is_some() {
                Survive::TallVegetation
            } else {
                survival(bedrock, traits.of(state), &masks)
            };
            blocks.push(Resolved {
                state,
                upper,
                axes,
                survive,
            });
        }
        let find = |name: &'static str, props: &[(&str, PropertyValue)]| {
            states
                .find(name, props)
                .ok_or(VanillaError::MissingBlock(name))
        };
        let special = Special {
            air: states.air(),
            water: find(
                "minecraft:water",
                &[("liquid_depth", PropertyValue::Int(0))],
            )?,
            ice: find("minecraft:ice", &[])?,
            snow: find(
                "minecraft:snow_layer",
                &[
                    ("covered_bit", PropertyValue::Byte(0)),
                    ("height", PropertyValue::Int(0)),
                ],
            )?,
            podzol: find("minecraft:podzol", &[])?,
        };
        let mut ids: Vec<Option<u8>> = Vec::new();
        for (index, biome) in BIOMES.iter().enumerate() {
            let BiomeId(id) = bedrock_biome(*biome);
            let id = usize::from(id);
            if ids.len() <= id {
                ids.resize(id + 1, None);
            }
            if let Some(slot) = ids.get_mut(id) {
                *slot = u8::try_from(index).ok();
            }
        }
        let mut present = vec![[0u64; 4]; BIOMES.len()];
        for (biome, steps) in BIOME_STEPS.iter().enumerate() {
            for step in steps {
                for &placed in *step {
                    if let Some(set) = present.get_mut(biome)
                        && let Some(word) = set.get_mut(usize::from(placed / 64))
                    {
                        *word |= 1 << (placed % 64);
                    }
                }
            }
        }
        let mut defs = Vec::new();
        for placed in &PLACED {
            match placed.feature {
                Feature::Disk { provider, .. } | Feature::SimpleBlock(provider) => {
                    collect_noises(&provider, &mut defs, 0);
                }
                Feature::BlockColumn { layers, .. } => {
                    for (_, provider) in layers {
                        collect_noises(provider, &mut defs, 0);
                    }
                }
                Feature::Tree(tree) => {
                    for provider in [tree.log, tree.leaves, tree.below] {
                        collect_noises(&provider, &mut defs, 0);
                    }
                }
                _ => {}
            }
        }
        let mut noises: Vec<NoiseSlot> = Vec::new();
        for (seed, def) in defs {
            if noises.iter().any(|n| n.seed == seed && n.def == def) {
                continue;
            }
            noises.push(NoiseSlot {
                seed,
                def,
                noise: fbm(seed, def.amplitude, def.octave, def.octaves)?,
            });
        }
        Ok(Self {
            blocks,
            traits,
            masks,
            special,
            biomes: ids,
            present,
            noises,
            info: fbm(BIOME_INFO_SEED, 1.0, 0, 1)?,
            temperature: fbm(TEMPERATURE_SEED, 1.0, 0, 1)?,
            frozen: fbm(FROZEN_SEED, 1.0, -2, 3)?,
        })
    }

    pub fn traits(&self) -> &Traits {
        &self.traits
    }

    fn block(&self, block: Block) -> Option<&Resolved> {
        self.blocks.get(usize::from(block.0))
    }

    fn biome_index(&self, id: BiomeId) -> Option<usize> {
        self.biomes
            .get(usize::from(id.0))
            .copied()
            .flatten()
            .map(usize::from)
    }

    fn biome_has(&self, biome: usize, placed: u16) -> bool {
        self.present
            .get(biome)
            .and_then(|set| set.get(usize::from(placed / 64)))
            .is_some_and(|word| word & (1 << (placed % 64)) != 0)
    }

    fn noise(&self, seed: i64, def: NoiseDef) -> Option<&FbmNoise> {
        self.noises
            .iter()
            .find(|n| n.seed == seed && n.def == def)
            .map(|n| &n.noise)
    }

    pub fn placed_count(&self) -> usize {
        PLACED.len()
    }

    pub fn supported(&self) -> impl Iterator<Item = &'static str> {
        PLACED
            .iter()
            .filter(|p| !matches!(p.feature, Feature::Unsupported(_)))
            .map(|p| p.name)
    }

    pub fn unsupported(&self) -> impl Iterator<Item = &'static str> {
        PLACED
            .iter()
            .filter(|p| matches!(p.feature, Feature::Unsupported(_)))
            .map(|p| p.name)
    }
}

#[cfg(test)]
mod tests;
