use lesslands_proto::packets::common::Vec3;
use lesslands_types::BlockPos;

use super::constants::CONTACT_EPSILON;

pub const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    vec3(a.x + b.x, a.y + b.y, a.z + b.z)
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    vec3(a.x - b.x, a.y - b.y, a.z - b.z)
}

pub fn neg(a: Vec3) -> Vec3 {
    vec3(-a.x, -a.y, -a.z)
}

pub fn length(a: Vec3) -> f32 {
    (a.x * a.x + a.y * a.y + a.z * a.z).sqrt()
}

pub fn horizontal_sq(a: Vec3) -> f32 {
    a.x * a.x + a.z * a.z
}

pub fn is_finite(a: Vec3) -> bool {
    a.x.is_finite() && a.y.is_finite() && a.z.is_finite()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

pub const fn axis(v: Vec3, a: Axis) -> f32 {
    match a {
        Axis::X => v.x,
        Axis::Y => v.y,
        Axis::Z => v.z,
    }
}

pub const fn with_axis(v: Vec3, a: Axis, value: f32) -> Vec3 {
    match a {
        Axis::X => vec3(value, v.y, v.z),
        Axis::Y => vec3(v.x, value, v.z),
        Axis::Z => vec3(v.x, v.y, value),
    }
}

pub const fn along(a: Axis, value: f32) -> Vec3 {
    with_axis(vec3(0.0, 0.0, 0.0), a, value)
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub const fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    pub fn block(pos: BlockPos) -> Self {
        let min = vec3(pos.x as f32, pos.y as f32, pos.z as f32);
        Self::new(min, add(min, vec3(1.0, 1.0, 1.0)))
    }

    pub fn offset(self, d: Vec3) -> Self {
        Self::new(add(self.min, d), add(self.max, d))
    }

    pub fn stretch(self, d: Vec3) -> Self {
        let mut out = self;
        for (a, v) in [(Axis::X, d.x), (Axis::Y, d.y), (Axis::Z, d.z)] {
            if v < 0.0 {
                out.min = with_axis(out.min, a, axis(out.min, a) + v);
            } else {
                out.max = with_axis(out.max, a, axis(out.max, a) + v);
            }
        }
        out
    }

    pub fn shrink_horizontal(self, margin: f32) -> Self {
        Self::new(
            vec3(self.min.x + margin, self.min.y, self.min.z + margin),
            vec3(self.max.x - margin, self.max.y, self.max.z - margin),
        )
    }

    pub fn is_degenerate(&self) -> bool {
        [Axis::X, Axis::Y, Axis::Z].iter().any(|&a| {
            let (lo, hi) = (axis(self.min, a), axis(self.max, a));
            !(lo.is_finite() && hi.is_finite() && lo < hi)
        })
    }

    pub fn intersects(&self, other: &Self) -> bool {
        [Axis::X, Axis::Y, Axis::Z].iter().all(|&a| {
            axis(self.max, a) - axis(other.min, a) > CONTACT_EPSILON
                && axis(other.max, a) - axis(self.min, a) > CONTACT_EPSILON
        })
    }
}

#[derive(Debug, Clone, Copy)]
enum Contact {
    Apart { gap: f32, normal: f32 },
    Inside { depth: f32, normal: f32 },
}

fn snap(v: f32) -> f32 {
    if v.abs() <= CONTACT_EPSILON { 0.0 } else { v }
}

fn contact(stationary: &Aabb, moving: &Aabb, a: Axis) -> Contact {
    let below = snap(axis(moving.max, a) - axis(stationary.min, a));
    let above = snap(axis(stationary.max, a) - axis(moving.min, a));
    if below <= 0.0 {
        Contact::Apart {
            gap: below,
            normal: -1.0,
        }
    } else if above <= 0.0 {
        Contact::Apart {
            gap: above,
            normal: 1.0,
        }
    } else if below < above {
        Contact::Inside {
            depth: below,
            normal: -1.0,
        }
    } else {
        Contact::Inside {
            depth: above,
            normal: 1.0,
        }
    }
}

pub fn clip(stationary: &Aabb, moving: &Aabb, velocity: Vec3) -> Vec3 {
    if stationary.is_degenerate() {
        return velocity;
    }
    let contacts = [Axis::X, Axis::Y, Axis::Z].map(|a| (a, contact(stationary, moving, a)));
    let mut apart = None;
    let mut apart_count = 0;
    let mut shallowest: Option<(Axis, f32, f32)> = None;
    for (a, c) in contacts {
        match c {
            Contact::Apart { gap, normal } => {
                apart_count += 1;
                apart = Some((a, gap, normal));
            }
            Contact::Inside { depth, normal } => {
                if shallowest.is_none_or(|(_, d, _)| depth < d) {
                    shallowest = Some((a, depth, normal));
                }
            }
        }
    }
    match (apart_count, apart, shallowest) {
        (0, _, Some((a, depth, normal))) => {
            let push = depth * normal;
            let current = axis(velocity, a);
            let resolved = if push > 0.0 {
                push.max(current)
            } else {
                push.min(current)
            };
            with_axis(velocity, a, resolved)
        }
        (1, Some((a, gap, normal)), _) => {
            if gap - normal * axis(velocity, a) <= 0.0 {
                velocity
            } else {
                with_axis(velocity, a, gap * normal)
            }
        }
        _ => velocity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(x: f32, y: f32, z: f32) -> Aabb {
        Aabb::new(vec3(x, y, z), vec3(x + 1.0, y + 1.0, z + 1.0))
    }

    #[test]
    fn falling_box_stops_on_the_floor() {
        let floor = cube(0.0, -1.0, 0.0);
        let player = Aabb::new(vec3(0.2, 0.5, 0.2), vec3(0.8, 2.3, 0.8));
        assert_eq!(
            clip(&floor, &player, vec3(0.0, -2.0, 0.0)),
            vec3(0.0, -0.5, 0.0)
        );
        assert_eq!(
            clip(&floor, &player, vec3(0.0, -0.4, 0.0)),
            vec3(0.0, -0.4, 0.0)
        );
        assert_eq!(
            clip(&floor, &player, vec3(0.0, 1.0, 0.0)),
            vec3(0.0, 1.0, 0.0)
        );
    }

    #[test]
    fn resting_box_does_not_catch_on_the_next_floor_block() {
        let next = cube(1.0, -1.0, 0.0);
        let player = Aabb::new(vec3(0.2, 0.0, 0.2), vec3(0.8, 1.8, 0.8));
        assert_eq!(
            clip(&next, &player, vec3(0.5, 0.0, 0.0)),
            vec3(0.5, 0.0, 0.0)
        );
        let jittered = Aabb::new(vec3(0.2, -5e-7, 0.2), vec3(0.8, 1.8, 0.8));
        assert_eq!(
            clip(&next, &jittered, vec3(0.5, 0.0, 0.0)),
            vec3(0.5, 0.0, 0.0)
        );
    }

    #[test]
    fn wall_clips_both_directions() {
        let wall = cube(2.0, 0.0, 0.0);
        let player = Aabb::new(vec3(1.2, 0.0, 0.2), vec3(1.8, 1.8, 0.8));
        let v = clip(&wall, &player, vec3(0.5, 0.0, 0.0));
        assert!((v.x - 0.2).abs() < 1e-6);
        let behind = cube(0.0, 0.0, 0.0);
        let v = clip(&behind, &player, vec3(-0.5, 0.0, 0.0));
        assert!((v.x + 0.2).abs() < 1e-6);
    }

    #[test]
    fn penetration_is_pushed_out_along_the_shallowest_axis() {
        let block = cube(0.0, 0.0, 0.0);
        let player = Aabb::new(vec3(0.9, 0.0, 0.2), vec3(1.5, 1.8, 0.8));
        let v = clip(&block, &player, vec3(0.0, -0.1, 0.0));
        assert!((v.x - 0.1).abs() < 1e-6);
        assert_eq!(v.y, -0.1);
    }

    #[test]
    fn degenerate_boxes_are_ignored() {
        let flat = Aabb::new(vec3(0.0, 0.0, 0.0), vec3(1.0, 0.0, 1.0));
        let nan = Aabb::new(vec3(f32::NAN, 0.0, 0.0), vec3(1.0, 1.0, 1.0));
        let player = Aabb::new(vec3(0.2, 0.5, 0.2), vec3(0.8, 2.3, 0.8));
        let v = vec3(0.0, -2.0, 0.0);
        assert_eq!(clip(&flat, &player, v), v);
        assert_eq!(clip(&nan, &player, v), v);
    }

    #[test]
    fn stretch_and_intersection() {
        let b = cube(0.0, 0.0, 0.0).stretch(vec3(-0.5, 2.0, 0.0));
        assert_eq!(b, Aabb::new(vec3(-0.5, 0.0, 0.0), vec3(1.0, 3.0, 1.0)));
        assert!(cube(0.0, 0.0, 0.0).intersects(&cube(0.5, 0.5, 0.5)));
        assert!(!cube(0.0, 0.0, 0.0).intersects(&cube(1.0, 0.0, 0.0)));
        assert!(!cube(0.0, 0.0, 0.0).intersects(&cube(0.0, 1.0 - 1e-7, 0.0)));
    }
}
