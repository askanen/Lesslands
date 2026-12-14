use super::NoiseParams;
use super::perlin::PerlinNoise;
use crate::rng::Xoroshiro;

pub const INPUT_FACTOR: f64 = 1.018_126_888_217_522_7;

#[derive(Debug, Clone, PartialEq)]
pub struct NormalNoise {
    first: PerlinNoise,
    second: PerlinNoise,
    value_factor: f64,
    max_value: f64,
}

impl NormalNoise {
    pub fn new(random: &mut Xoroshiro, params: &NoiseParams) -> Self {
        let first = PerlinNoise::new(random, params);
        let second = PerlinNoise::new(random, params);
        let value_factor = params.value_factor();
        let max_value = (first.max_value() + second.max_value()) * value_factor;
        Self {
            first,
            second,
            value_factor,
            max_value,
        }
    }

    pub fn max_value(&self) -> f64 {
        self.max_value
    }

    pub fn value_factor(&self) -> f64 {
        self.value_factor
    }

    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let x2 = x * INPUT_FACTOR;
        let y2 = y * INPUT_FACTOR;
        let z2 = z * INPUT_FACTOR;
        (self.first.sample(x, y, z) + self.second.sample(x2, y2, z2)) * self.value_factor
    }
}
