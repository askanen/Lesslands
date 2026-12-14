use crate::terrain::carver::*;
use crate::terrain::material::Anchor;

pub const SOURCE: &str = "read from Java 26.3 data generator output";

pub const CAVE: Carver = Carver::Cave(CaveConfig {
    probability: 0.15,
    y: Height::Uniform {
        min: Anchor::AboveBottom(8),
        max: Anchor::Absolute(180),
    },
    count: IntProvider::VeryBiasedToBottom { min: 0, max: 14 },
    horizontal_radius_multiplier: FloatProvider::Uniform { min: 0.7, max: 1.4 },
    vertical_radius_multiplier: FloatProvider::Uniform { min: 0.8, max: 1.3 },
    floor_level: FloatProvider::Uniform {
        min: -1.0,
        max: -0.4,
    },
    room_vertical_radius_multiplier: FloatProvider::Uniform { min: 0.1, max: 0.9 },
    thickness: FloatProvider::Trapezoid {
        min: 0.0,
        max: 3.0,
        plateau: 1.0,
    },
    start_vertical_radius_multiplier: FloatProvider::Constant(1.0),
    weird_thickness_bias: true,
});

pub const CAVE_EXTRA_UNDERGROUND: Carver = Carver::Cave(CaveConfig {
    probability: 0.07,
    y: Height::Uniform {
        min: Anchor::AboveBottom(8),
        max: Anchor::Absolute(47),
    },
    count: IntProvider::VeryBiasedToBottom { min: 0, max: 14 },
    horizontal_radius_multiplier: FloatProvider::Uniform { min: 0.7, max: 1.4 },
    vertical_radius_multiplier: FloatProvider::Uniform { min: 0.8, max: 1.3 },
    floor_level: FloatProvider::Uniform {
        min: -1.0,
        max: -0.4,
    },
    room_vertical_radius_multiplier: FloatProvider::Uniform { min: 0.1, max: 0.9 },
    thickness: FloatProvider::Trapezoid {
        min: 0.0,
        max: 3.0,
        plateau: 1.0,
    },
    start_vertical_radius_multiplier: FloatProvider::Constant(1.0),
    weird_thickness_bias: true,
});

pub const CANYON: Carver = Carver::Canyon(CanyonConfig {
    probability: 0.01,
    y: Height::Uniform {
        min: Anchor::Absolute(10),
        max: Anchor::Absolute(67),
    },
    vertical_rotation: FloatProvider::Uniform {
        min: -0.125,
        max: 0.125,
    },
    distance_factor: FloatProvider::Uniform {
        min: 0.75,
        max: 1.0,
    },
    thickness: FloatProvider::Trapezoid {
        min: 0.0,
        max: 6.0,
        plateau: 2.0,
    },
    width_smoothness: 3,
    horizontal_radius_factor: FloatProvider::Uniform {
        min: 0.75,
        max: 1.0,
    },
    vertical_radius_default_factor: 1.0,
    vertical_radius_center_factor: 0.0,
    y_scale: 3.0,
});

pub const OVERWORLD: [Carver; 3] = [CAVE, CAVE_EXTRA_UNDERGROUND, CANYON];
