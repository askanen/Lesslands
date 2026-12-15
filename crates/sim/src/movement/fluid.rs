use std::f32::consts::PI;

use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_types::BlockPos;

use super::aabb::{Aabb, add, length, vec3};
use super::constants::*;
use super::physics::{Body, Controls, clamp_velocity, collide, move_relative};
use super::world::{BlockQuery, Fluid, FluidKind, Medium, Shape, intersects_any};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Contact {
    pub touching: bool,
    pub push: Vec3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Travel {
    pub kind: FluidKind,
    pub touching: bool,
    pub impulse: Vec2,
    pub stopped_swimming: bool,
}

const FACES: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

fn scale(v: Vec3, k: f32) -> Vec3 {
    vec3(v.x * k, v.y * k, v.z * k)
}

fn normalized(v: Vec3) -> Vec3 {
    let len = length(v);
    if len > FLOW_MIN_LENGTH {
        scale(v, 1.0 / len)
    } else {
        Vec3::default()
    }
}

fn inset(bounds: &Aabb, by: Vec3) -> Aabb {
    let mut min = add(bounds.min, by);
    let mut max = vec3(
        bounds.max.x - by.x,
        bounds.max.y - by.y,
        bounds.max.z - by.z,
    );
    for (lo, hi, a, b) in [
        (&mut min.x, &mut max.x, bounds.min.x, bounds.max.x),
        (&mut min.y, &mut max.y, bounds.min.y, bounds.max.y),
        (&mut min.z, &mut max.z, bounds.min.z, bounds.max.z),
    ] {
        if *lo > *hi {
            let mid = (a + b) * 0.5;
            *lo = mid;
            *hi = mid;
        }
    }
    Aabb::new(min, max)
}

fn reaches(area: &Aabb, pos: BlockPos, fluid: Fluid) -> bool {
    let bottom = pos.y as f32;
    area.max.y > bottom && area.min.y < bottom + fluid.height()
}

fn cells(lo: f32, hi: f32) -> (i32, i32) {
    (lo.floor() as i32, hi.floor() as i32)
}

fn count(ranges: [(i32, i32); 3]) -> i64 {
    ranges
        .iter()
        .map(|&(a, b)| (i64::from(b) - i64::from(a)).max(0))
        .fold(1i64, i64::saturating_mul)
}

fn closed<W: BlockQuery + ?Sized>(world: &W, pos: BlockPos) -> Option<bool> {
    Some(world.shape(pos)? == Shape::Full)
}

fn barrier<W: BlockQuery + ?Sized>(world: &W, pos: BlockPos) -> Option<bool> {
    Some(world.shape(pos)? != Shape::Empty)
}

fn same<W: BlockQuery + ?Sized>(
    world: &W,
    pos: BlockPos,
    kind: FluidKind,
) -> Option<Option<Fluid>> {
    Some(world.fluid(pos)?.filter(|f| f.kind == kind))
}

pub fn flow<W: BlockQuery + ?Sized>(world: &W, pos: BlockPos, fluid: Fluid) -> Option<Vec3> {
    let current = fluid.decay();
    let mut flow = Vec3::default();
    for (dx, dz) in FACES {
        let side = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
        let face = vec3(dx as f32, 0.0, dz as f32);
        if let Some(next) = same(world, side, fluid.kind)? {
            if !closed(world, pos)? && !closed(world, side)? {
                flow = add(flow, scale(face, (next.decay() - current) as f32));
            }
            continue;
        }
        if closed(world, pos)? || closed(world, side)? {
            continue;
        }
        let below = BlockPos::new(side.x, side.y - 1, side.z);
        if let Some(lower) = same(world, below, fluid.kind)? {
            flow = add(flow, scale(face, (lower.decay() - current + 8) as f32));
        }
    }
    if fluid.falling() {
        for (dx, dz) in FACES {
            let side = BlockPos::new(pos.x + dx, pos.y, pos.z + dz);
            let above = BlockPos::new(side.x, side.y + 1, side.z);
            if barrier(world, side)? || barrier(world, above)? {
                flow = normalized(flow);
                flow.y -= FALLING_FLOW_DOWN;
                break;
            }
        }
    }
    Some(normalized(flow))
}

pub fn touching<W: BlockQuery + ?Sized>(
    world: &W,
    bounds: &Aabb,
    kind: FluidKind,
) -> Option<Contact> {
    let (by, strength) = match kind {
        FluidKind::Water => (WATER_CONTACT_INSET, WATER_FLOW_STRENGTH),
        FluidKind::Lava => (LAVA_CONTACT_INSET, LAVA_FLOW_STRENGTH),
    };
    let area = inset(bounds, by);
    let ranges = [
        cells(area.min.x, area.max.x + 1.0),
        cells(area.min.y, area.max.y + 1.0),
        cells(area.min.z, area.max.z + 1.0),
    ];
    if !(0..=MAX_LIQUID_SCAN).contains(&count(ranges)) {
        return None;
    }
    let [(x0, x1), (y0, y1), (z0, z1)] = ranges;
    let mut contact = Contact::default();
    let mut sum = Vec3::default();
    for x in x0..x1 {
        for y in y0..y1 {
            for z in z0..z1 {
                let pos = BlockPos::new(x, y, z);
                let Some(fluid) = same(world, pos, kind)? else {
                    continue;
                };
                if !reaches(&area, pos, fluid) {
                    continue;
                }
                contact.touching = true;
                sum = add(sum, flow(world, pos, fluid)?);
            }
        }
    }
    let len = length(sum);
    if len >= FLOW_MIN_LENGTH {
        contact.push = scale(sum, strength / len);
    }
    Some(contact)
}

pub fn any_liquid<W: BlockQuery + ?Sized>(world: &W, area: &Aabb) -> Option<bool> {
    let ranges = [
        cells(area.min.x, area.max.x.ceil()),
        cells(area.min.y, area.max.y.ceil()),
        cells(area.min.z, area.max.z.ceil()),
    ];
    if !(0..=MAX_LIQUID_SCAN).contains(&count(ranges)) {
        return None;
    }
    let [(x0, x1), (y0, y1), (z0, z1)] = ranges;
    for x in x0..x1 {
        for z in z0..z1 {
            for y in y0..y1 {
                let pos = BlockPos::new(x, y, z);
                if world.fluid(pos)?.is_some_and(|f| reaches(area, pos, f)) {
                    return Some(true);
                }
            }
        }
    }
    Some(false)
}

fn cell_at(x: f32, y: f32, z: f32) -> BlockPos {
    BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32)
}

