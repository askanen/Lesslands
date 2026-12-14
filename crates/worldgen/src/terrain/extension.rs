use super::field::Noise;
use super::{Block, Shape};
use crate::density::Precision;
use crate::vanilla::VanillaError;
use crate::vanilla::biomes::Biome;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IcebergShape {
    pub surface_scale: f64,
    pub pillar_scale: f64,
    pub threshold: f64,
    pub height_factor: f64,
    pub height_offset: f64,
    pub roof_base: f64,
    pub roof_scale: f64,
    pub depth_factor: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillarShape {
    pub surface_scale: f64,
    pub pillar_scale: f64,
    pub pillar_frequency: f64,
    pub roof_frequency: f64,
    pub height_factor: f64,
    pub roof_base: f64,
    pub roof_scale: f64,
    pub base_y: i32,
}

pub const ICEBERGS: IcebergShape = IcebergShape {
    surface_scale: 8.25,
    pillar_scale: 15.0,
    threshold: 1.7,
    height_factor: 1.1,
    height_offset: 2.0,
    roof_base: 14.0,
    roof_scale: 40.0,
    depth_factor: 1.0,
};

pub const HOODOOS: PillarShape = PillarShape {
    surface_scale: 8.25,
    pillar_scale: 15.0,
    pillar_frequency: 0.2,
    roof_frequency: 0.75,
    height_factor: 2.5,
    roof_base: 24.0,
    roof_scale: 50.0,
    base_y: 64,
};

#[derive(Debug, Clone)]
pub struct Extensions {
    iceberg_surface: Noise,
    iceberg_pillar: Noise,
    iceberg_roof: Noise,
    badlands_surface: Noise,
    badlands_pillar: Noise,
    badlands_roof: Noise,
}

impl Extensions {
    pub fn new(seed: i64, precision: Precision) -> Result<Self, VanillaError> {
        Ok(Self {
            iceberg_surface: Noise::new(seed, "minecraft:iceberg_surface", precision)?,
            iceberg_pillar: Noise::new(seed, "minecraft:iceberg_pillar", precision)?,
            iceberg_roof: Noise::new(seed, "minecraft:iceberg_pillar_roof", precision)?,
            badlands_surface: Noise::new(seed, "minecraft:badlands_surface", precision)?,
            badlands_pillar: Noise::new(seed, "minecraft:badlands_pillar", precision)?,
            badlands_roof: Noise::new(seed, "minecraft:badlands_pillar_roof", precision)?,
        })
    }

    pub fn reseeded(&self, seed: i64) -> Self {
        Self {
            iceberg_surface: self.iceberg_surface.reseeded(seed),
            iceberg_pillar: self.iceberg_pillar.reseeded(seed),
            iceberg_roof: self.iceberg_roof.reseeded(seed),
            badlands_surface: self.badlands_surface.reseeded(seed),
            badlands_pillar: self.badlands_pillar.reseeded(seed),
            badlands_roof: self.badlands_roof.reseeded(seed),
        }
    }

    fn sample(&self, noise: &Noise, x: f64, z: f64) -> f64 {
        noise.sample(x, 0.0, z)
    }

    pub fn apply(
        &self,
        shape: Shape,
        origin: [i32; 2],
        blocks: &mut [Block],
        biomes: &[Biome],
        quarts_y: usize,
    ) {
        let levels = shape.levels();
        let sea_quart = usize::try_from((shape.sea_level - shape.min_y) >> 2).unwrap_or(0);
        for lx in 0..16usize {
            for lz in 0..16usize {
                let index = ((lx >> 2) * 4 + (lz >> 2)) * quarts_y
                    + sea_quart.min(quarts_y.saturating_sub(1));
                let Some(biome) = biomes.get(index).copied() else {
                    continue;
                };
                let base = (lx * 16 + lz) * levels;
                let Some(column) = blocks.get_mut(base..base + levels) else {
                    continue;
                };
                let (x, z) = (origin[0] + lx as i32, origin[1] + lz as i32);
                match biome {
                    Biome::FrozenOcean | Biome::DeepFrozenOcean => {
                        self.iceberg(shape, x, z, column);
                    }
                    Biome::ErodedBadlands => self.hoodoo(shape, x, z, column),
                    _ => {}
                }
            }
        }
    }

    fn iceberg(&self, shape: Shape, x: i32, z: i32, column: &mut [Block]) {
        let s = ICEBERGS;
        let (fx, fz) = (f64::from(x), f64::from(z));
        let surface = self.sample(&self.iceberg_surface, fx, fz).abs() * s.surface_scale;
        let pillar = self.sample(&self.iceberg_pillar, fx * 1.28, fz * 1.28) * s.pillar_scale;
        let strength = surface.min(pillar);
        if strength <= s.threshold {
            return;
        }
        let roof = self.sample(&self.iceberg_roof, fx * 1.17, fz * 1.17).abs() * 1.5;
        let above = (strength * strength * s.height_factor - s.height_offset)
            .min((roof * s.roof_scale).ceil() + s.roof_base)
            .floor() as i32;
        let below = (strength * s.depth_factor * 4.0).floor() as i32;
        let top = shape.sea_level + above;
        let bottom = shape.sea_level - below;
        for y in (bottom..=top).rev() {
            let Some(level) = usize::try_from(y - shape.min_y).ok() else {
                continue;
            };
            let Some(slot) = column.get_mut(level) else {
                continue;
            };
            if !(slot.is_air() || *slot == Block::Water) {
                break;
            }
            *slot = Block::PackedIce;
        }
    }

    fn hoodoo(&self, shape: Shape, x: i32, z: i32, column: &mut [Block]) {
        let s = HOODOOS;
        let (fx, fz) = (f64::from(x), f64::from(z));
        let surface = self.sample(&self.badlands_surface, fx, fz).abs() * s.surface_scale;
        let pillar = self.sample(
            &self.badlands_pillar,
            fx * s.pillar_frequency,
            fz * s.pillar_frequency,
        ) * s.pillar_scale;
        let strength = surface.min(pillar);
        if strength <= 0.0 {
            return;
        }
        let roof = self
            .sample(
                &self.badlands_roof,
                fx * s.roof_frequency,
                fz * s.roof_frequency,
            )
            .abs()
            * 1.5;
        let height = (strength * strength * s.height_factor)
            .min((roof * s.roof_scale).ceil() + s.roof_base)
            .floor() as i32;
        let top = s.base_y + height;
        for y in (shape.min_y..=top).rev() {
            let Some(level) = usize::try_from(y - shape.min_y).ok() else {
                continue;
            };
            let Some(slot) = column.get_mut(level) else {
                continue;
            };
            if !slot.is_air() {
                break;
            }
            *slot = Block::Stone;
        }
    }
}
