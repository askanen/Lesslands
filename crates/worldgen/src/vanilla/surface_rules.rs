use super::biomes::Biome;
use super::dsl::*;
use super::router::Name;
use crate::terrain::Block;
use crate::terrain::material::*;

pub const SOURCE: &str = "read from Java 26.3 data generator output";

pub fn overworld() -> Rule {
    rule_overworld()
}

fn rule_bedrock_floor() -> Rule {
    when(
        vertical_gradient(
            "minecraft:bedrock_floor",
            Anchor::AboveBottom(0),
            Anchor::AboveBottom(5),
        ),
        block(Block::Bedrock),
    )
}

fn rule_overworld_copper_ore_vein() -> Rule {
    ore_vein(OreVein {
        density: overworld_ore_vein_copper_density(),
        richness: overworld_ore_vein_richness(),
        filler_gap: overworld_ore_vein_gap(),
        filler: Block::Granite,
        ore: Block::CopperOre,
        raw_ore: Block::RawCopperBlock,
        raw_ore_chance: 0.02,
    })
}

fn rule_overworld_iron_ore_vein() -> Rule {
    ore_vein(OreVein {
        density: overworld_ore_vein_iron_density(),
        richness: overworld_ore_vein_richness(),
        filler_gap: overworld_ore_vein_gap(),
        filler: Block::Tuff,
        ore: Block::DeepslateIronOre,
        raw_ore: Block::RawIronBlock,
        raw_ore_chance: 0.02,
    })
}

fn rule_overworld_biome_surface_default() -> Rule {
    seq(vec![
        when(condition_not_underwater(), block(Block::GrassBlock)),
        block(Block::Dirt),
    ])
}

fn rule_overworld_gravel_or_stone_if_ceiling() -> Rule {
    seq(vec![
        when(condition_on_ceiling(), block(Block::Stone)),
        block(Block::Gravel),
    ])
}

fn rule_overworld_biome_surface_frozen_peaks() -> Rule {
    seq(vec![
        when(steep(), block(Block::PackedIce)),
        when(
            noise_threshold("minecraft:packed_ice", 0.0, 0.2, false),
            block(Block::PackedIce),
        ),
        when(
            noise_threshold("minecraft:ice", 0.0, 0.025, false),
            block(Block::Ice),
        ),
        when(condition_not_underwater(), block(Block::SnowBlock)),
    ])
}

fn rule_overworld_powder_snow_surface() -> Rule {
    when(
        noise_threshold("minecraft:powder_snow", 0.35, 0.6, false),
        when(condition_not_underwater(), block(Block::PowderSnow)),
    )
}

fn rule_overworld_biome_surface_snowy_slopes() -> Rule {
    seq(vec![
        when(steep(), block(Block::Stone)),
        rule_overworld_powder_snow_surface(),
        when(condition_not_underwater(), block(Block::SnowBlock)),
    ])
}

fn rule_overworld_biome_surface_jagged_peaks() -> Rule {
    seq(vec![
        when(steep(), block(Block::Stone)),
        when(condition_not_underwater(), block(Block::SnowBlock)),
    ])
}

fn rule_overworld_biome_surface_grove() -> Rule {
    seq(vec![
        rule_overworld_powder_snow_surface(),
        when(condition_not_underwater(), block(Block::SnowBlock)),
    ])
}

fn rule_overworld_biome_surface_stony_peaks() -> Rule {
    seq(vec![
        when(
            noise_threshold("minecraft:calcite", -0.0125, 0.0125, false),
            block(Block::Calcite),
        ),
        block(Block::Stone),
    ])
}

fn rule_overworld_biome_surface_stony_shore() -> Rule {
    seq(vec![
        when(
            noise_threshold("minecraft:gravel", -0.05, 0.05, false),
            rule_overworld_gravel_or_stone_if_ceiling(),
        ),
        block(Block::Stone),
    ])
}

fn rule_overworld_biome_surface_windswept_hills() -> Rule {
    when(
        noise_threshold("minecraft:surface", 0.12121212121212122, f64::MAX, false),
        block(Block::Stone),
    )
}

