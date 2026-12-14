pub const SOURCE: &str = "read from Java 26.3 data generator output";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoiseSettings {
    pub min_y: i32,
    pub height: i32,
    pub sea_level: i32,
    pub cell_width: i32,
    pub cell_height: i32,
    pub default_block: &'static str,
    pub default_fluid: &'static str,
    pub legacy_random_source: bool,
}

pub const OVERWORLD: NoiseSettings = NoiseSettings {
    min_y: -64,
    height: 384,
    sea_level: 63,
    cell_width: 4,
    cell_height: 8,
    default_block: "minecraft:stone",
    default_fluid: "minecraft:water",
    legacy_random_source: false,
};
