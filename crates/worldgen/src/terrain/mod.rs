pub mod aquifer;
mod bands;
pub mod block;
pub mod carver;
mod extension;
pub mod field;
pub mod material;
pub mod surface;
mod trig;

use lesslands_types::ChunkPos;

pub use bands::{BANDS, Bands};
pub use block::{BLOCKS, Block, MissingBlock, Palette};
pub use carver::{CarveMask, Carver};

use self::aquifer::{Aquifer, AquiferChunk, AquiferScratch, Global};
use self::carver::{CARVER_RANDOM, RANGE, Target};
use self::extension::Extensions;
use self::field::{Point, SurfaceLevel, SurfaceLevels};
use self::surface::{BlockContext, ColumnContext, SurfaceSystem};
use crate::density::{Evaluator, Precision};
use crate::generator::GenerateError;
use crate::math::{floor_int, lerp2, round32};
use crate::rng::{Xoroshiro, XoroshiroPositional};
use crate::vanilla::biomes::Biome;
use crate::vanilla::{VanillaError, aquifer as defs, carvers, surface_bedrock};

pub const AQUIFER_RANDOM: &str = "minecraft:aquifer";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub min_y: i32,
    pub height: i32,
    pub sea_level: i32,
}

impl Shape {
    pub fn levels(self) -> usize {
        usize::try_from(self.height).unwrap_or(0)
    }