fn rule_overworld_sand_or_sandstone_if_ceiling() -> Rule {
    seq(vec![
        when(condition_on_ceiling(), block(Block::Sandstone)),
        block(Block::Sand),
    ])
}

fn rule_overworld_biome_surface_dripstone_caves() -> Rule {
    block(Block::Stone)
}

fn rule_overworld_sulfur_cave_bands() -> Rule {
    seq(vec![
        when(
            noise_threshold(
                "minecraft:sulfur_cave_gradient",
                -0.4000000059604645,
                -0.10000000149011612,
                true,
            ),
            block(Block::Cinnabar),
        ),
        when(
            noise_threshold(
                "minecraft:sulfur_cave_gradient",
                0.0,
                0.4000000059604645,
                true,
            ),
            block(Block::Sulfur),
        ),
        when(
            noise_threshold(
                "minecraft:sulfur_cave_gradient",
                0.4000000059604645,
                f64::MAX,
                true,
            ),
            block(Block::Cinnabar),
        ),
    ])
}

fn rule_overworld_biome_surface_sulfur_caves() -> Rule {
    seq(vec![
        rule_overworld_sulfur_cave_bands(),
        block(Block::Stone),
    ])
}

fn rule_overworld_biome_surface_mangrove_swamp() -> Rule {
    block(Block::Mud)
}

fn rule_overworld_biome_surface_windswept_savanna() -> Rule {
    seq(vec![
        when(
            noise_threshold("minecraft:surface", 0.21212121212121213, f64::MAX, false),
            block(Block::Stone),
        ),
        when(
            noise_threshold("minecraft:surface", -0.06060606060606061, f64::MAX, false),
            block(Block::CoarseDirt),
        ),
    ])
}

fn rule_overworld_biome_surface_windswept_gravelly_hills() -> Rule {
    seq(vec![
        when(
            noise_threshold("minecraft:surface", 0.24242424242424243, f64::MAX, false),
            rule_overworld_gravel_or_stone_if_ceiling(),
        ),
        when(
            noise_threshold("minecraft:surface", 0.12121212121212122, f64::MAX, false),
            block(Block::Stone),
        ),
        when(
            noise_threshold("minecraft:surface", -0.12121212121212122, f64::MAX, false),
            rule_overworld_biome_surface_default(),
        ),
        rule_overworld_gravel_or_stone_if_ceiling(),
    ])
}

fn rule_overworld_biome_surface_old_growth_pine_taiga() -> Rule {
    seq(vec![
        when(
            noise_threshold("minecraft:surface", 0.21212121212121213, f64::MAX, false),
            block(Block::CoarseDirt),
        ),
        when(
            noise_threshold("minecraft:surface", -0.11515151515151514, f64::MAX, false),
            block(Block::Podzol),
        ),
    ])
}

fn rule_overworld_biome_surface_ice_spikes() -> Rule {
    when(condition_not_underwater(), block(Block::SnowBlock))
}

fn rule_overworld_biome_surface_mushroom_fields() -> Rule {
    block(Block::Mycelium)
}

fn rule_overworld_biome_surface_dappled_forest() -> Rule {
    when(
        noise_threshold("minecraft:small_patch", 1.2000000476837158, f64::MAX, false),
        block(Block::CoarseDirt),
    )
}

