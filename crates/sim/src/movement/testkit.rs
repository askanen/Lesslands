use std::collections::HashMap;
use std::sync::LazyLock;

use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::player_auth_input::{
    InputFlag, InputFlags, InputMode, InteractionModel, PlayMode, PlayerAuthInput,
};
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::{BlockStates, FlatGenerator, Region};

use super::aabb::{Aabb, vec3};
use super::physics::{self, Body, Controls};
use super::world::{BlockQuery, Fluid, FluidKind, Shape, SolidBlocks};

pub type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Debug)]
pub struct TestWorld {
    pub floor_top: i32,
    pub loaded: i32,
    pub blocks: HashMap<BlockPos, Shape>,
    pub fluids: HashMap<BlockPos, Fluid>,
    pub climbables: HashMap<BlockPos, bool>,
}

impl TestWorld {
    pub fn flat() -> Self {
        Self {
            floor_top: 0,
            loaded: 256,
            blocks: HashMap::new(),
            fluids: HashMap::new(),
            climbables: HashMap::new(),
        }
    }

    pub fn set_fluid(&mut self, x: i32, y: i32, z: i32, fluid: Fluid) {
        self.fluids.insert(BlockPos::new(x, y, z), fluid);
    }

    pub fn pool(&mut self, min: (i32, i32, i32), max: (i32, i32, i32), kind: FluidKind) {
        for x in min.0..=max.0 {
            for y in min.1..=max.1 {
                for z in min.2..=max.2 {
                    self.set(x, y, z, Shape::Empty);
                    self.set_fluid(x, y, z, Fluid::source(kind));
                }
            }
        }
    }

    pub fn set_climbable(&mut self, x: i32, y: i32, z: i32) {
        self.climbables.insert(BlockPos::new(x, y, z), true);
    }

    fn loaded(&self, pos: BlockPos) -> bool {
        pos.x.abs() <= self.loaded && pos.z.abs() <= self.loaded
    }

    pub fn set(&mut self, x: i32, y: i32, z: i32, shape: Shape) {
        self.blocks.insert(BlockPos::new(x, y, z), shape);
    }

    pub fn slab() -> Shape {
        Shape::Box(Aabb::new(vec3(0.0, 0.0, 0.0), vec3(1.0, 0.5, 1.0)))
    }
}

impl BlockQuery for TestWorld {
    fn shape(&self, pos: BlockPos) -> Option<Shape> {
        if !self.loaded(pos) {
            return None;
        }
        if let Some(shape) = self.blocks.get(&pos) {
            return Some(*shape);
        }
        Some(if pos.y < self.floor_top {
            Shape::Full
        } else {
            Shape::Empty
        })
    }

    fn fluid(&self, pos: BlockPos) -> Option<Option<Fluid>> {
        self.loaded(pos).then(|| self.fluids.get(&pos).copied())
    }

    fn climbable(&self, pos: BlockPos) -> Option<bool> {
        self.loaded(pos)
            .then(|| self.climbables.get(&pos).copied().unwrap_or(false))
    }
}

pub struct Flat {
    pub solids: SolidBlocks,
    pub region: Region,
}

pub const SURFACE: f32 = -60.0;
pub const WALL_X: i32 = 6;
pub const FLAT_CHUNKS: i32 = 3;

fn build_flat() -> Result<Flat, Box<dyn std::error::Error>> {
    let states = BlockStates::vanilla()?;
    let generator = FlatGenerator::vanilla(&states)?;
    let mut region = Region::whole_world(1024);
    for x in -FLAT_CHUNKS..=FLAT_CHUNKS {
        for z in -FLAT_CHUNKS..=FLAT_CHUNKS {
            region.adopt(generator.generate(ChunkPos::new(x, z)))?;
        }
    }
    let stone = states.default_state("minecraft:stone").ok_or("stone")?;
    for z in -3..=3 {
        for y in -60..=-58 {
            let pos = BlockPos::new(WALL_X, y, z);
            region
                .chunk_mut(pos.chunk())
                .ok_or("wall chunk")?
                .set_block(pos.local_x(), y, pos.local_z(), stone)?;
        }
    }
    Ok(Flat {
        solids: SolidBlocks::from_states(&states),
        region,
    })
}

static FLAT: LazyLock<Option<Flat>> = LazyLock::new(|| build_flat().ok());

pub fn flat() -> Result<&'static Flat, &'static str> {
    FLAT.as_ref().ok_or("flat test world failed to build")
}

pub fn walk(yaw: f32) -> Controls {
    Controls {
        raw_move: Vec2 { x: 0.0, y: 1.0 },
        yaw,
        ..Controls::default()
    }
}

