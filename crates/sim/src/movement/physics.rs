use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::player_auth_input::{InputFlag, PlayerAuthInput};

use super::aabb::{Aabb, Axis, add, along, axis, clip, horizontal_sq, is_finite, neg, vec3};
use super::constants::*;
use super::world::{BlockQuery, for_each_box, intersects_any};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Controls {
    pub raw_move: Vec2,
    pub yaw: f32,
    pub sprint_start: bool,
    pub sprint_stop: bool,
    pub sneak_start: bool,
    pub sneak_stop: bool,
    pub sneak_down: bool,
    pub descend: bool,
    pub jump_start: bool,
    pub jump_held: bool,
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
            sprint_start: f.contains(InputFlag::StartSprinting),
            sprint_stop: f.contains(InputFlag::StopSprinting),
            sneak_start: f.contains(InputFlag::StartSneaking),
            sneak_stop: f.contains(InputFlag::StopSneaking),
            sneak_down: f.contains(InputFlag::SneakDown),
            descend: f.contains(InputFlag::DescendBlock),
            jump_start: f.contains(InputFlag::StartJumping),
            jump_held: f.contains(InputFlag::Jumping) || f.contains(InputFlag::JumpDown),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Body {
    pub bounds: Aabb,
    pub velocity: Vec3,
    pub on_ground: bool,
    pub sneaking: bool,
    pub sprinting: bool,
    pub jump_delay: u8,
    pub horizontal_collision: bool,
    pub vertical_collision: bool,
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

    pub fn eye_height(&self) -> f32 {
        if self.sneaking {
            SNEAKING_EYE_HEIGHT
        } else {
            STANDING_EYE_HEIGHT
        }
    }

    pub fn eye(&self) -> Vec3 {
        add(self.feet(), vec3(0.0, self.eye_height(), 0.0))
    }

    fn set_height(&mut self, height: f32) {
        self.bounds.max.y = self.bounds.min.y + height;
    }

    pub fn movement_speed(&self) -> f32 {
        if self.sprinting {
            MOVEMENT_SPEED * SPRINT_MULTIPLIER
        } else {
            MOVEMENT_SPEED
        }
    }
}

fn box_at(feet: Vec3, height: f32) -> Aabb {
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
    update_pose(b, c, world)?;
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
    let impulse = Vec2 {
        x: moving.x * IMPULSE_SCALE,
        y: moving.y * IMPULSE_SCALE,
    };
    move_relative(b, impulse, acceleration, c.yaw);
    if c.jump_start && b.on_ground && b.jump_delay == 0 {
        jump(b, c.yaw);
        b.jump_delay = JUMP_DELAY_TICKS;
    }
    let clamp = |v: f32| v.clamp(-MAX_AXIS_VELOCITY, MAX_AXIS_VELOCITY);
    b.velocity = vec3(
        clamp(b.velocity.x),
        clamp(b.velocity.y),
        clamp(b.velocity.z),
    );

    let retained = avoid_edge(b, world)?;
    let requested = b.velocity;
    let moved = move_with_collisions(b, world)?;
    let collide = |a: Axis| (axis(requested, a) - axis(moved, a)).abs() > COLLISION_EPSILON;
    let (cx, cy, cz) = (collide(Axis::X), collide(Axis::Y), collide(Axis::Z));
    b.on_ground = (cy && requested.y < 0.0) || (b.on_ground && !cy && requested.y == 0.0);
    b.horizontal_collision = cx || cz;
    b.vertical_collision = cy;

    let mut v = moved;
    if let Some(r) = retained {
        v.x = r.x;
        v.z = r.z;
    }
    if cx {
        v.x = 0.0;
    }
    if cy {
        v.y = 0.0;
    }
    if cz {
        v.z = 0.0;
    }
    v.y = (v.y - GRAVITY) * VERTICAL_DRAG;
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
    b.jump_delay = b.jump_delay.saturating_sub(1);
    Some(())
}

fn update_pose<W: BlockQuery + ?Sized>(b: &mut Body, c: &Controls, world: &W) -> Option<()> {
    let can_stand = |b: &Body| -> Option<bool> {
        if !b.sneaking {
            return Some(true);
        }
        let standing = Aabb::new(
            b.bounds.min,
            vec3(
                b.bounds.max.x,
                b.bounds.min.y + STANDING_HEIGHT,
                b.bounds.max.z,
            ),
        );
        intersects_any(world, &standing).map(|hit| !hit)
    };
    let sneaking = if c.sneak_start || (!c.sneak_stop && c.sneak_down) {
        true
    } else {
        b.sneaking && !can_stand(b)?
    };
    b.sneaking = sneaking;
    b.set_height(if sneaking {
        SNEAKING_HEIGHT
    } else {
        STANDING_HEIGHT
    });
    Some(())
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
    if b.sneaking || c.sneak_down || c.descend {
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

fn move_relative(b: &mut Body, impulse: Vec2, speed: f32, yaw: f32) {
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

fn sweep_axes<W: BlockQuery + ?Sized>(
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