fn rule_overworld_biome_surface() -> Rule {
    seq(vec![
        when(
            biome(&[Biome::FrozenPeaks]),
            rule_overworld_biome_surface_frozen_peaks(),
        ),
        when(
            biome(&[Biome::SnowySlopes]),
            rule_overworld_biome_surface_snowy_slopes(),
        ),
        when(
            biome(&[Biome::JaggedPeaks]),
            rule_overworld_biome_surface_jagged_peaks(),
        ),
        when(biome(&[Biome::Grove]), rule_overworld_biome_surface_grove()),
        seq(vec![
            when(
                biome(&[Biome::StonyPeaks]),
                rule_overworld_biome_surface_stony_peaks(),
            ),
            when(
                biome(&[Biome::StonyShore]),
                rule_overworld_biome_surface_stony_shore(),
            ),
            when(
                biome(&[Biome::WindsweptHills]),
                rule_overworld_biome_surface_windswept_hills(),
            ),
            when(
                biome(&[Biome::WarmOcean, Biome::Beach, Biome::SnowyBeach]),
                rule_overworld_sand_or_sandstone_if_ceiling(),
            ),
            when(
                biome(&[Biome::Desert]),
                rule_overworld_sand_or_sandstone_if_ceiling(),
            ),
            when(
                biome(&[Biome::DripstoneCaves]),
                rule_overworld_biome_surface_dripstone_caves(),
            ),
            when(
                biome(&[Biome::SulfurCaves]),
                rule_overworld_biome_surface_sulfur_caves(),
            ),
            when(
                biome(&[Biome::MangroveSwamp]),
                rule_overworld_biome_surface_mangrove_swamp(),
            ),
        ]),
        when(
            biome(&[Biome::WindsweptSavanna]),
            rule_overworld_biome_surface_windswept_savanna(),
        ),
        when(
            biome(&[Biome::WindsweptGravellyHills]),
            rule_overworld_biome_surface_windswept_gravelly_hills(),
        ),
        when(
            biome(&[Biome::OldGrowthPineTaiga, Biome::OldGrowthSpruceTaiga]),
            rule_overworld_biome_surface_old_growth_pine_taiga(),
        ),
        when(
            biome(&[Biome::IceSpikes]),
            rule_overworld_biome_surface_ice_spikes(),
        ),
        when(
            biome(&[Biome::MushroomFields]),
            rule_overworld_biome_surface_mushroom_fields(),
        ),
        when(
            biome(&[Biome::DappledForest]),
            rule_overworld_biome_surface_dappled_forest(),
        ),
        rule_overworld_biome_surface_default(),
    ])
}

fn rule_overworld_under_biome_surface_frozen_peaks() -> Rule {
    seq(vec![
        when(steep(), block(Block::PackedIce)),
        when(
            noise_threshold("minecraft:packed_ice", -0.5, 0.2, false),
            block(Block::PackedIce),
        ),
        when(
            noise_threshold("minecraft:ice", -0.0625, 0.025, false),
            block(Block::Ice),
        ),
        when(condition_not_underwater(), block(Block::SnowBlock)),
    ])
}

fn rule_overworld_powder_snow_under_surface() -> Rule {
    when(
        noise_threshold("minecraft:powder_snow", 0.45, 0.58, false),
        when(condition_not_underwater(), block(Block::PowderSnow)),
    )
}

fn rule_overworld_under_biome_surface_snowy_slopes() -> Rule {
    seq(vec![
        when(steep(), block(Block::Stone)),
        rule_overworld_powder_snow_under_surface(),
        when(condition_not_underwater(), block(Block::SnowBlock)),
    ])
}

fn rule_overworld_under_biome_surface_jagged_peaks() -> Rule {
    block(Block::Stone)
}

fn rule_overworld_under_biome_surface_grove() -> Rule {
    seq(vec![
        rule_overworld_powder_snow_under_surface(),
        block(Block::Dirt),
    ])
}

fn rule_overworld_under_biome_surface_windswept_savanna() -> Rule {
    when(
        noise_threshold("minecraft:surface", 0.21212121212121213, f64::MAX, false),
        block(Block::Stone),
    )
}

fn rule_overworld_under_biome_surface_windswept_gravelly_hills() -> Rule {
    seq(vec![
        when(
            noise_threshold("minecraft:surface", 0.24242424242424243, f64::MAX, false),
            rule_overworld_gravel_or_stone_if_ceiling(),
        ),
        when(
            noise_threshold("minecraft:surface", 0.12121212121212122, f64::MAX, false),
            block(Block::Stone),
        ),
        when(
            noise_threshold("minecraft:surface", -0.12121212121212122, f64::MAX, false),
            block(Block::Dirt),
        ),
        rule_overworld_gravel_or_stone_if_ceiling(),
    ])
}

