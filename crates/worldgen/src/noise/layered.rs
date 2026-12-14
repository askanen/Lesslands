use super::blended::BlendedParams;
use super::improved::ImprovedNoise;
use crate::math::{clamp, float_lerp, pow2, wrap};
use crate::rng::RandomSource;

const BASE_SCALE: f64 = 684.412;
const LIMIT_FACTOR: f64 = 0.999_984_74;
const MAIN_FACTOR: f64 = 12.75;
const LIMIT_FIRST_OCTAVE: i32 = -15;
const MAIN_FIRST_OCTAVE: i32 = -7;

#[derive(Debug, Clone, PartialEq)]
struct SmearedLayer {
    noise: ImprovedNoise,
    smear: f64,
    frequency: f64,
    amplitude: f64,
}

#[derive(Debug, Clone, PartialEq)]
struct SmearedStack {
    layers: Vec<SmearedLayer>,
}

impl SmearedStack {
    fn new(
        random: &mut impl RandomSource,
        first_octave: i32,
        smear: f64,
        value_factor: f64,
    ) -> Self {
        let octaves = first_octave.saturating_neg().saturating_add(1).max(0);
        let mut factor = 1.0;
        let mut value_factor = value_factor / (pow2(octaves) - 1.0);
        let mut layers = Vec::with_capacity(octaves as usize);
        for _ in 0..octaves {
            layers.push(SmearedLayer {
                noise: ImprovedNoise::new(random),
                smear: smear * factor,
                frequency: factor,
                amplitude: value_factor,
            });
            factor /= 2.0;
            value_factor *= 2.0;
        }
        Self { layers }
    }

    fn max_value(&self) -> f64 {
        self.layers.iter().fold(0.0, |acc, l| {
            acc + (l.smear.abs() + 2.0) * l.amplitude.abs()
        })
    }

    fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let mut value = 0.0;
        for layer in &self.layers {
            let f = layer.frequency;
            let (sx, sy, sz) = (x * f, y * f, z * f);
            value += layer.amplitude
                * layer
                    .noise
                    .sample_smeared(wrap(sx), wrap(sy), wrap(sz), layer.smear, sy);
        }
        value
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayeredBlendedNoise {
    min_limit: SmearedStack,
    max_limit: SmearedStack,
    main: SmearedStack,
    xz_multiplier: f64,
    y_multiplier: f64,
    xz_factor: f64,
    y_factor: f64,
    max_value: f64,
}

impl LayeredBlendedNoise {
    pub fn new(random: &mut impl RandomSource, params: &BlendedParams) -> Self {
        let xz_multiplier = BASE_SCALE * params.xz_scale;
        let y_multiplier = BASE_SCALE * params.y_scale;
        let limit_smear = y_multiplier * params.smear_scale_multiplier;
        let main_smear = limit_smear / params.y_factor;
        let min_limit = SmearedStack::new(random, LIMIT_FIRST_OCTAVE, limit_smear, LIMIT_FACTOR);
        let max_limit = SmearedStack::new(random, LIMIT_FIRST_OCTAVE, limit_smear, LIMIT_FACTOR);
        let main = SmearedStack::new(random, MAIN_FIRST_OCTAVE, main_smear, MAIN_FACTOR);
        let max_value = min_limit.max_value().max(max_limit.max_value());
        Self {
            min_limit,
            max_limit,
            main,
            xz_multiplier,
            y_multiplier,
            xz_factor: params.xz_factor,
            y_factor: params.y_factor,
            max_value,
        }
    }

    pub fn max_value(&self) -> f64 {
        self.max_value
    }

    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let xx = x * self.xz_multiplier;
        let yy = y * self.y_multiplier;
        let zz = z * self.xz_multiplier;
        let main = self
            .main
            .sample(xx / self.xz_factor, yy / self.y_factor, zz / self.xz_factor);
        let main = clamp(main + 0.5, 0.0, 1.0);
        if main == 0.0 {
            self.min_limit.sample(xx, yy, zz)
        } else if main == 1.0 {
            self.max_limit.sample(xx, yy, zz)
        } else {
            float_lerp(
                main,
                self.min_limit.sample(xx, yy, zz),
                self.max_limit.sample(xx, yy, zz),
            )
        }
    }
}

pub fn layered_max_value(params: &BlendedParams) -> f64 {
    let y_multiplier = BASE_SCALE * params.y_scale;
    let limit_smear = (y_multiplier * params.smear_scale_multiplier).abs();
    let octaves = LIMIT_FIRST_OCTAVE.saturating_neg() + 1;
    let mut factor = 1.0;
    let mut value_factor = LIMIT_FACTOR / (pow2(octaves) - 1.0);
    let mut total = 0.0;
    for _ in 0..octaves {
        total += (limit_smear * factor + 2.0) * value_factor;
        factor /= 2.0;
        value_factor *= 2.0;
    }
    total
}
