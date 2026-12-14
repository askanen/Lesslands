use crate::noise::{FbmParams, Normalize};

pub const SOURCE: &str = "read from Java 26.3 data generator output";

pub const NAMES: [&str; 25] = [
    "minecraft:ore_veininess",
    "minecraft:ore_vein_a",
    "minecraft:ore_vein_b",
    "minecraft:ore_gap",
    "minecraft:surface",
    "minecraft:surface_swamp",
    "minecraft:packed_ice",
    "minecraft:ice",
    "minecraft:powder_snow",
    "minecraft:calcite",
    "minecraft:gravel",
    "minecraft:sulfur_cave_gradient",
    "minecraft:small_patch",
    "minecraft:aquifer_barrier",
    "minecraft:aquifer_fluid_level_floodedness",
    "minecraft:aquifer_fluid_level_spread",
    "minecraft:aquifer_lava",
    "minecraft:surface_secondary",
    "minecraft:clay_bands_offset",
    "minecraft:badlands_pillar",
    "minecraft:badlands_pillar_roof",
    "minecraft:badlands_surface",
    "minecraft:iceberg_pillar",
    "minecraft:iceberg_pillar_roof",
    "minecraft:iceberg_surface",
];

pub fn params(name: &str) -> Option<FbmParams> {
    let (base_amplitude, base_octave, octave_count, normalize, modifiers): (
        f64,
        i32,
        usize,
        Normalize,
        &[f64],
    ) = match name {
        "minecraft:ore_veininess" => (0.955388882960065, -8, 1, Normalize::Enabled, &[]),
        "minecraft:ore_vein_a" => (0.955388882960065, -7, 1, Normalize::Enabled, &[]),
        "minecraft:ore_vein_b" => (0.955388882960065, -7, 1, Normalize::Enabled, &[]),
        "minecraft:ore_gap" => (0.955388882960065, -5, 1, Normalize::Enabled, &[]),
        "minecraft:surface" => (0.9381732587751008, -6, 3, Normalize::Enabled, &[]),
        "minecraft:surface_swamp" => (0.955388882960065, -2, 1, Normalize::Enabled, &[]),
        "minecraft:packed_ice" => (0.939546696581729, -7, 4, Normalize::Enabled, &[]),
        "minecraft:ice" => (0.939546696581729, -4, 4, Normalize::Enabled, &[]),
        "minecraft:powder_snow" => (0.939546696581729, -6, 4, Normalize::Enabled, &[]),
        "minecraft:calcite" => (0.939546696581729, -9, 4, Normalize::Enabled, &[]),
        "minecraft:gravel" => (0.939546696581729, -8, 4, Normalize::Enabled, &[]),
        "minecraft:sulfur_cave_gradient" => (
            1.1817507833955654,
            -5,
            3,
            Normalize::Enabled,
            &[1.0, 0.0, 1.0],
        ),
        "minecraft:small_patch" => (0.955388882960065, -3, 1, Normalize::Enabled, &[3.0]),
        "minecraft:aquifer_barrier" => (0.955388882960065, -3, 1, Normalize::Enabled, &[]),
        "minecraft:aquifer_fluid_level_floodedness" => {
            (0.955388882960065, -7, 1, Normalize::Enabled, &[])
        }
        "minecraft:aquifer_fluid_level_spread" => {
            (0.955388882960065, -5, 1, Normalize::Enabled, &[])
        }
        "minecraft:aquifer_lava" => (0.955388882960065, -1, 1, Normalize::Enabled, &[]),
        "minecraft:surface_secondary" => (
            1.0582769165096106,
            -6,
            4,
            Normalize::Enabled,
            &[1.0, 1.0, 0.0, 1.0],
        ),
        "minecraft:clay_bands_offset" => (0.955388882960065, -8, 1, Normalize::Enabled, &[]),
        "minecraft:badlands_pillar" => (0.939546696581729, -2, 4, Normalize::Enabled, &[]),
        "minecraft:badlands_pillar_roof" => (0.955388882960065, -8, 1, Normalize::Enabled, &[]),
        "minecraft:badlands_surface" => (0.9381732587751008, -6, 3, Normalize::Enabled, &[]),
        "minecraft:iceberg_pillar" => (0.939546696581729, -6, 4, Normalize::Enabled, &[]),
        "minecraft:iceberg_pillar_roof" => (0.955388882960065, -3, 1, Normalize::Enabled, &[]),
        "minecraft:iceberg_surface" => (0.9381732587751008, -6, 3, Normalize::Enabled, &[]),
        _ => return None,
    };
    FbmParams::new(
        base_amplitude,
        base_octave,
        octave_count,
        normalize,
        modifiers.to_vec(),
    )
    .ok()
}