fn rule_overworld_under_biome_surface_default() -> Rule {
    block(Block::Dirt)
}

fn rule_overworld_under_biome_surface() -> Rule {
    seq(vec![
        when(
            biome(&[Biome::FrozenPeaks]),
            rule_overworld_under_biome_surface_frozen_peaks(),
        ),
        when(
            biome(&[Biome::SnowySlopes]),
            rule_overworld_under_biome_surface_snowy_slopes(),
        ),
        when(
            biome(&[Biome::JaggedPeaks]),
            rule_overworld_under_biome_surface_jagged_peaks(),
        ),
        when(
            biome(&[Biome::Grove]),
            rule_overworld_under_biome_surface_grove(),
        ),
        seq(vec![
            when(
                biome(&[Biome::StonyPeaks]),
                rule_overworld_biome_surface_stony_peaks(),
            ),
            when(
                biome(&[Biome::StonyShore]),
                rule_overworld_biome_surface_stony_shore(),
            ),
            when(
                biome(&[Biome::WindsweptHills]),
                rule_overworld_biome_surface_windswept_hills(),
            ),
            when(
                biome(&[Biome::WarmOcean, Biome::Beach, Biome::SnowyBeach]),
                rule_overworld_sand_or_sandstone_if_ceiling(),
            ),
            when(
                biome(&[Biome::Desert]),
                rule_overworld_sand_or_sandstone_if_ceiling(),
            ),
            when(
                biome(&[Biome::DripstoneCaves]),
                rule_overworld_biome_surface_dripstone_caves(),
            ),
            when(
                biome(&[Biome::SulfurCaves]),
                rule_overworld_biome_surface_sulfur_caves(),
            ),
            when(
                biome(&[Biome::MangroveSwamp]),
                rule_overworld_biome_surface_mangrove_swamp(),
            ),
        ]),
        when(
            biome(&[Biome::WindsweptSavanna]),
            rule_overworld_under_biome_surface_windswept_savanna(),
        ),
        when(
            biome(&[Biome::WindsweptGravellyHills]),
            rule_overworld_under_biome_surface_windswept_gravelly_hills(),
        ),
        rule_overworld_under_biome_surface_default(),
    ])
}

