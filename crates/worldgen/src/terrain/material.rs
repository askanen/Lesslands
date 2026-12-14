use super::Block;
use crate::vanilla::biomes::Biome;
use crate::vanilla::dsl::F;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Anchor {
    Absolute(i32),
    AboveBottom(i32),
    BelowTop(i32),
}

impl Anchor {
    pub fn resolve(self, min_y: i32, height: i32) -> i32 {
        match self {
            Self::Absolute(y) => y,
            Self::AboveBottom(n) => min_y.saturating_add(n),
            Self::BelowTop(n) => min_y
                .saturating_add(height)
                .saturating_sub(1)
                .saturating_sub(n),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    Floor,
    Ceiling,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Biome(Vec<Biome>),
    NoiseThreshold {
        noise: &'static str,
        min: f64,
        max: f64,
        is_3d: bool,
    },
    VerticalGradient {
        random: &'static str,
        true_at_and_below: Anchor,
        false_at_and_above: Anchor,
    },
    YAbove {
        anchor: Anchor,
        surface_depth_multiplier: i32,
        add_stone_depth: bool,
    },
    Water {
        offset: i32,
        surface_depth_multiplier: i32,
        add_stone_depth: bool,
    },
    StoneDepth {
        offset: i32,
        add_surface_depth: bool,
        secondary_depth_range: i32,
        surface: Surface,
    },
    Steep,
    Hole,
    AbovePreliminarySurface,
    Not(Box<Condition>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct OreVein {
    pub density: F,
    pub richness: F,
    pub filler_gap: F,
    pub filler: Block,
    pub ore: Block,
    pub raw_ore: Block,
    pub raw_ore_chance: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    Block(Block),
    Sequence(Vec<Rule>),
    Condition(Condition, Box<Rule>),
    Bandlands,
    OreVein(Box<OreVein>),
}

pub fn seq(rules: Vec<Rule>) -> Rule {
    Rule::Sequence(rules)
}

pub fn when(condition: Condition, rule: Rule) -> Rule {
    Rule::Condition(condition, Box::new(rule))
}

pub fn block(block: Block) -> Rule {
    Rule::Block(block)
}

pub fn bandlands() -> Rule {
    Rule::Bandlands
}

pub fn ore_vein(vein: OreVein) -> Rule {
    Rule::OreVein(Box::new(vein))
}

pub fn biome(biomes: &[Biome]) -> Condition {
    Condition::Biome(biomes.to_vec())
}

pub fn noise_threshold(noise: &'static str, min: f64, max: f64, is_3d: bool) -> Condition {
    Condition::NoiseThreshold {
        noise,
        min,
        max,
        is_3d,
    }
}

pub fn not(condition: Condition) -> Condition {
    Condition::Not(Box::new(condition))
}

pub fn stone_depth(
    offset: i32,
    add_surface_depth: bool,
    secondary_depth_range: i32,
    surface: Surface,
) -> Condition {
    Condition::StoneDepth {
        offset,
        add_surface_depth,
        secondary_depth_range,
        surface,
    }
}

pub fn water(offset: i32, surface_depth_multiplier: i32, add_stone_depth: bool) -> Condition {
    Condition::Water {
        offset,
        surface_depth_multiplier,
        add_stone_depth,
    }
}

pub fn y_above(anchor: Anchor, surface_depth_multiplier: i32, add_stone_depth: bool) -> Condition {
    Condition::YAbove {
        anchor,
        surface_depth_multiplier,
        add_stone_depth,
    }
}

pub fn vertical_gradient(
    random: &'static str,
    true_at_and_below: Anchor,
    false_at_and_above: Anchor,
) -> Condition {
    Condition::VerticalGradient {
        random,
        true_at_and_below,
        false_at_and_above,
    }
}

pub fn steep() -> Condition {
    Condition::Steep
}

pub fn hole() -> Condition {
    Condition::Hole
}

pub fn above_preliminary_surface() -> Condition {
    Condition::AbovePreliminarySurface
}
