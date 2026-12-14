use super::Block;
use super::field::{Point, SurfaceLevels};
use crate::density::Evaluator;
use crate::math::{clamp, clamped_map};
use crate::rng::XoroshiroPositional;

const X_SPACING: i32 = 16;
const Y_SPACING: i32 = 12;
const Z_SPACING: i32 = 16;
const SURFACE_SAMPLING: [(i32, i32); 13] = [
    (-2, -1),
    (-1, -1),
    (0, -1),
    (1, -1),
    (-3, 0),
    (-2, 0),
    (-1, 0),
    (0, 0),
    (1, 0),
    (-2, 1),
    (-1, 1),
    (0, 1),
    (1, 1),
];
const WAY_BELOW: i32 = -32_512;
pub const LAVA_LEVEL: i32 = -54;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub level: i32,
    pub fluid: Block,
}

impl Status {
    pub fn at(self, y: i32) -> Block {
        if y < self.level {
            self.fluid
        } else {
            Block::Air
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Global {
    pub sea_level: i32,
    pub fluid: Block,
}

impl Global {
    pub fn at(self, y: i32) -> Status {
        if y < LAVA_LEVEL.min(self.sea_level) {
            Status {
                level: LAVA_LEVEL,
                fluid: Block::Lava,
            }
        } else {
            Status {
                level: self.sea_level,
                fluid: self.fluid,
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Aquifer {
    pub random: XoroshiroPositional,
    pub barrier: Point,
    pub floodedness: Point,
    pub spread: Point,
    pub lava: Point,
    pub exclusion: Point,
    pub global: Global,
}

#[derive(Debug, Default)]
pub struct AquiferScratch {
    locations: Vec<Option<[i32; 3]>>,
    statuses: Vec<Option<Status>>,
}

pub struct AquiferChunk<'a> {
    aquifer: &'a Aquifer,
    surface: &'a SurfaceLevels,
    scratch: &'a mut AquiferScratch,
    evaluator: &'a mut Evaluator,
    min: [i32; 3],
    size: [i32; 3],
    skip_above: i32,
}

fn grid(block: i32, spacing: i32) -> i32 {
    block.div_euclid(spacing)
}

fn similarity(a: i32, b: i32) -> f64 {
    1.0 - f64::from((b - a).abs()) / 25.0
}

impl<'a> AquiferChunk<'a> {
    pub fn new(
        aquifer: &'a Aquifer,
        surface: &'a SurfaceLevels,
        scratch: &'a mut AquiferScratch,
        evaluator: &'a mut Evaluator,
        origin: [i32; 3],
        extent: [i32; 3],
    ) -> Self {
        let [x0, y0, z0] = origin;
        let [x1, y1, z1] = [x0 + extent[0] - 1, y0 + extent[1] - 1, z0 + extent[2] - 1];
        let min = [
            grid(x0 - 5, X_SPACING),
            grid(y0 + 1, Y_SPACING) - 1,
            grid(z0 - 5, Z_SPACING),
        ];
        let max = [
            grid(x1 - 5, X_SPACING) + 1,
            grid(y1 + 1, Y_SPACING) + 1,
            grid(z1 - 5, Z_SPACING) + 1,
        ];
        let size = [
            max[0] - min[0] + 1,
            max[1] - min[1] + 1,
            max[2] - min[2] + 1,
        ];
        let cells = (size[0] * size[1] * size[2]).max(0) as usize;
        scratch.locations.clear();
        scratch.locations.resize(cells, None);
        scratch.statuses.clear();
        scratch.statuses.resize(cells, None);
        let highest = surface.max_in(
            min[0] * X_SPACING,
            min[2] * Z_SPACING,
            max[0] * X_SPACING + 9,
            max[2] * Z_SPACING + 9,
        );
        let adjusted = highest.saturating_add(8);
        let skip_above = (grid(adjusted.saturating_add(12), Y_SPACING) + 1) * Y_SPACING + 11;
        Self {
            aquifer,
            surface,
            scratch,
            evaluator,
            min,
            size,
            skip_above,
        }
    }

    fn index(&self, gx: i32, gy: i32, gz: i32) -> Option<usize> {
        let (x, y, z) = (gx - self.min[0], gy - self.min[1], gz - self.min[2]);
        if x < 0 || y < 0 || z < 0 || x >= self.size[0] || y >= self.size[1] || z >= self.size[2] {
            return None;
        }
        Some(((y * self.size[2] + z) * self.size[0] + x) as usize)
    }

    fn location(&mut self, index: usize, gx: i32, gy: i32, gz: i32) -> [i32; 3] {
        if let Some(Some(location)) = self.scratch.locations.get(index) {
            return *location;
        }
        let mut random = self.aquifer.random.at(gx, gy, gz);
        let location = [
            gx * X_SPACING + random.next_int_bounded(10),
            gy * Y_SPACING + random.next_int_bounded(9),
            gz * Z_SPACING + random.next_int_bounded(10),
        ];
        if let Some(slot) = self.scratch.locations.get_mut(index) {
            *slot = Some(location);
        }
        location
    }

    fn status(&mut self, index: usize, location: [i32; 3]) -> Status {
        if let Some(Some(status)) = self.scratch.statuses.get(index) {
            return *status;
        }
        let status = self.compute_fluid(location);
        if let Some(slot) = self.scratch.statuses.get_mut(index) {
            *slot = Some(status);
        }
        status
    }

    pub fn substance(&mut self, x: i32, y: i32, z: i32, density: f64) -> Option<Block> {
        if density > 0.0 {
            return None;
        }
        let global = self.aquifer.global.at(y);
        if y > self.skip_above {
            return Some(global.at(y));
        }
        if global.at(y) == Block::Lava {
            return Some(Block::Lava);
        }
        let anchor = [
            grid(x - 5, X_SPACING),
            grid(y + 1, Y_SPACING),
            grid(z - 5, Z_SPACING),
        ];
        let mut best = [(i32::MAX, 0usize, [0i32; 3]); 3];
        for dx in 0..=1 {
            for dy in -1..=1 {
                for dz in 0..=1 {
                    let (gx, gy, gz) = (anchor[0] + dx, anchor[1] + dy, anchor[2] + dz);
                    let Some(index) = self.index(gx, gy, gz) else {
                        continue;
                    };
                    let location = self.location(index, gx, gy, gz);
                    let (ex, ey, ez) = (location[0] - x, location[1] - y, location[2] - z);
                    let distance = ex * ex + ey * ey + ez * ez;
                    let entry = (distance, index, location);
                    if best[0].0 >= distance {
                        best = [entry, best[0], best[1]];
                    } else if best[1].0 >= distance {
                        best = [best[0], entry, best[1]];
                    } else if best[2].0 >= distance {
                        best[2] = entry;
                    }
                }
            }
        }
        let [first, second, third] = best;
        let status1 = self.status(first.1, first.2);
        let similarity12 = similarity(first.0, second.0);
        let fluid = status1.at(y);
        if similarity12 <= 0.0 {
            return Some(fluid);
        }
        if fluid == Block::Water && self.aquifer.global.at(y - 1).at(y - 1) == Block::Lava {
            return Some(fluid);
        }
        let mut barrier = None;
        let status2 = self.status(second.1, second.2);
        let pressure12 = similarity12 * self.pressure(x, y, z, &mut barrier, status1, status2);
        if density + pressure12 > 0.0 {
            return None;
        }
        let status3 = self.status(third.1, third.2);
        let similarity13 = similarity(first.0, third.0);
        if similarity13 > 0.0 {
            let pressure13 = similarity12
                * similarity13
                * self.pressure(x, y, z, &mut barrier, status1, status3);
            if density + pressure13 > 0.0 {
                return None;
            }
        }
        let similarity23 = similarity(second.0, third.0);
        if similarity23 > 0.0 {
            let pressure23 = similarity12
                * similarity23
                * self.pressure(x, y, z, &mut barrier, status2, status3);
            if density + pressure23 > 0.0 {
                return None;
            }
        }
        Some(fluid)
    }

    fn pressure(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        barrier: &mut Option<f64>,
        a: Status,
        b: Status,
    ) -> f64 {
        let (fa, fb) = (a.at(y), b.at(y));
        if (fa == Block::Lava && fb == Block::Water) || (fa == Block::Water && fb == Block::Lava) {
            return 2.0;
        }
        let difference = (i64::from(a.level) - i64::from(b.level)).abs();
        if difference == 0 {
            return 0.0;
        }
        let average = (a.level as f64 + b.level as f64) / 2.0;
        let offset = f64::from(y) + 0.5 - average;
        let p = difference as f64 / 2.0 - offset.abs();
        let gradient = if offset > 0.0 {
            if p > 0.0 { p / 1.5 } else { p / 2.5 }
        } else if p + 3.0 > 0.0 {
            (p + 3.0) / 3.0
        } else {
            (p + 3.0) / 10.0
        };
        if !(-2.0..=2.0).contains(&gradient) {
            return 2.0 * gradient;
        }
        let noise = match *barrier {
            Some(value) => value,
            None => {
                let value = self.aquifer.barrier.eval(self.evaluator, x, y, z);
                *barrier = Some(value);
                value
            }
        };
        2.0 * (gradient + noise)
    }

    fn compute_fluid(&mut self, [x, y, z]: [i32; 3]) -> Status {
        let global = self.aquifer.global.at(y);
        let mut lowest = i32::MAX;
        let mut centre_under_fluid = false;
        for (ox, oz) in SURFACE_SAMPLING {
            let (sx, sz) = (x + ox * 16, z + oz * 16);
            let level = self.surface.at(sx, sz);
            let adjusted = level.saturating_add(8);
            let start = ox == 0 && oz == 0;
            if start && y - 12 > adjusted {
                return global;
            }
            if start || y + 12 > adjusted {
                let at_surface = self.aquifer.global.at(adjusted);
                if at_surface.at(adjusted) != Block::Air {
                    if start {
                        centre_under_fluid = true;
                    } else {
                        return at_surface;
                    }
                }
            }
            lowest = lowest.min(level);
        }
        let level = self.surface_level(x, y, z, global, lowest, centre_under_fluid);
        Status {
            level,
            fluid: self.fluid_type(x, y, z, global, level),
        }
    }

    fn surface_level(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        global: Status,
        lowest: i32,
        centre_under_fluid: bool,
    ) -> i32 {
        let (partial, full) = if self.aquifer.exclusion.eval(self.evaluator, x, y, z) > 0.0 {
            (-1.0, -1.0)
        } else {
            let below = f64::from(lowest.saturating_add(8)) - f64::from(y);
            let factor = if centre_under_fluid {
                clamped_map(below, 0.0, 64.0, 1.0, 0.0)
            } else {
                0.0
            };
            let flooded = clamp(
                self.aquifer.floodedness.eval(self.evaluator, x, y, z),
                -1.0,
                1.0,
            );
            let full_threshold = map(factor, 1.0, 0.0, -0.3, 0.8);
            let partial_threshold = map(factor, 1.0, 0.0, -0.8, 0.4);
            (flooded - partial_threshold, flooded - full_threshold)
        };
        if full > 0.0 {
            global.level
        } else if partial > 0.0 {
            self.randomized_level(x, y, z, lowest)
        } else {
            WAY_BELOW
        }
    }

    fn randomized_level(&mut self, x: i32, y: i32, z: i32, lowest: i32) -> i32 {
        let (cx, cy, cz) = (x.div_euclid(16), y.div_euclid(40), z.div_euclid(16));
        let middle = cy * 40 + 20;
        let spread = self.aquifer.spread.eval(self.evaluator, cx, cy, cz) * 10.0;
        let quantized = (spread / 3.0).floor() as i32 * 3;
        lowest.min(middle.saturating_add(quantized))
    }

    fn fluid_type(&mut self, x: i32, y: i32, z: i32, global: Status, level: i32) -> Block {
        if level <= -10 && level != WAY_BELOW && global.fluid != Block::Lava {
            let lava = self.aquifer.lava.eval(
                self.evaluator,
                x.div_euclid(64),
                y.div_euclid(40),
                z.div_euclid(64),
            );
            if lava.abs() > 0.3 {
                return Block::Lava;
            }
        }
        global.fluid
    }
}

fn map(value: f64, from_a: f64, from_b: f64, to_a: f64, to_b: f64) -> f64 {
    to_a + (value - from_a) / (from_b - from_a) * (to_b - to_a)
}