fn rule_overworld_surface() -> Rule {
    seq(vec![
        when(
            condition_on_floor(),
            seq(vec![
                when(
                    biome(&[Biome::WoodedBadlands]),
                    when(
                        y_above(Anchor::Absolute(97), 2, false),
                        seq(vec![
                            when(
                                noise_threshold("minecraft:surface", -0.909, -0.5454, false),
                                block(Block::CoarseDirt),
                            ),
                            when(
                                noise_threshold("minecraft:surface", -0.1818, 0.1818, false),
                                block(Block::CoarseDirt),
                            ),
                            when(
                                noise_threshold("minecraft:surface", 0.5454, 0.909, false),
                                block(Block::CoarseDirt),
                            ),
                            rule_overworld_biome_surface_default(),
                        ]),
                    ),
                ),
                when(
                    biome(&[Biome::Swamp]),
                    when(
                        y_above(Anchor::Absolute(62), 0, false),
                        when(
                            not(y_above(Anchor::Absolute(63), 0, false)),
                            when(
                                noise_threshold("minecraft:surface_swamp", 0.0, f64::MAX, false),
                                block(Block::Water),
                            ),
                        ),
                    ),
                ),
                when(
                    biome(&[Biome::MangroveSwamp]),
                    when(
                        y_above(Anchor::Absolute(60), 0, false),
                        when(
                            not(y_above(Anchor::Absolute(63), 0, false)),
                            when(
                                noise_threshold("minecraft:surface_swamp", 0.0, f64::MAX, false),
                                block(Block::Water),
                            ),
                        ),
                    ),
                ),
            ]),
        ),
        when(
            biome(&[
                Biome::Badlands,
                Biome::ErodedBadlands,
                Biome::WoodedBadlands,
            ]),
            seq(vec![
                when(
                    condition_on_floor(),
                    seq(vec![
                        when(
                            y_above(Anchor::Absolute(256), 0, false),
                            block(Block::OrangeTerracotta),
                        ),
                        when(
                            y_above(Anchor::Absolute(74), 1, true),
                            seq(vec![
                                when(
                                    noise_threshold("minecraft:surface", -0.909, -0.5454, false),
                                    block(Block::Terracotta),
                                ),
                                when(
                                    noise_threshold("minecraft:surface", -0.1818, 0.1818, false),
                                    block(Block::Terracotta),
                                ),
                                when(
                                    noise_threshold("minecraft:surface", 0.5454, 0.909, false),
                                    block(Block::Terracotta),
                                ),
                                bandlands(),
                            ]),
                        ),
                        when(
                            condition_not_underwater(),
                            seq(vec![
                                when(condition_on_ceiling(), block(Block::RedSandstone)),
                                block(Block::RedSand),
                            ]),
                        ),
                        when(not(hole()), block(Block::OrangeTerracotta)),
                        when(
                            condition_not_under_deep_water(),
                            block(Block::WhiteTerracotta),
                        ),
                        rule_overworld_gravel_or_stone_if_ceiling(),
                    ]),
                ),
                when(
                    y_above(Anchor::Absolute(63), -1, true),
                    seq(vec![
                        when(
                            y_above(Anchor::Absolute(63), 0, false),
                            when(
                                not(y_above(Anchor::Absolute(74), 1, true)),
                                block(Block::OrangeTerracotta),
                            ),
                        ),
                        bandlands(),
                    ]),
                ),
                when(
                    condition_under_floor(),
                    when(
                        condition_not_under_deep_water(),
                        block(Block::WhiteTerracotta),
                    ),
                ),
            ]),
        ),
        when(
            condition_on_floor(),
            when(
                condition_not_underwater(),
                seq(vec![
                    when(
                        biome(&[Biome::FrozenOcean, Biome::DeepFrozenOcean]),
                        when(hole(), block(Block::Air)),
                    ),
                    rule_overworld_biome_surface(),
                ]),
            ),
        ),
        when(
            condition_not_under_deep_water(),
            seq(vec![
                when(
                    condition_on_floor(),
                    when(
                        biome(&[Biome::FrozenOcean, Biome::DeepFrozenOcean]),
                        when(hole(), block(Block::Water)),
                    ),
                ),
                when(
                    condition_under_floor(),
                    rule_overworld_under_biome_surface(),
                ),
                when(
                    biome(&[Biome::WarmOcean, Biome::Beach, Biome::SnowyBeach]),
                    when(condition_deep_under_floor(), block(Block::Sandstone)),
                ),
                when(
                    biome(&[Biome::Desert]),
                    when(condition_very_deep_under_floor(), block(Block::Sandstone)),
                ),
            ]),
        ),
        when(
            condition_on_floor(),
            seq(vec![
                when(
                    biome(&[Biome::FrozenPeaks, Biome::JaggedPeaks]),
                    block(Block::Stone),
                ),
                when(
                    biome(&[
                        Biome::WarmOcean,
                        Biome::LukewarmOcean,
                        Biome::DeepLukewarmOcean,
                    ]),
                    rule_overworld_sand_or_sandstone_if_ceiling(),
                ),
                rule_overworld_gravel_or_stone_if_ceiling(),
            ]),
        ),
    ])
}

fn rule_overworld_underground() -> Rule {
    seq(vec![
        when(
            biome(&[Biome::SulfurCaves]),
            rule_overworld_sulfur_cave_bands(),
        ),
        when(
            vertical_gradient(
                "minecraft:deepslate",
                Anchor::Absolute(0),
                Anchor::Absolute(8),
            ),
            block(Block::Deepslate),
        ),
    ])
}

