use lesslands_types::BlockPos;

use crate::movement::aabb::{horizontal_sq, sub};
use crate::movement::constants::{JUMP_DELAY_TICKS, MAX_AXIS_VELOCITY};
use crate::movement::fluid;
use crate::movement::physics::Body;
use crate::movement::world::{BlockQuery, FluidKind, Medium, Shape};

use super::fall::FallTracker;
use super::hunger::{JUMP_EXHAUSTION, SPRINT_EXHAUSTION_PER_BLOCK, SPRINT_JUMP_EXHAUSTION};

pub const MAX_PENDING_DISTANCE: f32 = 1.0e4;
const SUPPORT_PROBE: f32 = 1e-3;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Motion {
    pub sprinted: f32,
    pub jumps: u32,
    pub sprint_jumps: u32,
    pub landing: Option<f32>,
    pub in_water: bool,
}

impl Motion {
    pub fn exhaustion(&self) -> f32 {
        self.sprinted * SPRINT_EXHAUSTION_PER_BLOCK
            + self.jumps as f32 * JUMP_EXHAUSTION
            + self.sprint_jumps as f32 * SPRINT_JUMP_EXHAUSTION
    }
}

fn on_climbable_block<W: BlockQuery + ?Sized>(after: &Body, world: &W) -> bool {
    let feet = after.feet();
    let below = BlockPos::new(
        feet.x.floor() as i32,
        (feet.y - SUPPORT_PROBE).floor() as i32,
        feet.z.floor() as i32,
    );
    world.climbable(below) == Some(true) && world.shape(below) == Some(Shape::Full)
}

