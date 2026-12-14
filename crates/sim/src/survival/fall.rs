use lesslands_types::BlockPos;

use crate::movement::aabb::Aabb;
use crate::movement::world::{BlockQuery, Medium};

pub const SAFE_FALL: f32 = 3.0;
pub const MIN_FALL_EXCESS: f32 = 0.5;
pub const FALL_TOLERANCE: f32 = 1e-3;
pub const MAX_FALL_DISTANCE: f32 = 4096.0;
pub const MEDIUM_MARGIN: f32 = 1e-3;
pub const MAX_MEDIUM_SCAN: i64 = 64;

pub fn fall_damage(distance: f32) -> f32 {
    if distance.is_nan() {
        return 0.0;
    }
    let excess = distance.min(MAX_FALL_DISTANCE) - SAFE_FALL;
    if excess < MIN_FALL_EXCESS {
        0.0
    } else {
        (excess - FALL_TOLERANCE).ceil().max(1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FallTracker {
    peak: Option<f32>,
}

impl FallTracker {
    pub fn distance(&self, feet_y: f32) -> f32 {
        self.peak
            .map_or(0.0, |peak| (peak - feet_y).clamp(0.0, MAX_FALL_DISTANCE))
    }

    pub fn reset(&mut self) {
        self.peak = None;
    }

    pub fn observe(
        &mut self,
        before_y: f32,
        after_y: f32,
        on_ground: bool,
        medium: Medium,
    ) -> Option<f32> {
        if medium != Medium::Air || !before_y.is_finite() || !after_y.is_finite() {
            self.peak = None;
            return None;
        }
        if on_ground {
            let peak = self.peak.unwrap_or(before_y);
            self.peak = None;
            let distance = (peak - after_y).clamp(0.0, MAX_FALL_DISTANCE);
            return (distance > 0.0).then_some(distance);
        }
        let start = self.peak.unwrap_or(before_y);
        self.peak = Some(start.max(after_y));
        None
    }
}

pub fn medium_of<W: BlockQuery + ?Sized>(world: &W, bounds: &Aabb) -> Medium {
    let lo = |v: f32| (v + MEDIUM_MARGIN).floor() as i32;
    let hi = |v: f32| (v - MEDIUM_MARGIN).floor() as i32;
    let (x0, x1) = (lo(bounds.min.x), hi(bounds.max.x));
    let (y0, y1) = (lo(bounds.min.y), hi(bounds.max.y));
    let (z0, z1) = (lo(bounds.min.z), hi(bounds.max.z));
    let span = |a: i32, b: i32| i64::from(b) - i64::from(a) + 1;
    let count = span(x0, x1)
        .saturating_mul(span(y0, y1))
        .saturating_mul(span(z0, z1));
    if !(1..=MAX_MEDIUM_SCAN).contains(&count) {
        return Medium::Air;
    }
    let mut climbing = false;
    for x in x0..=x1 {
        for z in z0..=z1 {
            for y in y0..=y1 {
                match world.medium(BlockPos::new(x, y, z)) {
                    Some(Medium::Water) => return Medium::Water,
                    Some(Medium::Climbable) if y == y0 => climbing = true,
                    _ => {}
                }
            }
        }
    }
    if climbing {
        Medium::Climbable
    } else {
        Medium::Air
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movement::aabb::vec3;
    use crate::movement::world::Shape;

    #[test]
    fn damage_starts_past_three_and_a_half_blocks() {
        assert_eq!(fall_damage(0.0), 0.0);
        assert_eq!(fall_damage(3.0), 0.0);
        assert_eq!(fall_damage(3.49), 0.0);
        assert_eq!(fall_damage(3.5), 1.0);
        assert_eq!(fall_damage(4.0), 1.0);
        assert_eq!(fall_damage(4.2), 2.0);
        assert_eq!(fall_damage(10.0), 7.0);
        assert_eq!(fall_damage(10.0004), 7.0);
        assert_eq!(fall_damage(23.0), 20.0);
        assert_eq!(fall_damage(f32::NAN), 0.0);
        assert_eq!(fall_damage(-5.0), 0.0);
        assert_eq!(fall_damage(f32::INFINITY), MAX_FALL_DISTANCE - SAFE_FALL);
    }

    #[test]
    fn a_jump_measures_from_its_peak() {
        let mut fall = FallTracker::default();
        assert_eq!(fall.observe(0.0, 0.42, false, Medium::Air), None);
        assert_eq!(fall.observe(0.42, 1.25, false, Medium::Air), None);
        assert_eq!(fall.observe(1.25, 0.5, false, Medium::Air), None);
        assert_eq!(fall.distance(0.5), 0.75);
        assert_eq!(fall.observe(0.5, 0.0, true, Medium::Air), Some(1.25));
        assert_eq!(fall.observe(0.0, 0.0, true, Medium::Air), None);
    }

    #[test]
    fn water_and_ladders_reset_the_fall() {
        let mut fall = FallTracker::default();
        let _ = fall.observe(20.0, 19.0, false, Medium::Air);
        let _ = fall.observe(19.0, 5.0, false, Medium::Climbable);
        let _ = fall.observe(5.0, 4.0, false, Medium::Air);
        assert_eq!(fall.observe(4.0, 0.0, true, Medium::Air), Some(5.0));
        let _ = fall.observe(30.0, 29.0, false, Medium::Air);
        assert_eq!(fall.observe(29.0, 0.0, true, Medium::Water), None);
        assert_eq!(fall.distance(0.0), 0.0);
    }

    struct Pool {
        water_below: i32,
        ladder: Option<BlockPos>,
    }

    impl BlockQuery for Pool {
        fn shape(&self, _: BlockPos) -> Option<Shape> {
            Some(Shape::Empty)
        }

        fn medium(&self, pos: BlockPos) -> Option<Medium> {
            Some(if pos.y < self.water_below {
                Medium::Water
            } else if Some(pos) == self.ladder {
                Medium::Climbable
            } else {
                Medium::Air
            })
        }
    }

    #[test]
    fn medium_follows_the_blocks_the_body_touches() {
        let pool = Pool {
            water_below: 0,
            ladder: Some(BlockPos::new(0, 3, 0)),
        };
        let body = |y: f32| Aabb::new(vec3(0.2, y, 0.2), vec3(0.8, y + 1.8, 0.8));
        assert_eq!(medium_of(&pool, &body(0.0)), Medium::Air);
        assert_eq!(medium_of(&pool, &body(-0.5)), Medium::Water);
        assert_eq!(medium_of(&pool, &body(3.0)), Medium::Climbable);
        assert_eq!(medium_of(&pool, &body(2.0)), Medium::Air);
        let huge = Aabb::new(vec3(-50.0, -50.0, -50.0), vec3(50.0, 50.0, 50.0));
        assert_eq!(medium_of(&pool, &huge), Medium::Air);
    }
}