fn rule_overworld() -> Rule {
    seq(vec![
        rule_bedrock_floor(),
        rule_overworld_copper_ore_vein(),
        rule_overworld_iron_ore_vein(),
        when(above_preliminary_surface(), rule_overworld_surface()),
        rule_overworld_underground(),
    ])
}

fn condition_on_floor() -> Condition {
    stone_depth(0, false, 0, Surface::Floor)
}

fn condition_not_underwater() -> Condition {
    water(-1, 0, false)
}

fn condition_on_ceiling() -> Condition {
    stone_depth(0, false, 0, Surface::Ceiling)
}

fn condition_not_under_deep_water() -> Condition {
    water(-6, -1, true)
}

fn condition_under_floor() -> Condition {
    stone_depth(0, true, 0, Surface::Floor)
}

fn condition_deep_under_floor() -> Condition {
    stone_depth(0, true, 6, Surface::Floor)
}

fn condition_very_deep_under_floor() -> Condition {
    stone_depth(0, true, 30, Surface::Floor)
}

fn overworld_ore_vein_toggle() -> F {
    cache(interpolated(
        4,
        8,
        range_choice(
            named(Name::Y),
            -64.0,
            57.0,
            noise("minecraft:ore_veininess", 1.5, 1.5),
            c(0.0),
        ),
    ))
}

fn overworld_ore_vein_mask() -> F {
    cache(range_choice(
        overworld_ore_vein_toggle(),
        -0.4,
        0.4,
        c(-1.0),
        sub(
            c(0.08),
            max(
                abs(interpolated(
                    4,
                    8,
                    range_choice(
                        named(Name::Y),
                        -64.0,
                        57.0,
                        noise("minecraft:ore_vein_a", 4.0, 4.0),
                        c(1.0),
                    ),
                )),
                abs(interpolated(
                    4,
                    8,
                    range_choice(
                        named(Name::Y),
                        -64.0,
                        57.0,
                        noise("minecraft:ore_vein_b", 4.0, 4.0),
                        c(1.0),
                    ),
                )),
            ),
        ),
    ))
}

fn overworld_ore_vein_copper_density() -> F {
    range_choice(
        named(Name::Y),
        0.0,
        50.0,
        range_choice(
            overworld_ore_vein_mask(),
            0.0,
            1000000.0,
            range_choice(
                add(
                    sub(overworld_ore_vein_toggle(), c(0.4)),
                    add(
                        mul(
                            clamp(
                                min(sub(c(50.0), named(Name::Y)), sub(named(Name::Y), c(0.0))),
                                0.0,
                                20.0,
                            ),
                            c(0.01),
                        ),
                        c(-0.2),
                    ),
                ),
                0.0,
                1000000.0,
                c(0.7),
                c(-1.0),
            ),
            c(-1.0),
        ),
        c(-1.0),
    )
}

fn overworld_ore_vein_richness() -> F {
    add(
        mul(clamp(abs(overworld_ore_vein_toggle()), 0.4, 0.6), c(1.0)),
        c(-0.3),
    )
}

fn overworld_ore_vein_gap() -> F {
    sub(c(-0.3), noise("minecraft:ore_gap", 1.0, 1.0))
}

fn overworld_ore_vein_iron_density() -> F {
    range_choice(
        named(Name::Y),
        -60.0,
        -8.0,
        range_choice(
            overworld_ore_vein_mask(),
            0.0,
            1000000.0,
            range_choice(
                add(
                    sub(negate(overworld_ore_vein_toggle()), c(0.4)),
                    add(
                        mul(
                            clamp(
                                min(sub(c(-8.0), named(Name::Y)), sub(named(Name::Y), c(-60.0))),
                                0.0,
                                20.0,
                            ),
                            c(0.01),
                        ),
                        c(-0.2),
                    ),
                ),
                0.0,
                1000000.0,
                c(0.7),
                c(-1.0),
            ),
            c(-1.0),
        ),
        c(-1.0),
    )
}
