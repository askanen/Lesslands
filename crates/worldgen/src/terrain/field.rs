use super::Shape;
use crate::density::{Evaluator, GraphError, Grid, Instance, NodeId, Precision, Program};
use crate::math::{floor_int, round32};
use crate::noise::{FbmParams, NoiseConfig, Sampler};
use crate::rng::Xoroshiro;
use crate::vanilla::dsl::{self, F, Lowering};
use crate::vanilla::{VanillaError, options};

pub fn lowering() -> Result<Lowering, VanillaError> {
    let mut lowering = Lowering::new();
    for (name, function) in crate::vanilla::router::definitions() {
        lowering
            .define(name, &function)
            .map_err(VanillaError::Graph)?;
    }
    Ok(lowering)
}

pub fn compile(functions: &[&F], precision: Precision) -> Result<Program, VanillaError> {
    let mut lowering = lowering()?;
    let roots = functions
        .iter()
        .map(|f| lowering.lower(f))
        .collect::<Result<Vec<NodeId>, _>>()
        .map_err(VanillaError::Graph)?;
    let graph = lowering.finish();
    Program::compile(&graph, &roots, options(precision)).map_err(VanillaError::Compile)
}

#[derive(Debug, Clone)]
pub struct Noise {
    name: &'static str,
    params: FbmParams,
    sampler: Sampler,
    single: bool,
}

fn seeded(seed: i64, name: &str, params: &FbmParams) -> Sampler {
    let mut random = Xoroshiro::from_seed(seed)
        .fork_positional()
        .from_hash_of(name);
    Sampler::new(&mut random, &NoiseConfig::Fbm(params.clone()))
}

impl Noise {
    pub fn new(seed: i64, name: &'static str, precision: Precision) -> Result<Self, VanillaError> {
        let params =
            dsl::noise_params(name).ok_or(VanillaError::Graph(GraphError::UnknownNoise))?;
        Ok(Self {
            name,
            sampler: seeded(seed, name, &params),
            params,
            single: precision == Precision::Single,
        })
    }

    pub fn reseeded(&self, seed: i64) -> Self {
        Self {
            sampler: seeded(seed, self.name, &self.params),
            ..self.clone()
        }
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let value = self.sampler.sample(x, y, z);
        if self.single { round32(value) } else { value }
    }
}

#[derive(Debug, Clone)]
enum PointKind {
    Noise {
        noise: Noise,
        xz_scale: f64,
        y_scale: f64,
    },
    Program(Instance),
}

#[derive(Debug, Clone)]
pub struct Point {
    kind: PointKind,
}

impl Point {
    pub fn new(function: &F, precision: Precision, seed: i64) -> Result<Self, VanillaError> {
        let kind = match function {
            F::Noise {
                noise,
                xz_scale,
                y_scale,
                shift: None,
            } => PointKind::Noise {
                noise: Noise::new(seed, noise, precision)?,
                xz_scale: *xz_scale,
                y_scale: *y_scale,
            },
            _ => PointKind::Program(Instance::new(compile(&[function], precision)?, seed)),
        };
        Ok(Self { kind })
    }

    pub fn reseeded(&self, seed: i64) -> Self {
        let kind = match &self.kind {
            PointKind::Noise {
                noise,
                xz_scale,
                y_scale,
            } => PointKind::Noise {
                noise: noise.reseeded(seed),
                xz_scale: *xz_scale,
                y_scale: *y_scale,
            },
            PointKind::Program(instance) => {
                PointKind::Program(Instance::new(instance.program().clone(), seed))
            }
        };
        Self { kind }
    }