pub fn base_input(position: Vec3, tick: u64) -> PlayerAuthInput {
    PlayerAuthInput {
        pitch: 0.0,
        yaw: 0.0,
        position,
        move_vector: Vec2::default(),
        head_yaw: 0.0,
        input_flags: InputFlags::default(),
        input_mode: InputMode::Mouse,
        play_mode: PlayMode::Normal,
        interaction_model: InteractionModel::Crosshair,
        interact_pitch: 0.0,
        interact_yaw: 0.0,
        tick,
        delta: Vec3::default(),
        item_interaction: None,
        item_stack_request: None,
        block_actions: None,
        vehicle_rotation: None,
        client_predicted_vehicle: None,
        analogue_move_vector: Vec2::default(),
        camera_orientation: vec3(0.0, 0.0, 1.0),
        raw_move_vector: Vec2::default(),
    }
}

pub fn input_for(body: &Body, c: &Controls, tick: u64) -> PlayerAuthInput {
    let mut flags = InputFlags::default();
    for (on, flag) in [
        (c.sprint_start, InputFlag::StartSprinting),
        (c.sprint_stop, InputFlag::StopSprinting),
        (c.sneak_start, InputFlag::StartSneaking),
        (c.sneak_stop, InputFlag::StopSneaking),
        (c.sneak_down, InputFlag::SneakDown),
        (c.descend, InputFlag::DescendBlock),
        (c.jump_start, InputFlag::StartJumping),
        (c.jump_held, InputFlag::Jumping),
        (c.jump_held, InputFlag::JumpDown),
        (c.swim_start, InputFlag::StartSwimming),
        (c.swim_stop, InputFlag::StopSwimming),
        (c.crawl_start, InputFlag::StartCrawling),
        (c.crawl_stop, InputFlag::StopCrawling),
        (c.want_down, InputFlag::WantDown),
        (c.want_down_slow, InputFlag::WantDownSlow),
        (c.ascend, InputFlag::AscendBlock),
        (c.auto_jump_in_water, InputFlag::AutoJumpingInWater),
        (body.sprinting, InputFlag::Sprinting),
        (body.sneaking, InputFlag::Sneaking),
        (body.vertical_collision, InputFlag::VerticalCollision),
        (body.horizontal_collision, InputFlag::HorizontalCollision),
    ] {
        if on {
            flags.insert(flag);
        }
    }
    PlayerAuthInput {
        pitch: c.pitch,
        yaw: c.yaw,
        head_yaw: c.yaw,
        interact_yaw: c.yaw,
        input_flags: flags,
        delta: body.velocity,
        raw_move_vector: c.raw_move,
        move_vector: c.raw_move,
        analogue_move_vector: c.raw_move,
        ..base_input(body.network_position(), tick)
    }
}

pub struct ClientModel {
    pub body: Body,
    pub tick: u64,
}

impl ClientModel {
    pub fn new(feet: Vec3, tick: u64) -> Self {
        Self {
            body: Body::at_feet(feet),
            tick,
        }
    }

    pub fn acknowledge_spawn(&mut self) -> PlayerAuthInput {
        self.tick += 1;
        let mut input = input_for(&self.body, &Controls::default(), self.tick);
        input.input_flags.insert(InputFlag::HandledTeleport);
        input
    }

    pub fn next<W: BlockQuery + ?Sized>(&mut self, c: &Controls, world: &W) -> PlayerAuthInput {
        physics::step(&mut self.body, c, world);
        self.tick += 1;
        input_for(&self.body, c, self.tick)
    }
}

pub fn script(t: u64) -> Controls {
    let forward = Vec2 { x: 0.0, y: 1.0 };
    let mut c = Controls {
        yaw: -90.0,
        ..Controls::default()
    };
    match t {
        0..10 => {}
        10..40 => c.raw_move = forward,
        40..80 => {
            c.raw_move = forward;
            c.sprint_start = t == 40;
            c.jump_start = t == 55 || t == 70;
            c.jump_held = (55..58).contains(&t) || (70..73).contains(&t);
        }
        80..85 => c.sprint_stop = t == 80,
        85..120 => {
            c.raw_move = Vec2 { x: 1.0, y: 0.0 };
            c.sneak_start = t == 85;
            c.sneak_down = true;
            c.yaw = -90.0 + (t - 85) as f32 * 3.0;
        }
        120..200 => {
            c.sneak_stop = t == 120;
            c.raw_move = Vec2 { x: 0.6, y: 0.8 };
            c.yaw = 180.0 - (t - 120) as f32 * 4.5;
            c.jump_start = t.is_multiple_of(25);
            c.jump_held = t % 25 < 2;
        }
        _ => {
            c.raw_move = forward;
            c.yaw = -90.0;
        }
    }
    c
}
