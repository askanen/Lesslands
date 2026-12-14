use super::NoiseParams;
use super::improved::ImprovedNoise;
use crate::math::{pow2, wrap};
use crate::rng::{RandomSource, Xoroshiro};

const LEGACY_SKIP: u32 = 262;

#[derive(Debug, Clone, PartialEq)]
pub struct PerlinNoise {
    levels: Vec<Option<ImprovedNoise>>,
    amplitudes: Vec<f64>,
    lowest_input_factor: f64,
    lowest_value_factor: f64,
    max_value: f64,
}

pub(crate) fn lowest_value_factor(levels: usize) -> f64 {
    let n = i32::try_from(levels).unwrap_or(i32::MAX);
    pow2(n.saturating_sub(1)) / (pow2(n) - 1.0)
}

pub(crate) fn edge_value(amplitudes: &[f64], lowest_value_factor: f64, x: f64) -> f64 {
    let mut value = 0.0;
    let mut factor = lowest_value_factor;
    for amplitude in amplitudes {
        if *amplitude != 0.0 {
            value += amplitude * x * factor;
        }
        factor /= 2.0;
    }
    value
}

impl PerlinNoise {
    pub fn new(random: &mut Xoroshiro, params: &NoiseParams) -> Self {
        let positional = random.fork_positional();
        let levels = params
            .amplitudes()
            .iter()
            .zip(params.first_octave()..)
            .map(|(amplitude, octave)| {
                (*amplitude != 0.0).then(|| {
                    ImprovedNoise::new(&mut positional.from_hash_of(&format!("octave_{octave}")))
                })
            })
            .collect();
        Self::assemble(levels, params.amplitudes(), params.first_octave())
    }

    pub(crate) fn new_legacy(
        random: &mut impl RandomSource,
        first_octave: i32,
        amplitudes: &[f64],
    ) -> Self {
        let mut levels: Vec<Option<ImprovedNoise>> = vec![None; amplitudes.len()];
        if let Ok(highest) = usize::try_from(first_octave.saturating_neg()) {
            for i in (0..=highest).rev() {
                match (levels.get_mut(i), amplitudes.get(i)) {
                    (Some(slot), Some(amplitude)) if *amplitude != 0.0 => {
                        *slot = Some(ImprovedNoise::new(random));
                    }
                    _ => random.consume(LEGACY_SKIP),
                }
            }
        }
        Self::assemble(levels, amplitudes, first_octave)
    }

    fn assemble(levels: Vec<Option<ImprovedNoise>>, amplitudes: &[f64], first_octave: i32) -> Self {
        let lowest_value_factor = lowest_value_factor(amplitudes.len());
        Self {
            levels,
            amplitudes: amplitudes.to_vec(),
            lowest_input_factor: pow2(first_octave),
            lowest_value_factor,
            max_value: edge_value(amplitudes, lowest_value_factor, 2.0),
        }
    }

    pub fn max_value(&self) -> f64 {
        self.max_value
    }

    pub fn edge_value(&self, x: f64) -> f64 {
        edge_value(&self.amplitudes, self.lowest_value_factor, x)
    }

    pub fn octave(&self, index: usize) -> Option<&ImprovedNoise> {
        let last = self.levels.len().checked_sub(1)?;
        self.levels.get(last.checked_sub(index)?)?.as_ref()
    }

    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let mut value = 0.0;
        let mut input = self.lowest_input_factor;
        let mut factor = self.lowest_value_factor;
        for (level, amplitude) in self.levels.iter().zip(&self.amplitudes) {
            if let Some(noise) = level {
                value += amplitude
                    * factor
                    * noise.sample(wrap(x * input), wrap(y * input), wrap(z * input));
            }
            input *= 2.0;
            factor /= 2.0;
        }
        value
    }
}