pub fn eye_fluid<W: BlockQuery + ?Sized>(world: &W, body: &Body) -> Option<Option<FluidKind>> {
    let feet = body.feet();
    let eye = feet.y + body.eye_height();
    let pos = cell_at(feet.x, eye, feet.z);
    let fluid = world.fluid(pos)?;
    Some(
        fluid
            .filter(|f| eye < pos.y as f32 + f.height())
            .map(|f| f.kind),
    )
}

pub fn mc_sin(value: f32) -> f32 {
    let index = (value * SINE_TABLE_SCALE) as i32 as u16;
    (f64::from(index) * std::f64::consts::PI * 2.0 / 65536.0).sin() as f32
}

fn is_air<W: BlockQuery + ?Sized>(world: &W, pos: BlockPos) -> Option<bool> {
    Some(world.fluid(pos)?.is_none() && world.shape(pos)? == Shape::Empty)
}

fn steer_swim<W: BlockQuery + ?Sized>(
    b: &mut Body,
    c: &Controls,
    world: &W,
    rising: bool,
) -> Option<()> {
    if !b.swimming || rising {
        return Some(());
    }
    let target = -mc_sin(c.pitch * PI / 180.0);
    let rate = if target < SWIM_DIVE_THRESHOLD {
        SWIM_DIVE_RATE
    } else {
        SWIM_PITCH_RATE
    };
    if target > 0.0 && !c.want_down_slow && !c.sinking() {
        let feet = b.feet();
        if is_air(world, cell_at(feet.x, feet.y + SWIM_SURFACE_PROBE, feet.z))?
            && world
                .fluid(cell_at(feet.x, feet.y + SWIM_SURFACE_LIQUID_PROBE, feet.z))?
                .is_none()
        {
            b.velocity.y = 0.0;
            return Some(());
        }
    }
    b.velocity.y += (target - b.velocity.y) * rate;
    Some(())
}

pub(super) fn travel<W: BlockQuery + ?Sized>(
    b: &mut Body,
    c: &Controls,
    world: &W,
    t: Travel,
) -> Option<()> {
    let start_y = b.bounds.min.y;
    let water = t.kind == FluidKind::Water;
    let rising = c.rising();
    if water {
        if c.want_down || c.want_down_slow || c.sinking() {
            b.velocity.y -= WATER_SINK_ACCELERATION;
        }
        steer_swim(b, c, world, rising)?;
    }
    if rising {
        let blending = b.swim_amount > 0.0 && b.swim_amount < 1.0;
        if blending || (water && b.swimming && !t.touching) {
            b.velocity.y = 0.0;
        } else {
            b.velocity.y += LIQUID_JUMP_ACCELERATION;
        }
    }
    move_relative(b, t.impulse, LIQUID_SPEED, c.yaw);
    clamp_velocity(b);
    let hit = collide(b, world)?;
    let mut v = hit.moved;
    hit.clear_blocked(&mut v);
    if water {
        let drag = if b.sprinting || t.stopped_swimming {
            WATER_SPRINT_DRAG
        } else {
            WATER_DRAG
        };
        v.x *= drag;
        v.y *= WATER_VERTICAL_DRAG;
        v.z *= drag;
        if !b.swimming {
            v.y -= WATER_GRAVITY;
        }
    } else {
        v = scale(v, LAVA_DRAG);
        v.y -= LAVA_GRAVITY;
    }
    if hit.x || hit.z {
        let raised = vec3(v.x, v.y + LIQUID_EXIT_STEP + start_y - b.bounds.min.y, v.z);
        let probe = b.bounds.offset(raised);
        if !intersects_any(world, &probe)? && !any_liquid(world, &probe)? {
            v.y = LIQUID_EXIT_VELOCITY;
        }
    }
    b.velocity = v;
    b.medium = if water { Medium::Water } else { Medium::Lava };
    Some(())
}

#[cfg(test)]
mod tests;
