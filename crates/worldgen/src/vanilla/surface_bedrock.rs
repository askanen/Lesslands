use super::biomes::Biome;
use super::surface_rules;
use crate::terrain::Block;
use crate::terrain::material::*;

pub const BEDROCK_FLOOR: &str = "minecraft:bedrock_floor";
pub const FLOOR_SOLID_LAYERS: i32 = 1;
pub const FLOOR_TOP: i32 = 5;

pub fn overworld() -> Rule {
    patch(surface_rules::overworld())
}

fn frozen_ocean_floor() -> Rule {
    when(
        biome(&[Biome::FrozenOcean, Biome::DeepFrozenOcean]),
        when(
            not(water(-1, 0, false)),
            when(stone_depth(0, true, 0, Surface::Floor), block(Block::Stone)),
        ),
    )
}

fn patch(rule: Rule) -> Rule {
    match rule {
        Rule::Sequence(rules) => Rule::Sequence(rules.into_iter().map(patch).collect()),
        Rule::Condition(Condition::VerticalGradient { random, .. }, then)
            if random == BEDROCK_FLOOR =>
        {
            Rule::Condition(
                Condition::VerticalGradient {
                    random,
                    true_at_and_below: Anchor::AboveBottom(FLOOR_SOLID_LAYERS),
                    false_at_and_above: Anchor::AboveBottom(FLOOR_TOP),
                },
                then,
            )
        }
        Rule::Condition(Condition::AbovePreliminarySurface, then) => Rule::Condition(
            Condition::AbovePreliminarySurface,
            Box::new(seq(vec![frozen_ocean_floor(), patch(*then)])),
        ),
        Rule::Condition(condition, then) => Rule::Condition(condition, Box::new(patch(*then))),
        other => other,
    }
}
