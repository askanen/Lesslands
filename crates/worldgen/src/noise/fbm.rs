use super::improved::ImprovedNoise;
use super::normal::INPUT_FACTOR;
use super::{MAX_FIRST_OCTAVE, MAX_OCTAVES, MIN_FIRST_OCTAVE, NoiseParamsError};
use crate::math::{pow2, wrap};
use crate::rng::Xoroshiro;

pub const TARGET_DEVIATION: f64 = 0.333_333_333_333_333_3;
pub const PERLIN_DEVIATION: f64 = 0.270_224_783_124_521_1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Normalize {
    Disabled,
    #[default]
    Enabled,
    Legacy,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FbmParams {
    base_amplitude: f64,
    base_octave: i32,
    octave_count: usize,
    normalize: Normalize,
    amplitude_modifiers: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Octave {
    index: i32,
    frequency: f64,
    amplitude: f64,
}

impl FbmParams {
    pub fn new(
        base_amplitude: f64,
        base_octave: i32,
        octave_count: usize,
        normalize: Normalize,
        amplitude_modifiers: Vec<f64>,
    ) -> Result<Self, NoiseParamsError> {
        if octave_count == 0 {
            return Err(NoiseParamsError::NoAmplitudes);
        }
        if octave_count > MAX_OCTAVES || amplitude_modifiers.len() > MAX_OCTAVES {
            return Err(NoiseParamsError::TooManyOctaves);
        }
        let last = i64::from(base_octave) + octave_count as i64;
        if !(MIN_FIRST_OCTAVE..=MAX_FIRST_OCTAVE).contains(&base_octave)
            || last > i64::from(MAX_FIRST_OCTAVE) + MAX_OCTAVES as i64
        {
            return Err(NoiseParamsError::FirstOctaveOutOfRange);
        }
        if !base_amplitude.is_finite()
            || base_amplitude < 0.0
            || amplitude_modifiers.iter().any(|a| !a.is_finite())
        {
            return Err(NoiseParamsError::AmplitudeNotFinite);
        }
        Ok(Self {
            base_amplitude,
            base_octave,
            octave_count,
            normalize,
            amplitude_modifiers,
        })
    }

    pub fn base_amplitude(&self) -> f64 {
        self.base_amplitude
    }

    pub fn base_octave(&self) -> i32 {
        self.base_octave
    }

    pub fn octave_count(&self) -> usize {
        self.octave_count
    }

    pub fn normalize(&self) -> Normalize {
        self.normalize
    }

    pub fn amplitude_modifiers(&self) -> &[f64] {
        &self.amplitude_modifiers
    }

    fn modifier(&self, index: usize) -> f64 {
        self.amplitude_modifiers.get(index).copied().unwrap_or(1.0)
    }

    fn octaves(&self) -> Vec<Octave> {
        let count = i32::try_from(self.octave_count).unwrap_or(i32::MAX);
        let mut frequency = pow2(self.base_octave);
        let mut amplitude = self.base_amplitude;
        if self.normalize != Normalize::Disabled {
            amplitude *= pow2(count - 1) / (pow2(count) - 1.0);
        }
        let mut octaves = Vec::with_capacity(self.octave_count);
        for (i, index) in (0..self.octave_count).zip(self.base_octave..) {
            let modifier = self.modifier(i);
            if modifier != 0.0 {
                octaves.push(Octave {
                    index,
                    frequency,
                    amplitude: amplitude * modifier,
                });
            }
            frequency *= 2.0;
            amplitude *= 0.5;
        }
        octaves
    }

    fn parity_factor(&self) -> f64 {
        let mut nonzero = (0..self.octave_count).filter(|i| self.modifier(*i) != 0.0);
        let span = match (nonzero.next(), nonzero.next_back()) {
            (Some(min), Some(max)) => (max - min + 1) as f64,
            (Some(_), None) => 1.0,
            (None, _) => f64::NEG_INFINITY,
        };
        let deviation = 0.1 * (1.0 + 1.0 / span);
        self.base_amplitude * 0.5 * TARGET_DEVIATION / deviation
    }

    fn normalization(&self, octaves: &[Octave]) -> f64 {
        let target = octaves.iter().fold(0.0, |acc, o| acc + o.amplitude.abs());
        let variance = octaves.iter().fold(0.0, |acc, o| {
            let deviation = PERLIN_DEVIATION * o.amplitude.abs();
            acc + deviation * deviation
        });
        let input_deviation = variance.sqrt();
        let factor = if input_deviation == 0.0 {
            0.0
        } else {
            (target * TARGET_DEVIATION) / (input_deviation * 2.0f64.sqrt())
        };
        if self.normalize == Normalize::Legacy && factor != 0.0 {
            self.parity_factor()
        } else {
            factor
        }
    }

    pub fn max_value(&self) -> f64 {
        let octaves = self.octaves();
        let factor = self.normalization(&octaves);
        octaves
            .iter()
            .fold(0.0, |acc, o| acc + 4.0 * (factor * o.amplitude).abs())
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Layer {
    noise: ImprovedNoise,
    frequency: f64,
    amplitude: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FbmNoise {
    layers: Vec<Layer>,
    max_value: f64,
}

impl FbmNoise {
    pub fn new(random: &mut Xoroshiro, params: &FbmParams) -> Self {
        let first = random.fork_positional();
        let second = random.fork_positional();
        let octaves = params.octaves();
        let factor = params.normalization(&octaves);
        let mut layers = Vec::with_capacity(octaves.len() * 2);
        for octave in &octaves {
            let name = format!("octave_{}", octave.index);
            let amplitude = factor * octave.amplitude;
            layers.push(Layer {
                noise: ImprovedNoise::new(&mut first.from_hash_of(&name)),
                frequency: octave.frequency,
                amplitude,
            });
            layers.push(Layer {
                noise: ImprovedNoise::new(&mut second.from_hash_of(&name)),
                frequency: octave.frequency * INPUT_FACTOR,
                amplitude,
            });
        }
        let max_value = layers
            .iter()
            .fold(0.0, |acc, l| acc + 2.0 * l.amplitude.abs());
        Self { layers, max_value }
    }

    pub fn max_value(&self) -> f64 {
        self.max_value
    }

    pub fn layers(&self) -> usize {
        self.layers.len()
    }

    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let mut value = 0.0;
        for layer in &self.layers {
            let f = layer.frequency;
            value += layer.amplitude * layer.noise.sample(wrap(x * f), wrap(y * f), wrap(z * f));
        }
        value
    }
}
