use crate::noise::{FbmParams, Normalize};

pub const SOURCE: &str = "read from Java 26.3 data generator output";

pub const NAMES: [&str; 27] = [
    "minecraft:temperature",
    "minecraft:offset",
    "minecraft:vegetation",
    "minecraft:continentalness",
    "minecraft:erosion",
    "minecraft:ridge",
    "minecraft:jagged",
    "minecraft:cave_entrance",
    "minecraft:spaghetti_roughness_modulator",
    "minecraft:spaghetti_roughness",
    "minecraft:spaghetti_3d_1",
    "minecraft:spaghetti_3d_rarity",
    "minecraft:spaghetti_3d_2",
    "minecraft:spaghetti_3d_thickness",
    "minecraft:cave_layer",
    "minecraft:cave_cheese",
    "minecraft:spaghetti_2d",
    "minecraft:spaghetti_2d_modulator",
    "minecraft:spaghetti_2d_thickness",
    "minecraft:spaghetti_2d_elevation",
    "minecraft:pillar",
    "minecraft:pillar_rareness",
    "minecraft:pillar_thickness",
    "minecraft:noodle",
    "minecraft:noodle_thickness",
    "minecraft:noodle_ridge_a",
    "minecraft:noodle_ridge_b",
];

pub fn params(name: &str) -> Option<FbmParams> {
    let (base_amplitude, base_octave, octave_count, normalize, modifiers): (
        f64,
        i32,
        usize,
        Normalize,
        &[f64],
    ) = match name {
        "minecraft:temperature" => (
            1.2453007926713473,
            -10,
            6,
            Normalize::Enabled,
            &[1.5, 0.0, 1.0, 0.0, 0.0, 0.0],
        ),
        "minecraft:offset" => (
            0.9381732587751005,
            -3,
            4,
            Normalize::Enabled,
            &[1.0, 1.0, 1.0, 0.0],
        ),
        "minecraft:vegetation" => (
            0.9494731054427978,
            -8,
            6,
            Normalize::Enabled,
            &[1.0, 1.0, 0.0, 0.0, 0.0, 0.0],
        ),
        "minecraft:continentalness" => (
            0.8880832896205223,
            -9,
            9,
            Normalize::Enabled,
            &[1.0, 1.0, 2.0, 2.0, 2.0, 1.0, 1.0, 1.0, 1.0],
        ),
        "minecraft:erosion" => (
            1.063180125160734,
            -9,
            5,
            Normalize::Enabled,
            &[1.0, 1.0, 0.0, 1.0, 1.0],
        ),
        "minecraft:ridge" => (
            0.9147152149950137,
            -7,
            6,
            Normalize::Enabled,
            &[1.0, 2.0, 1.0, 0.0, 0.0, 0.0],
        ),
        "minecraft:jagged" => (1.0383104856073737, -16, 16, Normalize::Enabled, &[]),
        "minecraft:cave_entrance" => (
            0.8500634887071167,
            -7,
            3,
            Normalize::Enabled,
            &[0.4, 0.5, 1.0],
        ),
        "minecraft:spaghetti_roughness_modulator" => {
            (0.955388882960065, -8, 1, Normalize::Enabled, &[])
        }
        "minecraft:spaghetti_roughness" => (0.955388882960065, -5, 1, Normalize::Enabled, &[]),
        "minecraft:spaghetti_3d_1" => (0.955388882960065, -7, 1, Normalize::Enabled, &[]),
        "minecraft:spaghetti_3d_rarity" => (0.955388882960065, -11, 1, Normalize::Enabled, &[]),
        "minecraft:spaghetti_3d_2" => (0.955388882960065, -7, 1, Normalize::Enabled, &[]),
        "minecraft:spaghetti_3d_thickness" => (0.955388882960065, -8, 1, Normalize::Enabled, &[]),
        "minecraft:cave_layer" => (0.955388882960065, -8, 1, Normalize::Enabled, &[]),
        "minecraft:cave_cheese" => (
            0.8361300524356068,
            -8,
            9,
            Normalize::Enabled,
            &[0.5, 1.0, 2.0, 1.0, 2.0, 1.0, 0.0, 2.0, 0.0],
        ),
        "minecraft:spaghetti_2d" => (0.955388882960065, -7, 1, Normalize::Enabled, &[]),
        "minecraft:spaghetti_2d_modulator" => (0.955388882960065, -11, 1, Normalize::Enabled, &[]),
        "minecraft:spaghetti_2d_thickness" => (0.955388882960065, -11, 1, Normalize::Enabled, &[]),
        "minecraft:spaghetti_2d_elevation" => (0.955388882960065, -8, 1, Normalize::Enabled, &[]),
        "minecraft:pillar" => (0.9494731054427981, -7, 2, Normalize::Enabled, &[]),
        "minecraft:pillar_rareness" => (0.955388882960065, -8, 1, Normalize::Enabled, &[]),
        "minecraft:pillar_thickness" => (0.955388882960065, -8, 1, Normalize::Enabled, &[]),
        "minecraft:noodle" => (0.955388882960065, -8, 1, Normalize::Enabled, &[]),
        "minecraft:noodle_thickness" => (0.955388882960065, -8, 1, Normalize::Enabled, &[]),
        "minecraft:noodle_ridge_a" => (0.955388882960065, -7, 1, Normalize::Enabled, &[]),
        "minecraft:noodle_ridge_b" => (0.955388882960065, -7, 1, Normalize::Enabled, &[]),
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
