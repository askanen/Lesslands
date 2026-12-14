use std::f64::consts::PI;

use super::Block;
use super::material::Anchor;
use super::trig::{cos, sin};
use crate::rng::{Xoroshiro, XoroshiroPositional};

pub const RANGE: i32 = 8;
pub const CARVER_RANDOM: &str = "lesslands:carver";
const MAX_LENGTH: i32 = (RANGE * 2 - 1) * 16;
pub const RADIUS_SCALE: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FloatProvider {
    Constant(f64),
    Uniform { min: f64, max: f64 },
    Trapezoid { min: f64, max: f64, plateau: f64 },
}

impl FloatProvider {
    pub fn sample(self, random: &mut Xoroshiro) -> f64 {
        match self {
            Self::Constant(v) => v,
            Self::Uniform { min, max } => min + f64::from(random.next_float()) * (max - min),
            Self::Trapezoid { min, max, plateau } => {
                let range = max - min;
                let slope = (range - plateau) / 2.0;
                let wide = range - slope;
                min + f64::from(random.next_float()) * wide + f64::from(random.next_float()) * slope
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntProvider {
    Constant(i32),
    VeryBiasedToBottom { min: i32, max: i32 },
}

fn bounded(random: &mut Xoroshiro, bound: i32) -> i32 {
    if bound <= 0 {
        0
    } else {
        random.next_int_bounded(bound)
    }
}

impl IntProvider {
    pub fn sample(self, random: &mut Xoroshiro) -> i32 {
        match self {
            Self::Constant(v) => v,
            Self::VeryBiasedToBottom { min, max } => {
                let span = max.saturating_sub(min).saturating_add(1);
                let a = bounded(random, span) + 1;
                let b = bounded(random, a) + 1;
                min + bounded(random, b)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Height {
    Uniform { min: Anchor, max: Anchor },
}

impl Height {
    pub fn sample(self, random: &mut Xoroshiro, min_y: i32, height: i32) -> i32 {
        match self {
            Self::Uniform { min, max } => {
                let (low, high) = (min.resolve(min_y, height), max.resolve(min_y, height));
                low + bounded(random, high.saturating_sub(low).saturating_add(1))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaveConfig {
    pub probability: f64,
    pub y: Height,
    pub count: IntProvider,
    pub horizontal_radius_multiplier: FloatProvider,
    pub vertical_radius_multiplier: FloatProvider,
    pub floor_level: FloatProvider,
    pub room_vertical_radius_multiplier: FloatProvider,
    pub thickness: FloatProvider,
    pub start_vertical_radius_multiplier: FloatProvider,
    pub weird_thickness_bias: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanyonConfig {
    pub probability: f64,
    pub y: Height,
    pub vertical_rotation: FloatProvider,
    pub distance_factor: FloatProvider,
    pub thickness: FloatProvider,
    pub width_smoothness: i32,
    pub horizontal_radius_factor: FloatProvider,
    pub vertical_radius_default_factor: f64,
    pub vertical_radius_center_factor: f64,
    pub y_scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Carver {
    Cave(CaveConfig),
    Canyon(CanyonConfig),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CarveMask {
    bits: Vec<u64>,
    height: usize,
}

impl CarveMask {
    pub fn new(height: usize) -> Self {
        Self {
            bits: vec![0; (16 * 16 * height).div_ceil(64)],
            height,
        }
    }

    fn index(&self, lx: usize, level: usize, lz: usize) -> Option<usize> {
        (lx < 16 && lz < 16 && level < self.height).then(|| (lx * 16 + lz) * self.height + level)
    }

    pub fn set(&mut self, lx: usize, level: usize, lz: usize) {
        if let Some(i) = self.index(lx, level, lz)
            && let Some(word) = self.bits.get_mut(i / 64)
        {
            *word |= 1 << (i % 64);
        }
    }

    pub fn get(&self, lx: usize, level: usize, lz: usize) -> bool {
        self.index(lx, level, lz)
            .and_then(|i| self.bits.get(i / 64).map(|w| w >> (i % 64) & 1 == 1))
            .unwrap_or(false)
    }

    pub fn count(&self) -> usize {
        self.bits.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn height(&self) -> usize {
        self.height
    }
}

pub struct Target<'a> {
    pub origin: [i32; 2],
    pub min_y: i32,
    pub height: i32,
    pub blocks: &'a mut [Block],
    pub mask: &'a mut CarveMask,
    pub substance: &'a mut dyn FnMut(i32, i32, i32) -> Option<Block>,
}

impl Target<'_> {
    fn centre(&self) -> (f64, f64) {
        (f64::from(self.origin[0] + 8), f64::from(self.origin[1] + 8))
    }

    fn can_reach(&self, x: f64, z: f64, step: i32, length: i32, thickness: f64) -> bool {
        let (cx, cz) = self.centre();
        let (dx, dz) = (x - cx, z - cz);
        let remaining = f64::from(length - step);
        let reach = thickness + 2.0 + 16.0;
        dx * dx + dz * dz - remaining * remaining <= reach * reach
    }

    fn carve(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        horizontal: f64,
        vertical: f64,
        inside: impl Fn(f64, f64, f64, i32) -> bool,
    ) {
        let (cx, cz) = self.centre();
        if x < cx - 16.0 - horizontal * 2.0
            || z < cz - 16.0 - horizontal * 2.0
            || x > cx + 16.0 + horizontal * 2.0
            || z > cz + 16.0 + horizontal * 2.0
        {
            return;
        }
        let [x0, z0] = self.origin;
        let lx_min = ((x - horizontal).floor() as i32 - x0 - 1).max(0);
        let lx_max = ((x + horizontal).floor() as i32 - x0).min(15);
        let lz_min = ((z - horizontal).floor() as i32 - z0 - 1).max(0);
        let lz_max = ((z + horizontal).floor() as i32 - z0).min(15);
        let y_min = ((y - vertical).floor() as i32 - 1).max(self.min_y + 1);
        let y_max = ((y + vertical).floor() as i32 + 1).min(self.min_y + self.height - 1 - 7);
        if lx_min > lx_max || lz_min > lz_max || y_min > y_max {
            return;
        }
        let height = self.height as usize;
        for lx in lx_min..=lx_max {
            let dx = (f64::from(x0 + lx) + 0.5 - x) / horizontal;
            for lz in lz_min..=lz_max {
                let dz = (f64::from(z0 + lz) + 0.5 - z) / horizontal;
                if dx * dx + dz * dz >= 1.0 {
                    continue;
                }
                for wy in (y_min..=y_max).rev() {
                    let dy = (f64::from(wy) - 0.5 - y) / vertical;
                    if !inside(dx, dy, dz, wy) {
                        continue;
                    }
                    let level = (wy - self.min_y) as usize;
                    let (ux, uz) = (lx as usize, lz as usize);
                    if self.mask.get(ux, level, uz) {
                        continue;
                    }
                    let index = (ux * 16 + uz) * height + level;
                    let Some(old) = self.blocks.get(index).copied() else {
                        continue;
                    };
                    if old == Block::Bedrock || !old.is_solid() {
                        continue;
                    }
                    let above = self.blocks.get(index + 1).copied().unwrap_or(Block::Air);
                    if level + 1 < height && above.is_fluid() && !self.mask.get(ux, level + 1, uz) {
                        continue;
                    }
                    let Some(new) = (self.substance)(x0 + lx, wy, z0 + lz) else {
                        continue;
                    };
                    self.mask.set(ux, level, uz);
                    if let Some(slot) = self.blocks.get_mut(index) {
                        *slot = new;
                    }
                    if matches!(old, Block::GrassBlock | Block::Mycelium | Block::Podzol)
                        && level > 0
                        && let Some(below) = self.blocks.get_mut(index - 1)
                        && *below == Block::Dirt
                    {
                        *below = old;
                    }
                }
            }
        }
    }
}

impl Carver {
    pub fn probability(&self) -> f64 {
        match self {
            Self::Cave(c) => c.probability,
            Self::Canyon(c) => c.probability,
        }
    }

    pub fn carve(&self, random: &XoroshiroPositional, source: [i32; 2], target: &mut Target) {
        let mut rng = random.at(source[0], 0, source[1]);
        if f64::from(rng.next_float()) >= self.probability() {
            return;
        }
        match self {
            Self::Cave(config) => cave(config, &mut rng, source, target),
            Self::Canyon(config) => canyon(config, &mut rng, source, target),
        }
    }
}

struct Tunnel {
    x: f64,
    y: f64,
    z: f64,
    yaw: f64,
    pitch: f64,
    thickness: f64,
    horizontal: f64,
    vertical: f64,
    floor: f64,
    start: i32,
    length: i32,
}

fn cave(config: &CaveConfig, rng: &mut Xoroshiro, source: [i32; 2], target: &mut Target) {
    let count = config.count.sample(rng);
    for _ in 0..count {
        let x = f64::from(source[0] * 16 + bounded(rng, 16));
        let y = f64::from(config.y.sample(rng, target.min_y, target.height));
        let z = f64::from(source[1] * 16 + bounded(rng, 16));
        let horizontal = config.horizontal_radius_multiplier.sample(rng);
        let vertical = config.vertical_radius_multiplier.sample(rng);
        let floor = config.floor_level.sample(rng);
        let mut trunks = 1;
        if bounded(rng, 4) == 0 {
            let room = config.room_vertical_radius_multiplier.sample(rng);
            let radius = (1.5 + 1.0 + f64::from(rng.next_float()) * 6.0) * RADIUS_SCALE;
            target.carve(
                x + 1.0,
                y,
                z,
                radius,
                radius * room * vertical,
                |dx, dy, dz, _| dy > floor && dx * dx + dy * dy + dz * dz < 1.0,
            );
            trunks += bounded(rng, 4);
        }
        for _ in 0..trunks {
            let yaw = f64::from(rng.next_float()) * PI * 2.0;
            let pitch = (f64::from(rng.next_float()) - 0.5) / 4.0;
            let mut thickness = config.thickness.sample(rng);
            if config.weird_thickness_bias && bounded(rng, 10) == 0 {
                let a = f64::from(rng.next_float());
                thickness *= a * f64::from(rng.next_float()) * 3.0 + 1.0;
            }
            let length = MAX_LENGTH - bounded(rng, MAX_LENGTH / 4);
            let start_vertical = config.start_vertical_radius_multiplier.sample(rng);
            let seed = rng.next_long();
            tunnel(
                seed,
                Tunnel {
                    x,
                    y,
                    z,
                    yaw,
                    pitch,
                    thickness,
                    horizontal,
                    vertical: vertical * start_vertical,
                    floor,
                    start: 0,
                    length,
                },
                target,
                0,
            );
        }
    }
}

fn tunnel(seed: i64, mut t: Tunnel, target: &mut Target, depth: u32) {
    let mut rng = Xoroshiro::from_seed(seed);
    let split = bounded(&mut rng, t.length / 2) + t.length / 4;
    let steep = bounded(&mut rng, 6) == 0;
    let mut yaw_change = 0.0;
    let mut pitch_change = 0.0;
    for step in t.start..t.length {
        let radius = 1.5 + sin(PI * f64::from(step) / f64::from(t.length)) * t.thickness;
        let cos_pitch = cos(t.pitch);
        t.x += cos(t.yaw) * cos_pitch;
        t.y += sin(t.pitch);
        t.z += sin(t.yaw) * cos_pitch;
        t.pitch *= if steep { 0.92 } else { 0.7 };
        t.pitch += pitch_change * 0.1;
        t.yaw += yaw_change * 0.1;
        pitch_change *= 0.9;
        yaw_change *= 0.75;
        let (a, b, c) = (rng.next_float(), rng.next_float(), rng.next_float());
        pitch_change += f64::from(a - b) * f64::from(c) * 2.0;
        let (a, b, c) = (rng.next_float(), rng.next_float(), rng.next_float());
        yaw_change += f64::from(a - b) * f64::from(c) * 4.0;
        if step == split && t.thickness > 1.0 && depth == 0 {
            for side in [-1.0, 1.0] {
                let branch = Tunnel {
                    yaw: t.yaw + side * PI / 2.0,
                    pitch: t.pitch / 3.0,
                    thickness: f64::from(rng.next_float()) * 0.5 + 0.5,
                    start: step,
                    ..t
                };
                tunnel(rng.next_long(), branch, target, depth + 1);
            }
            return;
        }
        if bounded(&mut rng, 4) == 0 {
            continue;
        }
        if !target.can_reach(t.x, t.z, step, t.length, t.thickness) {
            return;
        }
        let floor = t.floor;
        target.carve(
            t.x,
            t.y,
            t.z,
            radius * t.horizontal * RADIUS_SCALE,
            radius * t.vertical * RADIUS_SCALE,
            |dx, dy, dz, _| dy > floor && dx * dx + dy * dy + dz * dz < 1.0,
        );
    }
}

fn canyon(config: &CanyonConfig, rng: &mut Xoroshiro, source: [i32; 2], target: &mut Target) {
    let mut x = f64::from(source[0] * 16 + bounded(rng, 16));
    let mut y = f64::from(config.y.sample(rng, target.min_y, target.height));
    let mut z = f64::from(source[1] * 16 + bounded(rng, 16));
    let mut yaw = f64::from(rng.next_float()) * PI * 2.0;
    let mut pitch = config.vertical_rotation.sample(rng);
    let thickness = config.thickness.sample(rng);
    let length = (f64::from(MAX_LENGTH) * config.distance_factor.sample(rng)) as i32;
    let mut rng = Xoroshiro::from_seed(rng.next_long());
    let levels = target.height.max(1) as usize;
    let mut widths = vec![1.0f64; levels];
    let mut factor = 1.0;
    for (i, width) in widths.iter_mut().enumerate() {
        if i == 0 || bounded(&mut rng, config.width_smoothness.max(1)) == 0 {
            let u = f64::from(rng.next_float());
            factor = 1.0 + u * u;
        }
        *width = factor * factor;
    }
    let mut yaw_change = 0.0;
    let mut pitch_change = 0.0;
    for step in 0..length {
        let progress = f64::from(step) / f64::from(length.max(1));
        let mut horizontal = 1.5 + sin(PI * progress) * thickness;
        let mut vertical = horizontal * config.y_scale;
        horizontal *= config.horizontal_radius_factor.sample(&mut rng);
        vertical *= config.vertical_radius_default_factor
            + config.vertical_radius_center_factor * (1.0 - (0.5 - progress).abs() * 2.0);
        let cos_pitch = cos(pitch);
        x += cos(yaw) * cos_pitch;
        y += sin(pitch);
        z += sin(yaw) * cos_pitch;
        pitch *= 0.7;
        pitch += pitch_change * 0.05;
        yaw += yaw_change * 0.05;
        pitch_change *= 0.8;
        yaw_change *= 0.5;
        let (a, b, c) = (rng.next_float(), rng.next_float(), rng.next_float());
        pitch_change += f64::from(a - b) * f64::from(c) * 2.0;
        let (a, b, c) = (rng.next_float(), rng.next_float(), rng.next_float());
        yaw_change += f64::from(a - b) * f64::from(c) * 4.0;
        if bounded(&mut rng, 4) == 0 {
            continue;
        }
        if !target.can_reach(x, z, step, length, thickness) {
            return;
        }
        let min_y = target.min_y;
        let widths = &widths;
        target.carve(x, y, z, horizontal, vertical, |dx, dy, dz, wy| {
            let level = usize::try_from(wy - min_y).unwrap_or(0);
            let width = widths.get(level).copied().unwrap_or(1.0);
            (dx * dx + dz * dz) * width + dy * dy / 6.0 < 1.0
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vanilla::carvers::OVERWORLD;

    const MIN_Y: i32 = -64;
    const HEIGHT: i32 = 384;

    fn world(x: i32, y: i32, z: i32) -> Block {
        if y == MIN_Y {
            Block::Bedrock
        } else if y < 40 + (x + z).rem_euclid(7) {
            Block::Stone
        } else if y < 63 && (x / 40 + z / 40) % 3 == 0 {
            Block::Water
        } else {
            Block::Air
        }
    }

    fn carve(seed: i64, origin: [i32; 2]) -> Vec<Block> {
        let levels = HEIGHT as usize;
        let mut blocks = vec![Block::Air; 256 * levels];
        for lx in 0..16 {
            for lz in 0..16 {
                for level in 0..levels {
                    if let Some(slot) = blocks.get_mut((lx * 16 + lz) * levels + level) {
                        *slot = world(
                            origin[0] + lx as i32,
                            MIN_Y + level as i32,
                            origin[1] + lz as i32,
                        );
                    }
                }
            }
        }
        let mut mask = CarveMask::new(levels);
        let mut substance = |_: i32, y: i32, _: i32| {
            if y % 97 == 0 {
                None
            } else if y < -54 {
                Some(Block::Lava)
            } else {
                Some(Block::Air)
            }
        };
        let mut target = Target {
            origin,
            min_y: MIN_Y,
            height: HEIGHT,
            blocks: &mut blocks,
            mask: &mut mask,
            substance: &mut substance,
        };
        let root = Xoroshiro::from_seed(seed).fork_positional();
        let randoms: Vec<XoroshiroPositional> = (0..OVERWORLD.len())
            .map(|i| {
                root.from_hash_of(&format!("{CARVER_RANDOM}/{i}"))
                    .fork_positional()
            })
            .collect();
        for cx in -RANGE - 2..=RANGE + 2 {
            for cz in -RANGE - 2..=RANGE + 2 {
                for (carver, random) in OVERWORLD.iter().zip(&randoms) {
                    carver.carve(random, [cx, cz], &mut target);
                }
            }
        }
        blocks
    }

    #[test]
    fn carving_does_not_depend_on_the_window() {
        let levels = HEIGHT as usize;
        let mut carved = 0;
        for seed in [1i64, 12345, -77, 8_675_309] {
            let a = carve(seed, [0, 0]);
            let b = carve(seed, [8, 5]);
            for x in 8..16usize {
                for z in 5..16usize {
                    for level in 0..levels {
                        let pa = a.get((x * 16 + z) * levels + level).copied();
                        let pb = b.get(((x - 8) * 16 + (z - 5)) * levels + level).copied();
                        assert_eq!(pa, pb, "seed {seed} at {x} {level} {z}");
                        let y = MIN_Y + level as i32;
                        if pa != Some(world(x as i32, y, z as i32)) {
                            carved += 1;
                        }
                    }
                }
            }
        }
        assert!(carved > 500, "{carved}");
    }

    #[test]
    fn providers_stay_in_range() {
        let mut random = Xoroshiro::from_seed(3);
        for _ in 0..10_000 {
            let v = IntProvider::VeryBiasedToBottom { min: 0, max: 14 }.sample(&mut random);
            assert!((0..=14).contains(&v));
            let t = FloatProvider::Trapezoid {
                min: 0.0,
                max: 6.0,
                plateau: 2.0,
            }
            .sample(&mut random);
            assert!((0.0..=6.0).contains(&t));
            let h = Height::Uniform {
                min: Anchor::AboveBottom(8),
                max: Anchor::Absolute(180),
            }
            .sample(&mut random, MIN_Y, HEIGHT);
            assert!((-56..=180).contains(&h));
        }
    }
}
