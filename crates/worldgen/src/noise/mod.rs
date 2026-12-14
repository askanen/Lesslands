mod blended;
mod improved;
mod normal;
mod perlin;

use std::fmt;

pub use blended::{BlendedNoise, BlendedParams};
pub use improved::ImprovedNoise;
pub use normal::{INPUT_FACTOR, NormalNoise};
pub use perlin::PerlinNoise;

pub const MAX_OCTAVES: usize = 64;
pub const MIN_FIRST_OCTAVE: i32 = -256;
pub const MAX_FIRST_OCTAVE: i32 = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseParamsError {
    NoAmplitudes,
    TooManyOctaves,
    FirstOctaveOutOfRange,
    AmplitudeNotFinite,
}

impl fmt::Display for NoiseParamsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoAmplitudes => "a noise needs at least one amplitude",
            Self::TooManyOctaves => "too many octaves in a noise",
            Self::FirstOctaveOutOfRange => "first octave out of range",
            Self::AmplitudeNotFinite => "a noise amplitude is not finite",
        })
    }
}

impl std::error::Error for NoiseParamsError {}

#[derive(Debug, Clone, PartialEq)]
pub struct NoiseParams {
    first_octave: i32,
    amplitudes: Vec<f64>,
}

impl NoiseParams {
    pub fn new(first_octave: i32, amplitudes: Vec<f64>) -> Result<Self, NoiseParamsError> {
        if amplitudes.is_empty() {
            return Err(NoiseParamsError::NoAmplitudes);
        }
        if amplitudes.len() > MAX_OCTAVES {
            return Err(NoiseParamsError::TooManyOctaves);
        }
        if !(MIN_FIRST_OCTAVE..=MAX_FIRST_OCTAVE).contains(&first_octave) {
            return Err(NoiseParamsError::FirstOctaveOutOfRange);
        }
        if amplitudes.iter().any(|a| !a.is_finite()) {
            return Err(NoiseParamsError::AmplitudeNotFinite);
        }
        Ok(Self {
            first_octave,
            amplitudes,
        })
    }

    pub fn first_octave(&self) -> i32 {
        self.first_octave
    }

    pub fn amplitudes(&self) -> &[f64] {
        &self.amplitudes
    }

    pub fn value_factor(&self) -> f64 {
        let mut nonzero = self
            .amplitudes
            .iter()
            .enumerate()
            .filter(|(_, a)| **a != 0.0)
            .map(|(i, _)| i);
        let span = match (nonzero.next(), nonzero.next_back()) {
            (Some(min), Some(max)) => (max - min + 1) as f64,
            (Some(_), None) => 1.0,
            (None, _) => f64::NEG_INFINITY,
        };
        let deviation = 0.1 * (1.0 + 1.0 / span);
        (1.0 / 6.0) / deviation
    }

    pub fn perlin_max_value(&self) -> f64 {
        perlin::edge_value(
            &self.amplitudes,
            perlin::lowest_value_factor(self.amplitudes.len()),
            2.0,
        )
    }

    pub fn normal_max_value(&self) -> f64 {
        let perlin = self.perlin_max_value();
        (perlin + perlin) * self.value_factor()
    }
}
