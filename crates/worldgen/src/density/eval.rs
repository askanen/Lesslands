use std::fmt;

use super::Precision;
use super::compile::{BlendKind, Domain, Op, Pass, Program};
use super::graph::{Axis, Rarity, Tiling, UnaryOp};
use super::grid::{Grid, GridError};
use super::spline::{SplineEval, apply_unary};
use crate::math::{clamp, clamped_lerp, float_lerp, java_max, java_min, lazy_lerp3, round32};
use crate::noise::{BlendedNoise, LayeredBlendedNoise, Sampler};
use crate::rng::Xoroshiro;

pub const BATCH: usize = 128;
pub const TERRAIN_NOISE: &str = "minecraft:terrain";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalError {
    Grid(GridError),
    Internal,
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Grid(e) => write!(f, "density grid: {e}"),
            Self::Internal => f.write_str("density evaluation lost a buffer"),
        }
    }
}

impl std::error::Error for EvalError {}

impl From<GridError> for EvalError {
    fn from(e: GridError) -> Self {
        Self::Grid(e)
    }
}

#[derive(Debug, Clone)]
enum Blended {
    Classic(BlendedNoise),
    Layered(LayeredBlendedNoise),
}

impl Blended {
    fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        match self {
            Self::Classic(noise) => noise.sample(x, y, z),
            Self::Layered(noise) => noise.sample(x, y, z),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Instance {
    program: Program,
    seed: i64,
    noises: Vec<Sampler>,
    blended: Vec<Blended>,
}

impl Instance {
    pub fn new(program: Program, seed: i64) -> Self {
        let random = Xoroshiro::from_seed(seed).fork_positional();
        let noises = program
            .noises
            .iter()
            .map(|def| Sampler::new(&mut random.from_hash_of(&def.name), &def.params))
            .collect();
        let blended = program
            .blended
            .iter()
            .map(|(params, kind)| {
                let mut source = random.from_hash_of(TERRAIN_NOISE);
                match kind {
                    BlendKind::Classic => Blended::Classic(BlendedNoise::new(&mut source, params)),
                    BlendKind::Layered => {
                        Blended::Layered(LayeredBlendedNoise::new(&mut source, params))
                    }
                }
            })
            .collect();
        Self {
            program,
            seed,
            noises,
            blended,
        }
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }
}

#[derive(Debug, Default)]
struct Lanes {
    x: Vec<f64>,
    y: Vec<f64>,
    z: Vec<f64>,
    xi: Vec<i32>,
    yi: Vec<i32>,
    zi: Vec<i32>,
}

impl Lanes {
    fn ensure(&mut self) {
        for v in [&mut self.x, &mut self.y, &mut self.z] {
            v.resize(BATCH, 0.0);
        }
        for v in [&mut self.xi, &mut self.yi, &mut self.zi] {
            v.resize(BATCH, 0);
        }
    }

    fn fill(&mut self, grid: &Grid, start: usize, n: usize) {
        let [nx, ny, nz] = grid.count().map(|c| c as usize);
        let [ox, oy, oz] = grid.origin();
        let [sx, sy, sz] = grid.step();
        let mut iy = start % ny;
        let rest = start / ny;
        let mut iz = rest % nz;
        let mut ix = rest / nz;
        let slots = self
            .xi
            .iter_mut()
            .zip(self.yi.iter_mut())
            .zip(self.zi.iter_mut())
            .zip(self.x.iter_mut())
            .zip(self.y.iter_mut())
            .zip(self.z.iter_mut())
            .take(n);
        for (((((xi, yi), zi), x), y), z) in slots {
            if ix >= nx {
                break;
            }
            *xi = ox + sx * ix as i32;
            *yi = oy + sy * iy as i32;
            *zi = oz + sz * iz as i32;
            *x = f64::from(*xi);
            *y = f64::from(*yi);
            *z = f64::from(*zi);
            iy += 1;
            if iy == ny {
                iy = 0;
                iz += 1;
                if iz == nz {
                    iz = 0;
                    ix += 1;
                }
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct Evaluator {
    grids: Vec<Grid>,
    outputs: Vec<Vec<f64>>,
    registers: Vec<Vec<f64>>,
    lanes: Lanes,
}

fn take(registers: &mut [Vec<f64>], index: u32) -> Vec<f64> {
    registers
        .get_mut(index as usize)
        .map(std::mem::take)
        .unwrap_or_default()
}

fn put(registers: &mut [Vec<f64>], index: u32, values: Vec<f64>) {
    if let Some(slot) = registers.get_mut(index as usize) {
        *slot = values;
    }
}

fn read(registers: &[Vec<f64>], index: u32) -> &[f64] {
    registers.get(index as usize).map_or(&[], Vec::as_slice)
}

fn map1(dst: &mut [f64], a: &[f64], n: usize, f: impl Fn(f64) -> f64) {
    for (d, a) in dst.iter_mut().zip(a).take(n) {
        *d = f(*a);
    }
}

fn map2(dst: &mut [f64], a: &[f64], b: &[f64], n: usize, f: impl Fn(f64, f64) -> f64) {
    for ((d, a), b) in dst.iter_mut().zip(a).zip(b).take(n) {
        *d = f(*a, *b);
    }
}

fn gradient(
    axis: Axis,
    tiling: Tiling,
    from: f64,
    to: f64,
    a: f64,
    b: f64,
) -> impl Fn(f64, f64, f64) -> f64 {
    move |x, y, z| {
        let range = to - from;
        let position = match axis {
            Axis::X => x,
            Axis::Y => y,
            Axis::Z => z,
        };
        let mut coordinate = position - from;
        match tiling {
            Tiling::ClampToEdge => {}
            Tiling::Repeat => coordinate = ((coordinate % range) + range) % range,
            Tiling::MirroredRepeat => {
                let tile = (coordinate / range).floor();
                let local = coordinate - tile * range;
                coordinate = if (tile as i64) & 1 == 0 {
                    local
                } else {
                    range - local
                };
            }
        }
        clamped_lerp(a, b, coordinate / range)
    }
}

fn select(thresholds: &[f64], value: f64) -> usize {
    thresholds
        .iter()
        .position(|t| value < *t)
        .unwrap_or(thresholds.len())
}

fn rarity_of(rarity: Rarity, value: f64) -> f64 {
    match rarity {
        Rarity::Type1 => {
            if value < -0.5 {
                0.75
            } else if value < 0.0 {
                1.0
            } else if value < 0.5 {
                1.5
            } else {
                2.0
            }
        }
        Rarity::Type2 => {
            if value < -0.75 {
                0.5
            } else if value < -0.5 {
                0.75
            } else if value < 0.5 {
                1.0
            } else if value < 0.75 {
                2.0
            } else {
                3.0
            }
        }
    }
}

struct Child<'a> {
    domain: Domain,
    grid: Grid,
    values: &'a [f64],
}

impl Child<'_> {
    fn at(&self, ix: i64, iy: i64, iz: i64) -> f64 {
        let [_, ny, nz] = self.grid.count().map(i64::from);
        let index = (ix * nz + iz) * ny + iy;
        usize::try_from(index)
            .ok()
            .and_then(|i| self.values.get(i))
            .copied()
            .unwrap_or(f64::NAN)
    }

    fn gather(&self, x: i32, y: i32, z: i32) -> f64 {
        let [ox, oy, oz] = self.grid.origin().map(i64::from);
        let [sx, _, sz] = self.grid.step().map(i64::from);
        let (x, y, z) = (i64::from(x), i64::from(y), i64::from(z));
        match self.domain {
            Domain::Quarts => self.at((x >> 2) - (ox >> 2), 0, (z >> 2) - (oz >> 2)),
            Domain::Columns => self.at((x - ox) / sx, 0, (z - oz) / sz),
            Domain::Corners { width, height } => {
                let w = i64::from(width);
                let h = i64::from(height);
                let fraction = |value: i64, size: i64| value.rem_euclid(size) as f64 / size as f64;
                let ix = x.div_euclid(w) - ox / w;
                let iy = y.div_euclid(h) - oy / h;
                let iz = z.div_euclid(w) - oz / w;
                lazy_lerp3(
                    fraction(x, w),
                    fraction(y, h),
                    fraction(z, w),
                    self.at(ix, iy, iz),
                    self.at(ix + 1, iy, iz),
                    self.at(ix, iy + 1, iz),
                    self.at(ix + 1, iy + 1, iz),
                    self.at(ix, iy, iz + 1),
                    self.at(ix + 1, iy, iz + 1),
                    self.at(ix, iy + 1, iz + 1),
                    self.at(ix + 1, iy + 1, iz + 1),
                )
            }
            Domain::Root => f64::NAN,
        }
    }
}

impl Evaluator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn output(&self, root: usize) -> Option<&[f64]> {
        let lanes = self.grids.first()?.lanes();
        let values = self.outputs.first()?;
        values.get(root * lanes..(root + 1) * lanes)
    }

    pub fn run(&mut self, instance: &Instance, grid: &Grid) -> Result<(), EvalError> {
        let result = self.run_passes(instance, grid);
        if result.is_err() {
            self.grids.clear();
        }
        result
    }

    fn run_passes(&mut self, instance: &Instance, grid: &Grid) -> Result<(), EvalError> {
        let program = &instance.program;
        self.grids.clear();
        for pass in &program.passes {
            let derived = match pass.domain {
                Domain::Root => *grid,
                domain => {
                    let parent = self.grids.get(pass.parent).ok_or(EvalError::Internal)?;
                    match domain {
                        Domain::Corners { width, height } => parent.corners(width, height)?,
                        Domain::Quarts => parent.quarts()?,
                        _ => parent.columns()?,
                    }
                }
            };
            self.grids.push(derived);
        }
        if self.outputs.len() < program.passes.len() {
            self.outputs.resize_with(program.passes.len(), Vec::new);
        }
        if self.registers.len() < program.max_registers {
            self.registers.resize_with(program.max_registers, Vec::new);
        }
        for register in &mut self.registers {
            register.resize(BATCH, 0.0);
        }
        self.lanes.ensure();
        for index in (0..program.passes.len()).rev() {
            let pass = program.passes.get(index).ok_or(EvalError::Internal)?;
            let mut out = self
                .outputs
                .get_mut(index)
                .map(std::mem::take)
                .unwrap_or_default();
            let result = self.run_pass(instance, index, pass, &mut out);
            if let Some(slot) = self.outputs.get_mut(index) {
                *slot = out;
            }
            result?;
        }
        Ok(())
    }

    fn run_pass(
        &mut self,
        instance: &Instance,
        index: usize,
        pass: &Pass,
        out: &mut Vec<f64>,
    ) -> Result<(), EvalError> {
        let grid = *self.grids.get(index).ok_or(EvalError::Internal)?;
        let single = instance.program.options.precision == Precision::Single;
        let lanes = grid.lanes();
        out.clear();
        out.resize(pass.exports.len() * lanes, 0.0);
        let mut start = 0;
        while start < lanes {
            let n = BATCH.min(lanes - start);
            self.lanes.fill(&grid, start, n);
            for op in &pass.tape {
                self.execute(instance, pass, op, n)?;
                if single {
                    let dst = op.dst();
                    if let Some(values) = self.registers.get_mut(dst as usize) {
                        values.iter_mut().take(n).for_each(|v| *v = round32(*v));
                    }
                }
            }
            for (slot, register) in pass.exports.iter().enumerate() {
                let source = read(&self.registers, *register);
                let offset = slot * lanes + start;
                if let (Some(target), Some(values)) =
                    (out.get_mut(offset..offset + n), source.get(..n))
                {
                    target.copy_from_slice(values);
                }
            }
            start += n;
        }
        Ok(())
    }

    fn execute(
        &mut self,
        instance: &Instance,
        pass: &Pass,
        op: &Op,
        n: usize,
    ) -> Result<(), EvalError> {
        let options = instance.program.options;
        let lanes = &self.lanes;
        let registers = &mut self.registers;
        match *op {
            Op::Constant { dst, value } => {
                let mut d = take(registers, dst);
                d.iter_mut().take(n).for_each(|v| *v = value);
                put(registers, dst, d);
            }
            Op::Noise {
                dst,
                noise,
                xz_scale,
                y_scale,
            } => {
                let mut d = take(registers, dst);
                let sampler = instance.noises.get(noise as usize);
                let coords = lanes.x.iter().zip(&lanes.y).zip(&lanes.z);
                for (v, ((x, y), z)) in d.iter_mut().zip(coords).take(n) {
                    *v = sampler.map_or(0.0, |s| s.sample(x * xz_scale, y * y_scale, z * xz_scale));
                }
                put(registers, dst, d);
            }
            Op::ShiftedNoise {
                dst,
                noise,
                xz_scale,
                y_scale,
                x,
                y,
                z,
            } => {
                let mut d = take(registers, dst);
                let sampler = instance.noises.get(noise as usize);
                let shifts = read(registers, x)
                    .iter()
                    .zip(read(registers, y))
                    .zip(read(registers, z));
                let coords = lanes.x.iter().zip(&lanes.y).zip(&lanes.z);
                for ((v, ((px, py), pz)), ((sx, sy), sz)) in
                    d.iter_mut().zip(coords).zip(shifts).take(n)
                {
                    *v = sampler.map_or(0.0, |s| {
                        s.sample(px * xz_scale + sx, py * y_scale + sy, pz * xz_scale + sz)
                    });
                }
                put(registers, dst, d);
            }
            Op::ShiftA { dst, noise } | Op::ShiftB { dst, noise } | Op::Shift { dst, noise } => {
                let mut d = take(registers, dst);
                let sampler = instance.noises.get(noise as usize);
                let coords = lanes.x.iter().zip(&lanes.y).zip(&lanes.z);
                for (v, ((x, y), z)) in d.iter_mut().zip(coords).take(n) {
                    let (a, b, c) = match op {
                        Op::ShiftA { .. } => (*x, 0.0, *z),
                        Op::ShiftB { .. } => (*z, *x, 0.0),
                        _ => (*x, *y, *z),
                    };
                    *v = sampler.map_or(0.0, |s| s.sample(a * 0.25, b * 0.25, c * 0.25)) * 4.0;
                }
                put(registers, dst, d);
            }
            Op::Blended { dst, index } => {
                let mut d = take(registers, dst);
                let sampler = instance.blended.get(index as usize);
                let coords = lanes.x.iter().zip(&lanes.y).zip(&lanes.z);
                for (v, ((x, y), z)) in d.iter_mut().zip(coords).take(n) {
                    *v = sampler.map_or(0.0, |s| s.sample(*x, *y, *z));
                }
                put(registers, dst, d);
            }
            Op::Gradient {
                dst,
                axis,
                tiling,
                from,
                to,
                from_value,
                to_value,
            } => {
                let mut d = take(registers, dst);
                let f = gradient(axis, tiling, from, to, from_value, to_value);
                let coords = lanes.x.iter().zip(&lanes.y).zip(&lanes.z);
                for (v, ((x, y), z)) in d.iter_mut().zip(coords).take(n) {
                    *v = f(*x, *y, *z);
                }
                put(registers, dst, d);
            }
            Op::Add { dst, a, b } => {
                let mut d = take(registers, dst);
                map2(&mut d, read(registers, a), read(registers, b), n, |a, b| {
                    a + b
                });
                put(registers, dst, d);
            }
            Op::Sub { dst, a, b } => {
                let mut d = take(registers, dst);
                map2(&mut d, read(registers, a), read(registers, b), n, |a, b| {
                    a - b
                });
                put(registers, dst, d);
            }
            Op::Mul { dst, a, b } => {
                let mut d = take(registers, dst);
                map2(&mut d, read(registers, a), read(registers, b), n, |a, b| {
                    if a == 0.0 { 0.0 } else { a * b }
                });
                put(registers, dst, d);
            }
            Op::Div { dst, a, b } => {
                let mut d = take(registers, dst);
                map2(&mut d, read(registers, a), read(registers, b), n, |a, b| {
                    if a == 0.0 { 0.0 } else { a / b }
                });
                put(registers, dst, d);
            }
            Op::Lerp {
                dst,
                alpha,
                first,
                second,
            } => {
                let mut d = take(registers, dst);
                let values = read(registers, alpha)
                    .iter()
                    .zip(read(registers, first))
                    .zip(read(registers, second));
                for (v, ((t, a), b)) in d.iter_mut().zip(values).take(n) {
                    *v = if *t == 0.0 {
                        *a
                    } else if *t == 1.0 {
                        *b
                    } else {
                        float_lerp(*t, *a, *b)
                    };
                }
                put(registers, dst, d);
            }
            Op::Select {
                dst,
                input,
                select: index,
            } => {
                let mut d = take(registers, dst);
                let compiled = pass
                    .selects
                    .get(index as usize)
                    .ok_or(EvalError::Internal)?;
                for (lane, (v, value)) in
                    d.iter_mut().zip(read(registers, input)).enumerate().take(n)
                {
                    let arm = compiled
                        .arms
                        .get(select(&compiled.thresholds, *value))
                        .copied()
                        .unwrap_or(u32::MAX);
                    *v = read(registers, arm).get(lane).copied().unwrap_or(f64::NAN);
                }
                put(registers, dst, d);
            }
            Op::Min { dst, a, b, bound } => {
                let mut d = take(registers, dst);
                map2(&mut d, read(registers, a), read(registers, b), n, |a, b| {
                    if a < bound { a } else { java_min(a, b) }
                });
                put(registers, dst, d);
            }
            Op::Max { dst, a, b, bound } => {
                let mut d = take(registers, dst);
                map2(&mut d, read(registers, a), read(registers, b), n, |a, b| {
                    if a > bound { a } else { java_max(a, b) }
                });
                put(registers, dst, d);
            }
            Op::Unary { dst, op, input } => {
                let mut d = take(registers, dst);
                let a = read(registers, input);
                match op {
                    UnaryOp::Abs => map1(&mut d, a, n, f64::abs),
                    UnaryOp::Square => map1(&mut d, a, n, |v| v * v),
                    UnaryOp::Cube => map1(&mut d, a, n, |v| v * v * v),
                    other => map1(&mut d, a, n, |v| apply_unary(other, v)),
                }
                put(registers, dst, d);
            }
            Op::Clamp {
                dst,
                input,
                min,
                max,
            } => {
                let mut d = take(registers, dst);
                map1(&mut d, read(registers, input), n, |v| clamp(v, min, max));
                put(registers, dst, d);
            }
            Op::RangeChoice {
                dst,
                input,
                min,
                max,
                inside,
                outside,
            } => {
                let mut d = take(registers, dst);
                let choices = read(registers, input)
                    .iter()
                    .zip(read(registers, inside))
                    .zip(read(registers, outside));
                for (v, ((x, a), b)) in d.iter_mut().zip(choices).take(n) {
                    *v = if min <= *x && *x < max { *a } else { *b };
                }
                put(registers, dst, d);
            }
            Op::Spline { dst, spline } => {
                let mut d = take(registers, dst);
                for (lane, v) in d.iter_mut().enumerate().take(n) {
                    let eval = SplineEval {
                        splines: &pass.splines,
                        registers,
                        rounding: options.rounding,
                        lane,
                    };
                    *v = eval.spline(spline as usize, 0);
                }
                put(registers, dst, d);
            }
            Op::Weird {
                dst,
                input,
                noise,
                rarity,
            } => {
                let mut d = take(registers, dst);
                let sampler = instance.noises.get(noise as usize);
                let coords = lanes.x.iter().zip(&lanes.y).zip(&lanes.z);
                for ((v, ((x, y), z)), value) in
                    d.iter_mut().zip(coords).zip(read(registers, input)).take(n)
                {
                    let r = rarity_of(rarity, *value);
                    *v = r * sampler.map_or(0.0, |s| s.sample(x / r, y / r, z / r).abs());
                }
                put(registers, dst, d);
            }
            Op::Gather {
                dst,
                pass: child,
                slot,
            } => {
                let child = child as usize;
                let grid = *self.grids.get(child).ok_or(EvalError::Internal)?;
                let domain = instance
                    .program
                    .passes
                    .get(child)
                    .map(|p| p.domain)
                    .ok_or(EvalError::Internal)?;
                let child_lanes = grid.lanes();
                let start = slot as usize * child_lanes;
                let values = self
                    .outputs
                    .get(child)
                    .and_then(|o| o.get(start..start + child_lanes))
                    .ok_or(EvalError::Internal)?;
                let source = Child {
                    domain,
                    grid,
                    values,
                };
                let mut d = take(registers, dst);
                let coords = lanes.xi.iter().zip(&lanes.yi).zip(&lanes.zi);
                for (v, ((x, y), z)) in d.iter_mut().zip(coords).take(n) {
                    *v = source.gather(*x, *y, *z);
                }
                put(registers, dst, d);
            }
        }
        Ok(())
    }
}
