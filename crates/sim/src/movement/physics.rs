use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::player_auth_input::{InputFlag, PlayerAuthInput};
use lesslands_types::BlockPos;

use super::aabb::{Aabb, Axis, add, along, axis, clip, horizontal_sq, is_finite, neg, vec3};
use super::constants::*;
use super::fluid;
use super::pose;
use super::world::{BlockQuery, FluidKind, Medium, for_each_box, intersects_any};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Controls {
    pub raw_move: Vec2,
    pub yaw: f32,
    pub pitch: f32,
    pub sprint_start: bool,
    pub sprint_stop: bool,
    pub sneak_start: bool,
    pub sneak_stop: bool,
    pub sneak_down: bool,
    pub descend: bool,
    pub jump_start: bool,
    pub jump_held: bool,
    pub swim_start: bool,
    pub swim_stop: bool,
    pub crawl_start: bool,
    pub crawl_stop: bool,
    pub want_down: bool,
    pub want_down_slow: bool,
    pub ascend: bool,
    pub auto_jump_in_water: bool,
}

fn finite_or_zero(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

impl Controls {
    pub fn from_input(input: &PlayerAuthInput) -> Self {
        let f = input.input_flags;
        Self {
            raw_move: Vec2 {
                x: finite_or_zero(input.raw_move_vector.x),
                y: finite_or_zero(input.raw_move_vector.y),
            },
            yaw: finite_or_zero(input.yaw),
            pitch: finite_or_zero(input.pitch),
            sprint_start: f.contains(InputFlag::StartSprinting),
            sprint_stop: f.contains(InputFlag::StopSprinting),
            sneak_start: f.contains(InputFlag::StartSneaking),
            sneak_stop: f.contains(InputFlag::StopSneaking),
            sneak_down: f.contains(InputFlag::SneakDown),
            descend: f.contains(InputFlag::DescendBlock),
            jump_start: f.contains(InputFlag::StartJumping),
            jump_held: f.contains(InputFlag::Jumping) || f.contains(InputFlag::JumpDown),
            swim_start: f.contains(InputFlag::StartSwimming),
            swim_stop: f.contains(InputFlag::StopSwimming),
            crawl_start: f.contains(InputFlag::StartCrawling),
            crawl_stop: f.contains(InputFlag::StopCrawling),
            want_down: f.contains(InputFlag::WantDown),
            want_down_slow: f.contains(InputFlag::WantDownSlow),
            ascend: f.contains(InputFlag::AscendBlock),
            auto_jump_in_water: f.contains(InputFlag::AutoJumpingInWater),
        }
    }

    pub fn rising(&self) -> bool {
        self.jump_held || self.auto_jump_in_water || self.ascend
    }

    pub fn sinking(&self) -> bool {
        self.descend || self.sneak_down
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Body {
    pub bounds: Aabb,
    pub velocity: Vec3,
    pub on_ground: bool,
    pub sneaking: bool,
    pub crawling: bool,
    pub swimming: bool,
    pub sprinting: bool,
    pub jump_delay: u8,
    pub horizontal_collision: bool,
    pub vertical_collision: bool,
    pub swim_amount: f32,
    pub swim_grace: u8,
    pub in_water: bool,
    pub medium: Medium,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    Moved,
    Frozen,
}

impl Body {
    pub fn at_feet(feet: Vec3) -> Self {
        Self {
            bounds: box_at(feet, STANDING_HEIGHT),
            ..Self::default()
        }
    }

    pub fn feet(&self) -> Vec3 {
        let b = &self.bounds;
        vec3(
            (b.min.x + b.max.x) * 0.5,
            b.min.y,
            (b.min.z + b.max.z) * 0.5,
        )
    }

    pub fn network_position(&self) -> Vec3 {
        add(self.feet(), vec3(0.0, PLAYER_HEIGHT_OFFSET, 0.0))
    }

    pub fn swim_pose(&self) -> bool {
        self.swimming && (self.in_water || self.swim_grace > 0)
    }

    pub fn compact(&self) -> bool {
        self.swim_pose() || self.crawling
    }

    pub fn pose_height(&self) -> f32 {
        if self.compact() {
            CRAWLING_HEIGHT
        } else if self.sneaking {
            SNEAKING_HEIGHT
        } else {
            STANDING_HEIGHT
        }
    }

    pub fn eye_height(&self) -> f32 {
        if self.compact() {
            COMPACT_EYE_HEIGHT
        } else if self.sneaking {
            SNEAKING_EYE_HEIGHT
        } else {
            EYE_HEIGHT
        }
    }

    pub fn fit_height(&mut self) {
        self.bounds.max.y = self.bounds.min.y + self.pose_height();
    }

    pub fn movement_speed(&self) -> f32 {
        if self.sprinting {
            MOVEMENT_SPEED * SPRINT_MULTIPLIER
        } else {
            MOVEMENT_SPEED
        }
    }
}

pub(super) fn box_at(feet: Vec3, height: f32) -> Aabb {
    let half = PLAYER_WIDTH * 0.5;
    Aabb::new(
        vec3(feet.x - half, feet.y, feet.z - half),
        vec3(feet.x + half, feet.y + height, feet.z + half),
    )
}

pub fn step<W: BlockQuery + ?Sized>(
    body: &mut Body,
    controls: &Controls,
    world: &W,
) -> StepOutcome {
    let before = *body;
    match advance(body, controls, world).filter(|()| is_finite_body(body)) {
        Some(()) => StepOutcome::Moved,
        None => {
            *body = before;
            body.velocity = Vec3::default();
            StepOutcome::Frozen
        }
    }
}

fn is_finite_body(b: &Body) -> bool {
    is_finite(b.bounds.min) && is_finite(b.bounds.max) && is_finite(b.velocity)
}

fn advance<W: BlockQuery + ?Sized>(b: &mut Body, c: &Controls, world: &W) -> Option<()> {
    let stopped_swimming = pose::apply_input(b, c, world)?;
    let moving = processed_move(b, c);
    update_sprint(b, c, moving);
    if !c.jump_held {
        b.jump_delay = 0;
    }
    let floor = |v: f32| if v.abs() < VELOCITY_FLOOR { 0.0 } else { v };
    b.velocity = vec3(
        floor(b.velocity.x),
        floor(b.velocity.y),
        floor(b.velocity.z),
    );
    let immersion = pose::observe(b, world)?;
    let impulse = Vec2 {
        x: moving.x * IMPULSE_SCALE,
        y: moving.y * IMPULSE_SCALE,
    };
    let water_travel =
        immersion.water.touching || (b.swimming && b.swim_grace > 0 && !immersion.lava.touching);
    if water_travel {
        b.velocity = add(b.velocity, immersion.water.push);
        fluid::travel(
            b,
            c,
            world,
            fluid::Travel {
                kind: FluidKind::Water,
                touching: immersion.water.touching,
                impulse,
                stopped_swimming,
            },
        )?;
    } else if immersion.lava.touching {
        b.velocity = add(b.velocity, immersion.lava.push);
        fluid::travel(
            b,
            c,
            world,
            fluid::Travel {
                kind: FluidKind::Lava,
                touching: true,
                impulse,
                stopped_swimming,
            },
        )?;
    } else {
        walk(b, c, world, impulse)?;
    }
    pose::settle(b, immersion.water.touching, world)?;
    b.jump_delay = b.jump_delay.saturating_sub(1);
    Some(())
}

pub(super) fn clamp_velocity(b: &mut Body) {
    let clamp = |v: f32| v.clamp(-MAX_AXIS_VELOCITY, MAX_AXIS_VELOCITY);
    b.velocity = vec3(
        clamp(b.velocity.x),
        clamp(b.velocity.y),
        clamp(b.velocity.z),
    );
}

pub(super) fn climbable_at_feet<W: BlockQuery + ?Sized>(world: &W, b: &Body) -> Option<bool> {
    let feet = b.feet();
    world.climbable(BlockPos::new(
        feet.x.floor() as i32,
        feet.y.floor() as i32,
        feet.z.floor() as i32,
    ))
}

fn walk<W: BlockQuery + ?Sized>(
    b: &mut Body,
    c: &Controls,
    world: &W,
    impulse: Vec2,
) -> Option<()> {
    let friction = DEFAULT_FRICTION;
    let (drag, acceleration) = if b.on_ground {
        let ratio = (AIR_DRAG * DEFAULT_FRICTION) / (friction * AIR_DRAG);
        (
            AIR_DRAG * friction,
            b.movement_speed() * ratio * ratio * ratio,
        )
    } else if b.sprinting {
        (AIR_DRAG, SPRINT_AIR_SPEED)
    } else {
        (AIR_DRAG, WALK_AIR_SPEED)
    };
    move_relative(b, impulse, acceleration, c.yaw);
    let climbable = climbable_at_feet(world, b)?;
    if climbable && (c.rising() || c.jump_start) {
        b.velocity.y = CLIMB_SPEED;
    } else if c.jump_start && b.on_ground && b.jump_delay == 0 {
        jump(b, c.yaw);
        b.jump_delay = JUMP_DELAY_TICKS;
    }
    if climbable {
        b.velocity.y = b.velocity.y.max(-CLIMB_SPEED);
        if b.sneaking && b.velocity.y < 0.0 {
            b.velocity.y = 0.0;
        }
    }
    clamp_velocity(b);
    if !is_finite(b.velocity) {
        return None;
    }

    let retained = avoid_edge(b, world)?;
    let hit = collide(b, world)?;
    let mut v = hit.moved;
    if let Some(r) = retained {
        v.x = r.x;
        v.z = r.z;
    }
    hit.clear_blocked(&mut v);
    let auto_climb = (hit.x || hit.z) && climbable_at_feet(world, b)?;
    if auto_climb {
        v.y = CLIMB_SPEED;
    } else {
        v.y = (v.y - GRAVITY) * VERTICAL_DRAG;
    }
    let damp = |v: f32| {
        if v.abs() <= COLLISION_EPSILON {
            0.0
        } else {
            v * drag
        }
    };
    v.x = damp(v.x);
    v.z = damp(v.z);
    b.velocity = v;
    b.medium = if climbable || auto_climb {
        Medium::Climbable
    } else {
        Medium::Air
    };
    Some(())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Hit {
    pub moved: Vec3,
    pub x: bool,
    pub y: bool,
    pub z: bool,
}

impl Hit {
    pub(super) fn clear_blocked(&self, v: &mut Vec3) {
        if self.x {
            v.x = 0.0;
        }
        if self.y {
            v.y = 0.0;
        }
        if self.z {
            v.z = 0.0;
        }
    }
}

pub(super) fn collide<W: BlockQuery + ?Sized>(b: &mut Body, world: &W) -> Option<Hit> {
    if !is_finite(b.velocity) {
        return None;
    }
    let requested = b.velocity;
    let moved = move_with_collisions(b, world)?;
    let blocked = |a: Axis| (axis(requested, a) - axis(moved, a)).abs() > COLLISION_EPSILON;
    let hit = Hit {
        moved,
        x: blocked(Axis::X),
        y: blocked(Axis::Y),
        z: blocked(Axis::Z),
    };
    b.on_ground = (hit.y && requested.y < 0.0) || (b.on_ground && !hit.y && requested.y == 0.0);
    b.horizontal_collision = hit.x || hit.z;
    b.vertical_collision = hit.y;
    Some(hit)
}

fn processed_move(b: &Body, c: &Controls) -> Vec2 {
    let mut m = c.raw_move;
    let length_sq = m.y * m.y + m.x * m.x;
    if length_sq > 1.0 {
        let length = length_sq.sqrt();
        m = Vec2 {
            x: m.x / length,
            y: m.y / length,
        };
    }
    let slowed = b.sneaking || b.crawling || c.sneak_down || c.descend;
    if slowed && !b.swimming && !b.in_water {
        m = Vec2 {
            x: m.x * SNEAK_IMPULSE,
            y: m.y * SNEAK_IMPULSE,
        };
    }
    m
}

fn update_sprint(b: &mut Body, c: &Controls, m: Vec2) {
    let length = (m.x * m.x + m.y * m.y).sqrt();
    let keeps = m.y > 0.0 && length >= SPRINT_MIN_IMPULSE && m.x.abs() <= SPRINT_MIN_IMPULSE;
    b.sprinting = if c.sprint_stop || b.sneaking || !keeps {
        false
    } else {
        b.sprinting || (c.sprint_start && m.y >= SPRINT_MIN_IMPULSE)
    };
}

pub(super) fn move_relative(b: &mut Body, impulse: Vec2, speed: f32, yaw: f32) {
    let force_sq = impulse.y * impulse.y + impulse.x * impulse.x;
    if force_sq < MIN_IMPULSE_SQ {
        return;
    }
    let factor = speed / force_sq.sqrt().max(1.0);
    let strafe = impulse.x * factor;
    let forward = impulse.y * factor;
    let radians = yaw * DEGREES_TO_RADIANS;
    let (sin, cos) = (radians.sin(), radians.cos());
    b.velocity.x += strafe * cos - forward * sin;
    b.velocity.z += strafe * sin + forward * cos;
}

fn table_sine(index: i32) -> f32 {
    (f32::from(index as u16) / SINE_TABLE_SCALE).sin()
}

fn jump(b: &mut Body, yaw: f32) {
    b.velocity.y = b.velocity.y.max(JUMP_VELOCITY);
    if b.sprinting {
        let radians = yaw * DEGREES_TO_RADIANS;
        let sin = table_sine((radians * SINE_TABLE_SCALE) as i32);
        let cos = table_sine((radians * SINE_TABLE_SCALE + SINE_TABLE_QUARTER) as i32);
        b.velocity.x -= sin * SPRINT_JUMP_BOOST;
        b.velocity.z += cos * SPRINT_JUMP_BOOST;
    }
}

fn avoid_edge<W: BlockQuery + ?Sized>(b: &mut Body, world: &W) -> Option<Option<Vec3>> {
    if !b.sneaking || !b.on_ground {
        return Some(None);
    }
    let probe = b.bounds.shrink_horizontal(EDGE_MARGIN);
    let unsupported = |x: f32, z: f32| -> Option<bool> {
        intersects_any(world, &probe.offset(vec3(x, -EDGE_PROBE_DEPTH, z))).map(|hit| !hit)
    };
    let toward_zero = |v: f32| {
        if (-EDGE_STEP..EDGE_STEP).contains(&v) {
            0.0
        } else if v > 0.0 {
            v - EDGE_STEP
        } else {
            v + EDGE_STEP
        }
    };
    let (mut x, mut z) = (b.velocity.x, b.velocity.z);
    let mut i = 0;
    while x != 0.0 && i < MAX_EDGE_ITERATIONS && unsupported(x, 0.0)? {
        x = toward_zero(x);
        i += 1;
    }
    if i == MAX_EDGE_ITERATIONS {
        x = 0.0;
    }
    i = 0;
    while z != 0.0 && i < MAX_EDGE_ITERATIONS && unsupported(0.0, z)? {
        z = toward_zero(z);
        i += 1;
    }
    if i == MAX_EDGE_ITERATIONS {
        z = 0.0;
    }
    i = 0;
    while x != 0.0 && z != 0.0 && i < MAX_EDGE_ITERATIONS && unsupported(x, z)? {
        x = toward_zero(x);
        z = toward_zero(z);
        i += 1;
    }
    if i == MAX_EDGE_ITERATIONS {
        x = 0.0;
        z = 0.0;
    }
    let mut retained = b.velocity;
    if x.abs() <= COLLISION_EPSILON {
        retained.x = 0.0;
    }
    if z.abs() <= COLLISION_EPSILON {
        retained.z = 0.0;
    }
    b.velocity.x = x;
    b.velocity.z = z;
    Some(Some(retained))
}

fn sweep<W: BlockQuery + ?Sized>(
    world: &W,
    moving: &Aabb,
    velocity: Vec3,
    below_top: Option<f32>,
) -> Option<Vec3> {
    let mut v = velocity;
    for_each_box(world, &moving.stretch(velocity), |block| {
        if below_top.is_none_or(|top| block.min.y < top) {
            v = clip(block, moving, v);
        }
    })?;
    Some(v)
}

pub(crate) fn sweep_axes<W: BlockQuery + ?Sized>(
    world: &W,
    start: Aabb,
    velocity: Vec3,
) -> Option<(Aabb, Vec3)> {
    let mut bounds = start;
    let mut total = vec3(0.0, 0.0, 0.0);
    for a in [Axis::Y, Axis::X, Axis::Z] {
        let d = sweep(world, &bounds, along(a, axis(velocity, a)), None)?;
        bounds = bounds.offset(d);
        total = add(total, d);
    }
    Some((bounds, total))
}

fn try_step<W: BlockQuery + ?Sized>(
    world: &W,
    start: Aabb,
    velocity: Vec3,
) -> Option<Option<(Aabb, Vec3)>> {
    let top = Some(start.max.y);
    let up = sweep(world, &start, vec3(0.0, STEP_HEIGHT, 0.0), top)?;
    let mut bounds = start.offset(up);
    let mut total = up;
    for d in [
        vec3(velocity.x, 0.0, 0.0),
        vec3(0.0, 0.0, velocity.z),
        neg(up),
    ] {
        let moved = sweep(world, &bounds, d, top)?;
        bounds = bounds.offset(moved);
        total = add(total, moved);
    }
    if intersects_any(world, &bounds)? {
        return Some(None);
    }
    Some(Some((bounds, total)))
}

fn move_with_collisions<W: BlockQuery + ?Sized>(b: &mut Body, world: &W) -> Option<Vec3> {
    let start = b.bounds;
    let requested = b.velocity;
    let (mut bounds, mut moved) = sweep_axes(world, start, requested)?;
    let hit = |a: Axis| axis(requested, a) != axis(moved, a);
    let grounded = b.on_ground || (hit(Axis::Y) && requested.y < 0.0);
    if grounded
        && (hit(Axis::X) || hit(Axis::Z))
        && let Some((stepped, step_moved)) = try_step(world, start, requested)?
        && horizontal_sq(moved) < horizontal_sq(step_moved)
    {
        bounds = stepped;
        moved = step_moved;
    }
    b.bounds = bounds;
    Some(moved)
}

#[cfg(test)]
mod tests;