    pub fn eval(&self, evaluator: &mut Evaluator, x: i32, y: i32, z: i32) -> f64 {
        match &self.kind {
            PointKind::Noise {
                noise,
                xz_scale,
                y_scale,
            } => noise.sample(
                f64::from(x) * xz_scale,
                f64::from(y) * y_scale,
                f64::from(z) * xz_scale,
            ),
            PointKind::Program(instance) => {
                let Ok(grid) = Grid::point(x, y, z) else {
                    return 0.0;
                };
                if evaluator.run(instance, &grid).is_err() {
                    return 0.0;
                }
                evaluator
                    .output(0)
                    .and_then(|v| v.first())
                    .copied()
                    .unwrap_or(0.0)
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct SurfaceLevel {
    instance: Instance,
    lower_bound: i32,
    cell_height: i32,
    min_y: i32,
    levels: u32,
}

impl SurfaceLevel {
    pub fn new(
        density: &F,
        upper_bound: &F,
        lower_bound: i32,
        cell_height: i32,
        shape: Shape,
        precision: Precision,
        seed: i64,
    ) -> Result<Self, VanillaError> {
        let program = compile(&[density, upper_bound], precision)?;
        let cell_height = cell_height.max(1);
        let levels = u32::try_from(shape.height / cell_height + 1).unwrap_or(1);
        Ok(Self {
            instance: Instance::new(program, seed),
            lower_bound,
            cell_height,
            min_y: shape.min_y,
            levels,
        })
    }

    pub fn reseeded(&self, seed: i64) -> Self {
        Self {
            instance: Instance::new(self.instance.program().clone(), seed),
            ..self.clone()
        }
    }

    pub fn fill(
        &self,
        evaluator: &mut Evaluator,
        levels: &mut SurfaceLevels,
        quart_min: [i32; 2],
        quart_count: [u32; 2],
    ) -> bool {
        levels.origin = quart_min;
        levels.count = quart_count;
        levels.values.clear();
        let Ok(grid) = Grid::new(
            [quart_min[0] * 4, self.min_y, quart_min[1] * 4],
            [4, self.cell_height, 4],
            [quart_count[0], self.levels, quart_count[1]],
        ) else {
            return false;
        };
        if evaluator.run(&self.instance, &grid).is_err() {
            return false;
        }
        let (Some(density), Some(upper)) = (evaluator.output(0), evaluator.output(1)) else {
            return false;
        };
        let per_column = self.levels as usize;
        let columns = quart_count[0] as usize * quart_count[1] as usize;
        for column in 0..columns {
            let base = column * per_column;
            let bound = upper.get(base).copied().unwrap_or(0.0);
            let start =
                floor_int(bound / f64::from(self.cell_height)).saturating_mul(self.cell_height);
            let mut found = self.lower_bound;
            if start > self.lower_bound {
                let mut y = start;
                while y >= self.lower_bound {
                    let level = (y - self.min_y) / self.cell_height;
                    let value = usize::try_from(level)
                        .ok()
                        .and_then(|l| density.get(base + l))
                        .copied()
                        .unwrap_or(0.0);
                    if value > 0.0 {
                        found = y;
                        break;
                    }
                    y -= self.cell_height;
                }
            }
            levels.values.push(found);
        }
        true
    }
}

#[derive(Debug, Clone, Default)]
pub struct SurfaceLevels {
    origin: [i32; 2],
    count: [u32; 2],
    values: Vec<i32>,
}

impl SurfaceLevels {
    pub fn quart(&self, qx: i32, qz: i32) -> Option<i32> {
        let (ix, iz) = (qx - self.origin[0], qz - self.origin[1]);
        if ix < 0 || iz < 0 || ix >= self.count[0] as i32 || iz >= self.count[1] as i32 {
            return None;
        }
        self.values
            .get(ix as usize * self.count[1] as usize + iz as usize)
            .copied()
    }

    pub fn at(&self, x: i32, z: i32) -> i32 {
        self.quart(x >> 2, z >> 2).unwrap_or(i32::MIN / 4)
    }

    pub fn max_in(&self, x0: i32, z0: i32, x1: i32, z1: i32) -> i32 {
        let mut highest = i32::MIN / 4;
        for qx in (x0 >> 2)..=(x1 >> 2) {
            for qz in (z0 >> 2)..=(z1 >> 2) {
                if let Some(v) = self.quart(qx, qz) {
                    highest = highest.max(v);
                }
            }
        }
        highest
    }
}