fn landing_medium<W: BlockQuery + ?Sized>(before: &Body, after: &Body, world: &W) -> Medium {
    if after.medium != Medium::Air || !after.on_ground || before.on_ground {
        return after.medium;
    }
    if on_climbable_block(after, world) {
        return Medium::Climbable;
    }
    for (kind, medium) in [
        (FluidKind::Water, Medium::Water),
        (FluidKind::Lava, Medium::Lava),
    ] {
        if fluid::touching(world, &after.bounds, kind).is_some_and(|c| c.touching) {
            return medium;
        }
    }
    Medium::Air
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MotionTracker {
    fall: FallTracker,
    pending: Motion,
}

impl MotionTracker {
    pub fn record<W: BlockQuery + ?Sized>(&mut self, before: &Body, after: &Body, world: &W) {
        let medium = landing_medium(before, after, world);
        let p = &mut self.pending;
        if after.jump_delay == JUMP_DELAY_TICKS.saturating_sub(1) && JUMP_DELAY_TICKS > 0 {
            if after.sprinting {
                p.sprint_jumps = p.sprint_jumps.saturating_add(1);
            } else {
                p.jumps = p.jumps.saturating_add(1);
            }
        }
        if after.sprinting && after.on_ground {
            let moved = horizontal_sq(sub(after.feet(), before.feet())).sqrt();
            if moved.is_finite() {
                p.sprinted =
                    (p.sprinted + moved.min(2.0 * MAX_AXIS_VELOCITY)).min(MAX_PENDING_DISTANCE);
            }
        }
        p.in_water |= after.in_water || medium == Medium::Water;
        if let Some(distance) =
            self.fall
                .observe(before.feet().y, after.feet().y, after.on_ground, medium)
        {
            p.landing = Some(p.landing.map_or(distance, |d| d.max(distance)));
        }
    }

    pub fn fall_distance(&self, feet_y: f32) -> f32 {
        self.fall.distance(feet_y)
    }

    pub fn reset_fall(&mut self) {
        self.fall.reset();
        self.pending.landing = None;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn take(&mut self) -> Motion {
        std::mem::take(&mut self.pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movement::aabb::vec3;
    use crate::movement::physics::{Controls, step};
    use crate::movement::testkit::TestWorld;
    use crate::movement::world::FluidKind;

    fn run(tracker: &mut MotionTracker, body: &mut Body, controls: &Controls, world: &TestWorld) {
        let before = *body;
        let _ = step(body, controls, world);
        tracker.record(&before, body, world);
    }

    #[test]
    fn falling_ten_blocks_lands_ten_blocks() {
        let world = TestWorld::flat();
        let mut body = Body::at_feet(vec3(0.5, 10.0, 0.5));
        let mut tracker = MotionTracker::default();
        for _ in 0..60 {
            run(&mut tracker, &mut body, &Controls::default(), &world);
        }
        assert!(body.on_ground);
        let motion = tracker.take();
        assert_eq!(motion.landing, Some(10.0));
        assert_eq!(super::super::fall_damage(10.0), 7.0);
        assert_eq!(tracker.take(), Motion::default());
    }

    #[test]
    fn falling_into_water_deals_nothing_even_when_shallow() {
        for bottom in [-3, -1] {
            let mut world = TestWorld::flat();
            world.pool((-3, bottom, -3), (3, -1, 3), FluidKind::Water);
            let mut body = Body::at_feet(vec3(0.5, 20.0, 0.5));
            let mut tracker = MotionTracker::default();
            let mut landed = false;
            for _ in 0..120 {
                run(&mut tracker, &mut body, &Controls::default(), &world);
                landed |= body.on_ground;
            }
            assert!(
                landed && body.feet().y == bottom as f32,
                "{:?}",
                body.feet()
            );
            let motion = tracker.take();
            assert_eq!(motion.landing, None, "bottom {bottom}");
            assert!(motion.in_water);
            assert_eq!(tracker.fall_distance(body.feet().y), 0.0);
        }
    }

    #[test]
    fn climbing_resets_the_fall() {
        let mut world = TestWorld::flat();
        for y in 0..12 {
            world.set_climbable(0, y, 0);
        }
        let mut body = Body::at_feet(vec3(0.5, 11.0, 0.5));
        let mut tracker = MotionTracker::default();
        for _ in 0..200 {
            run(&mut tracker, &mut body, &Controls::default(), &world);
        }
        assert!(body.on_ground);
        assert_eq!(tracker.take().landing, None);
    }

    #[test]
    fn landing_on_scaffolding_deals_nothing() {
        let mut world = TestWorld::flat();
        world.set(0, 0, 0, crate::movement::world::Shape::Full);
        world.set_climbable(0, 0, 0);
        let mut body = Body::at_feet(vec3(0.5, 12.0, 0.5));
        let mut tracker = MotionTracker::default();
        for _ in 0..60 {
            run(&mut tracker, &mut body, &Controls::default(), &world);
        }
        assert!(body.on_ground && body.feet().y == 1.0);
        assert_eq!(tracker.take().landing, None);
        world.climbables.clear();
        let mut body = Body::at_feet(vec3(0.5, 12.0, 0.5));
        for _ in 0..60 {
            run(&mut tracker, &mut body, &Controls::default(), &world);
        }
        assert_eq!(tracker.take().landing, Some(11.0));
    }

    #[test]
    fn jumps_and_sprints_are_counted() {
        let world = TestWorld::flat();
        let mut body = Body::at_feet(vec3(0.5, 0.0, 0.5));
        body.on_ground = true;
        let mut tracker = MotionTracker::default();
        let jump = Controls {
            jump_start: true,
            jump_held: true,
            ..Controls::default()
        };
        run(&mut tracker, &mut body, &jump, &world);
        for _ in 0..20 {
            run(&mut tracker, &mut body, &Controls::default(), &world);
        }
        let motion = tracker.take();
        assert_eq!((motion.jumps, motion.sprint_jumps), (1, 0));
        assert!(motion.landing.is_some_and(|d| d < 1.3));
        let sprint = Controls {
            raw_move: lesslands_proto::packets::common::Vec2 { x: 0.0, y: 1.0 },
            sprint_start: true,
            ..Controls::default()
        };
        for _ in 0..40 {
            run(&mut tracker, &mut body, &sprint, &world);
        }
        let motion = tracker.take();
        assert!(motion.sprinted > 5.0, "{}", motion.sprinted);
        assert_eq!(motion.jumps, 0);
        assert!((motion.exhaustion() - motion.sprinted * 0.1).abs() < 1e-5);
    }
}