    pub fn volume(self) -> usize {
        16 * 16 * self.levels()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stage {
    Noise,
    Surface,
    #[default]
    Carvers,
}

#[derive(Debug, Clone)]
pub struct Terrain {
    shape: Shape,
    precision: Precision,
    seed: i64,
    aquifer: Aquifer,
    surface_level: SurfaceLevel,
    surface: SurfaceSystem,
    carvers: Vec<(Carver, XoroshiroPositional)>,
    extensions: Extensions,
}

#[derive(Debug, Default)]
pub struct Scratch {
    evaluator: Evaluator,
    aquifer: AquiferScratch,
    levels: SurfaceLevels,
    heights: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainChunk {
    pub pos: ChunkPos,
    pub shape: Shape,
    pub blocks: Vec<Block>,
    pub carved: CarveMask,
}

impl TerrainChunk {
    pub fn index(&self, lx: usize, y: i32, lz: usize) -> Option<usize> {
        let level = usize::try_from(y - self.shape.min_y).ok()?;
        (lx < 16 && lz < 16 && level < self.shape.levels())
            .then(|| (lx * 16 + lz) * self.shape.levels() + level)
    }

    pub fn block(&self, lx: usize, y: i32, lz: usize) -> Block {
        self.index(lx, y, lz)
            .and_then(|i| self.blocks.get(i))
            .copied()
            .unwrap_or(Block::Air)
    }
}

fn carver_randoms(seed: i64) -> Vec<(Carver, XoroshiroPositional)> {
    let root = Xoroshiro::from_seed(seed).fork_positional();
    carvers::OVERWORLD
        .iter()
        .enumerate()
        .map(|(i, carver)| {
            let name = format!("{CARVER_RANDOM}/{i}");
            (*carver, root.from_hash_of(&name).fork_positional())
        })
        .collect()
}

impl Terrain {
    pub fn new(shape: Shape, precision: Precision, seed: i64) -> Result<Self, VanillaError> {
        let random = Xoroshiro::from_seed(seed).fork_positional();
        Ok(Self {
            shape,
            precision,
            seed,
            aquifer: Aquifer {
                random: random.from_hash_of(AQUIFER_RANDOM).fork_positional(),
                barrier: Point::new(&defs::barrier(), precision, seed)?,
                floodedness: Point::new(&defs::fluid_level_floodedness(), precision, seed)?,
                spread: Point::new(&defs::fluid_level_spread(), precision, seed)?,
                lava: Point::new(&defs::lava(), precision, seed)?,
                exclusion: Point::new(&defs::exclusion(), precision, seed)?,
                global: Global {
                    sea_level: shape.sea_level,
                    fluid: Block::Water,
                },
            },
            surface_level: SurfaceLevel::new(
                &defs::surface_level_density(),
                &defs::surface_level_upper_bound(),
                defs::SURFACE_LEVEL_LOWER_BOUND,
                defs::SURFACE_LEVEL_CELL_HEIGHT,
                shape,
                precision,
                seed,
            )?,
            surface: SurfaceSystem::new(
                &surface_bedrock::overworld(),
                precision,
                seed,
                shape.min_y,
                shape.height,
            )?,
            carvers: carver_randoms(seed),
            extensions: Extensions::new(seed, precision)?,
        })
    }

    pub fn reseeded(&self, seed: i64) -> Self {
        let random = Xoroshiro::from_seed(seed).fork_positional();
        Self {
            shape: self.shape,
            precision: self.precision,
            seed,
            aquifer: Aquifer {
                random: random.from_hash_of(AQUIFER_RANDOM).fork_positional(),
                barrier: self.aquifer.barrier.reseeded(seed),
                floodedness: self.aquifer.floodedness.reseeded(seed),
                spread: self.aquifer.spread.reseeded(seed),
                lava: self.aquifer.lava.reseeded(seed),
                exclusion: self.aquifer.exclusion.reseeded(seed),
                global: self.aquifer.global,
            },
            surface_level: self.surface_level.reseeded(seed),
            surface: self.surface.reseeded(seed),
            carvers: carver_randoms(seed),
            extensions: self.extensions.reseeded(seed),
        }
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }

    pub fn shape(&self) -> Shape {
        self.shape
    }

    pub fn surface(&self) -> &SurfaceSystem {
        &self.surface
    }

    pub fn build(
        &self,
        scratch: &mut Scratch,
        pos: ChunkPos,
        density: &[f64],
        biomes: &[Biome],
        quarts_y: usize,
        stage: Stage,
    ) -> Result<TerrainChunk, GenerateError> {
        let shape = self.shape;
        let levels = shape.levels();
        if density.len() < shape.volume() {
            return Err(GenerateError::Failed("terrain density is too short"));
        }
        let (x0, z0) = (pos.x * 16, pos.z * 16);
        let Scratch {
            evaluator,
            aquifer: aquifer_scratch,
            levels: surface_levels,
            heights,
        } = scratch;
        let quart_min = [
            (x0 - 5).div_euclid(16) * 4 - 12,
            (z0 - 5).div_euclid(16) * 4 - 4,
        ];
        let quart_max = [
            ((x0 + 15 - 5).div_euclid(16) + 1) * 4 + 7,
            ((z0 + 15 - 5).div_euclid(16) + 1) * 4 + 7,
        ];
        let count = [
            u32::try_from(quart_max[0] - quart_min[0] + 1).unwrap_or(1),
            u32::try_from(quart_max[1] - quart_min[1] + 1).unwrap_or(1),
        ];
        if !self
            .surface_level
            .fill(evaluator, surface_levels, quart_min, count)
        {
            return Err(GenerateError::Failed("surface level evaluation failed"));
        }
        let mut blocks = vec![Block::Air; shape.volume()];
        let mut carved = CarveMask::new(levels);
        let mut aquifer = AquiferChunk::new(
            &self.aquifer,
            surface_levels,
            aquifer_scratch,
            evaluator,
            [x0, shape.min_y, z0],
            [16, shape.height, 16],
        );
        for lx in 0..16usize {
            for lz in 0..16usize {
                let base = (lx * 16 + lz) * levels;
                for level in (0..levels).rev() {
                    let y = shape.min_y + level as i32;
                    let value = density.get(base + level).copied().unwrap_or(0.0);
                    let block = aquifer
                        .substance(x0 + lx as i32, y, z0 + lz as i32, value)
                        .unwrap_or(Block::Stone);
                    if let Some(slot) = blocks.get_mut(base + level) {
                        *slot = block;
                    }
                }
            }
        }
        let corners = [
            f64::from(surface_levels.at(x0, z0)),
            f64::from(surface_levels.at(x0 + 16, z0)),
            f64::from(surface_levels.at(x0, z0 + 16)),
            f64::from(surface_levels.at(x0 + 16, z0 + 16)),
        ];
        if stage != Stage::Noise {
            self.extensions
                .apply(shape, [x0, z0], &mut blocks, biomes, quarts_y);
            heights.clear();
            for column in 0..256 {
                let base = column * levels;
                let top = (0..levels)
                    .rev()
                    .find(|l| blocks.get(base + l).is_some_and(|b| !b.is_air()))
                    .map_or(shape.min_y, |l| shape.min_y + l as i32 + 1);
                heights.push(top);
            }
            let veins = self
                .surface
                .run_veins(evaluator, [x0, z0])
                .map_err(|_| GenerateError::Failed("ore vein evaluation failed"))?;
            for lx in 0..16usize {
                for lz in 0..16usize {
                    let (x, z) = (x0 + lx as i32, z0 + lz as i32);
                    let surface_depth = self.surface.surface_depth(x, z);
                    let tx = lx as f64 / 16.0;
                    let tz = lz as f64 / 16.0;
                    let mut level = lerp2(tx, tz, corners[0], corners[1], corners[2], corners[3]);
                    if self.precision == Precision::Single {
                        level = round32(level);
                    }
                    let steep = steep(heights, lx, lz);
                    let column = self.surface.column(ColumnContext {
                        x,
                        z,
                        lx,
                        lz,
                        surface_depth,
                        min_surface_level: floor_int(level) + surface_depth - 8,
                        steep,
                        biomes,
                        quarts_y,
                        veins: veins.as_ref(),
                        evaluator,
                    });
                    surface_column(column, &mut blocks, (lx * 16 + lz) * levels, shape);
                }
            }
        }
        if stage == Stage::Carvers {
            let mut aquifer = AquiferChunk::new(
                &self.aquifer,
                surface_levels,
                aquifer_scratch,
                evaluator,
                [x0, shape.min_y, z0],
                [16, shape.height, 16],
            );
            let mut substance = |x, y, z| aquifer.substance(x, y, z, 0.0);
            let mut target = Target {
                origin: [x0, z0],
                min_y: shape.min_y,
                height: shape.height,
                blocks: &mut blocks,
                mask: &mut carved,
                substance: &mut substance,
            };
            for dx in -RANGE..=RANGE {
                for dz in -RANGE..=RANGE {
                    let source = [pos.x.saturating_add(dx), pos.z.saturating_add(dz)];
                    for (carver, random) in &self.carvers {
                        carver.carve(random, source, &mut target);
                    }
                }
            }
        }
        Ok(TerrainChunk {
            pos,
            shape,
            blocks,
            carved,
        })
    }
}

fn steep(heights: &[i32], lx: usize, lz: usize) -> bool {
    let at = |x: usize, z: usize| heights.get(x * 16 + z).copied().unwrap_or(0);
    let north = at(lx, lz.saturating_sub(1));
    let south = at(lx, (lz + 1).min(15));
    if south >= north + 4 {
        return true;
    }
    let west = at(lx.saturating_sub(1), lz);
    let east = at((lx + 1).min(15), lz);
    west >= east + 4
}

fn surface_column(mut column: surface::Column, blocks: &mut [Block], base: usize, shape: Shape) {
    let levels = shape.levels();
    let mut stone_above = 0;
    let mut water_height: Option<i32> = None;
    let mut next_ceiling = i32::MAX;
    for level in (0..levels).rev() {
        let y = shape.min_y + level as i32;
        let Some(block) = blocks.get(base + level).copied() else {
            continue;
        };
        if block.is_air() {
            stone_above = 0;
            water_height = None;
            continue;
        }
        if block.is_fluid() {
            if water_height.is_none() {
                water_height = Some(y + 1);
            }
            continue;
        }
        if next_ceiling >= y {
            next_ceiling = i32::MIN / 4;
            for below in (0..level).rev() {
                if blocks.get(base + below).is_some_and(|b| !b.is_solid()) {
                    next_ceiling = shape.min_y + below as i32 + 1;
                    break;
                }
            }
        }
        stone_above += 1;
        let stone_below = y - next_ceiling + 1;
        if block != Block::Stone {
            continue;
        }
        if let Some(new) = column.apply(BlockContext {
            y,
            stone_above,
            stone_below,
            water_height,
        }) && let Some(slot) = blocks.get_mut(base + level)
        {
            *slot = new;
        }
    }
}
