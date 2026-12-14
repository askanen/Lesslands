use super::perlin::{PerlinNoise, edge_value, lowest_value_factor};
use crate::math::{clamped_lerp, wrap};
use crate::rng::RandomSource;

const LIMIT_OCTAVES: [f64; 16] = [1.0; 16];
const MAIN_OCTAVES: [f64; 8] = [1.0; 8];
const BASE_SCALE: f64 = 684.412;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlendedParams {
    pub xz_scale: f64,
    pub y_scale: f64,
    pub xz_factor: f64,
    pub y_factor: f64,
    pub smear_scale_multiplier: f64,
}

impl BlendedParams {
    pub fn is_valid(&self) -> bool {
        [
            self.xz_scale,
            self.y_scale,
            self.xz_factor,
            self.y_factor,
            self.smear_scale_multiplier,
        ]
        .iter()
        .all(|value| value.is_finite())
    }

    pub fn max_value(&self) -> f64 {
        let y_multiplier = BASE_SCALE * self.y_scale;
        edge_value(
            &LIMIT_OCTAVES,
            lowest_value_factor(LIMIT_OCTAVES.len()),
            y_multiplier + 2.0,
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlendedNoise {
    min_limit: PerlinNoise,
    max_limit: PerlinNoise,
    main: PerlinNoise,
    xz_multiplier: f64,
    y_multiplier: f64,
    xz_factor: f64,
    y_factor: f64,
    smear_scale_multiplier: f64,
    max_value: f64,
}

impl BlendedNoise {
    pub fn new(random: &mut impl RandomSource, params: &BlendedParams) -> Self {
        let min_limit = PerlinNoise::new_legacy(random, -15, &LIMIT_OCTAVES);
        let max_limit = PerlinNoise::new_legacy(random, -15, &LIMIT_OCTAVES);
        let main = PerlinNoise::new_legacy(random, -7, &MAIN_OCTAVES);
        let y_multiplier = BASE_SCALE * params.y_scale;
        let max_value = min_limit.edge_value(y_multiplier + 2.0);
        Self {
            min_limit,
            max_limit,
            main,
            xz_multiplier: BASE_SCALE * params.xz_scale,
            y_multiplier,
            xz_factor: params.xz_factor,
            y_factor: params.y_factor,
            smear_scale_multiplier: params.smear_scale_multiplier,
            max_value,
        }
    }

    pub fn max_value(&self) -> f64 {
        self.max_value
    }

    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let scaled_x = x * self.xz_multiplier;
        let scaled_y = y * self.y_multiplier;
        let scaled_z = z * self.xz_multiplier;
        let factored_x = scaled_x / self.xz_factor;
        let factored_y = scaled_y / self.y_factor;
        let factored_z = scaled_z / self.xz_factor;
        let smear = self.y_multiplier * self.smear_scale_multiplier;
        let factored_smear = smear / self.y_factor;
        let mut value = 0.0;
        let mut factor = 1.0;
        for i in 0..MAIN_OCTAVES.len() {
            if let Some(noise) = self.main.octave(i) {
                value += noise.sample_smeared(
                    wrap(factored_x * factor),
                    wrap(factored_y * factor),
                    wrap(factored_z * factor),
                    factored_smear * factor,
                    factored_y * factor,
                ) / factor;
            }
            factor /= 2.0;
        }
        value = (value / 10.0 + 1.0) / 2.0;
        factor = 1.0;
        let mut min = 0.0;
        let mut max = 0.0;
        for i in 0..LIMIT_OCTAVES.len() {
            let xx = wrap(scaled_x * factor);
            let yy = wrap(scaled_y * factor);
            let zz = wrap(scaled_z * factor);
            let smear_here = smear * factor;
            if value < 1.0
                && let Some(noise) = self.min_limit.octave(i)
            {
                min += noise.sample_smeared(xx, yy, zz, smear_here, scaled_y * factor) / factor;
            }
            if value > 0.0
                && let Some(noise) = self.max_limit.octave(i)
            {
                max += noise.sample_smeared(xx, yy, zz, smear_here, scaled_y * factor) / factor;
            }
            factor /= 2.0;
        }
        clamped_lerp(min / 512.0, max / 512.0, value) / 128.0
    }
}
