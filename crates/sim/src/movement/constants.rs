use lesslands_proto::packets::common::Vec3;
use std::f32::consts::{FRAC_1_SQRT_2, PI};

pub const GRAVITY: f32 = 0.08;
pub const VERTICAL_DRAG: f32 = 0.98;
pub const AIR_DRAG: f32 = 0.91;
pub const DEFAULT_FRICTION: f32 = 0.6;
pub const MOVEMENT_SPEED: f32 = 0.1;
pub const SPRINT_MULTIPLIER: f32 = 1.3;
pub const WALK_AIR_SPEED: f32 = 0.02;
pub const SPRINT_AIR_SPEED: f32 = 0.026;
pub const IMPULSE_SCALE: f32 = 0.98;
pub const SNEAK_IMPULSE: f32 = 0.3;
pub const MIN_IMPULSE_SQ: f32 = 1e-4;
pub const SPRINT_MIN_IMPULSE: f32 = FRAC_1_SQRT_2;
pub const JUMP_VELOCITY: f32 = 0.42;
pub const SPRINT_JUMP_BOOST: f32 = 0.2;
pub const JUMP_DELAY_TICKS: u8 = 10;
pub const STEP_HEIGHT: f32 = 0.5625;
pub const PLAYER_WIDTH: f32 = 0.6;
pub const STANDING_HEIGHT: f32 = 1.8;
pub const SNEAKING_HEIGHT: f32 = 1.49;
pub const PLAYER_HEIGHT_OFFSET: f32 = 1.62001;
pub const DEGREES_TO_RADIANS: f32 = PI / 180.0;
pub const SINE_TABLE_SCALE: f32 = 10430.378;
pub const SINE_TABLE_QUARTER: f32 = 16384.0;
pub const CONTACT_EPSILON: f32 = 1e-6;
pub const COLLISION_EPSILON: f32 = f32::EPSILON;
pub const VELOCITY_FLOOR: f32 = 1e-8;
pub const EDGE_MARGIN: f32 = 0.025;
pub const EDGE_STEP: f32 = 0.05;
pub const EDGE_PROBE_DEPTH: f32 = STEP_HEIGHT * 1.01;

pub const MAX_AXIS_VELOCITY: f32 = 10.0;
pub const MAX_EDGE_ITERATIONS: u32 = 256;
pub const MAX_SCAN_BLOCKS: i64 = 4096;
pub const REWIND_TICKS: usize = 40;

pub const CRAWLING_HEIGHT: f32 = 0.6;
pub const EYE_HEIGHT: f32 = 1.62;
pub const SNEAKING_EYE_HEIGHT: f32 = 1.27;
pub const COMPACT_EYE_HEIGHT: f32 = 0.4;

pub const WATER_CONTACT_INSET: Vec3 = Vec3 {
    x: 0.001,
    y: 0.401,
    z: 0.001,
};
pub const LAVA_CONTACT_INSET: Vec3 = Vec3 {
    x: 0.1,
    y: 0.4,
    z: 0.1,
};
pub const LIQUID_SPEED: f32 = 0.02;
pub const WATER_DRAG: f32 = 0.8;
pub const WATER_SPRINT_DRAG: f32 = 0.9;
pub const WATER_VERTICAL_DRAG: f32 = 0.8;
pub const LAVA_DRAG: f32 = 0.5;
pub const WATER_GRAVITY: f32 = 0.005;
pub const LAVA_GRAVITY: f32 = 0.02;
pub const LIQUID_JUMP_ACCELERATION: f32 = 0.04;
pub const WATER_SINK_ACCELERATION: f32 = 0.04;
pub const WATER_FLOW_STRENGTH: f32 = 0.014;
pub const LAVA_FLOW_STRENGTH: f32 = 0.0035;
pub const FLOW_MIN_LENGTH: f32 = 1e-4;
pub const FALLING_FLOW_DOWN: f32 = 6.0;
pub const SWIM_PITCH_RATE: f32 = 0.06;
pub const SWIM_DIVE_RATE: f32 = 0.085;
pub const SWIM_DIVE_THRESHOLD: f32 = -0.2;
pub const SWIM_SURFACE_PROBE: f32 = 0.52;
pub const SWIM_SURFACE_LIQUID_PROBE: f32 = 0.42;
pub const SWIM_AMOUNT_STEP: f32 = 0.1;
pub const SWIM_WATER_GRACE_TICKS: u8 = 10;
pub const LIQUID_EXIT_STEP: f32 = 0.6;
pub const LIQUID_EXIT_VELOCITY: f32 = 0.3;
pub const CLIMB_SPEED: f32 = 0.2;
pub const LADDER_DEPTH: f32 = 0.8125;
pub const MAX_LIQUID_SCAN: i64 = 64;
