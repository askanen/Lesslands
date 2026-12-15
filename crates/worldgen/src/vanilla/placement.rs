use lesslands_world::chunk::{MAX_Y, MIN_Y};

use crate::rng::Xoroshiro;

pub use crate::decorate::Heightmap;

pub const MAX_COUNT: i32 = 256;
const PI: f64 = std::f64::consts::PI;
const TAU: f64 = std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Block(pub u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tag(pub u8);

impl Tag {
    pub fn mask(self) -> u64 {
        1u64.checked_shl(u32::from(self.0)).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prop {
    Byte(u8),
    Int(i32),
    Str(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Absolute(i32),
    AboveBottom(i32),
    BelowTop(i32),
}

impl Anchor {
    pub fn resolve(self) -> i32 {
        match self {
            Self::Absolute(y) => y,
            Self::AboveBottom(d) => MIN_Y.saturating_add(d),
            Self::BelowTop(d) => MAX_Y.saturating_sub(d),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IntProvider {
    Constant(i32),
    Uniform(i32, i32),
    BiasedToBottom(i32, i32),
    Trapezoid {
        min: i32,
        max: i32,
        plateau: i32,
    },
    Weighted(&'static [(i32, u32)]),
    Clamped(&'static IntProvider, i32, i32),
    ClampedNormal {
        mean: f32,
        deviation: f32,
        min: i32,
        max: i32,
    },
}

pub fn between(rng: &mut Xoroshiro, min: i32, max: i32) -> i32 {
    if max <= min {
        return min;
    }
    let span = i64::from(max) - i64::from(min) + 1;
    match i32::try_from(span) {
        Ok(span) => min.saturating_add(rng.next_int_bounded(span)),
        Err(_) => min,
    }
}

pub fn below(rng: &mut Xoroshiro, bound: i32) -> i32 {
    if bound <= 1 {
        return 0;
    }
    rng.next_int_bounded(bound)
}

fn trapezoid(rng: &mut Xoroshiro, min: i32, max: i32, plateau: i32) -> i32 {
    let range = max.saturating_sub(min);
    if plateau >= range {
        return between(rng, min, max);
    }
    let side = (range - plateau.max(0)) / 2;
    let top = range - side;
    min.saturating_add(between(rng, 0, top))
        .saturating_add(between(rng, 0, side))
}

fn weighted<T: Copy>(rng: &mut Xoroshiro, entries: &[(T, u32)]) -> Option<T> {
    let total: u64 = entries.iter().map(|(_, w)| u64::from(*w)).sum();
    let total = i32::try_from(total).ok().filter(|t| *t > 0)?;
    let mut pick = i64::from(rng.next_int_bounded(total));
    for (value, weight) in entries {
        pick -= i64::from(*weight);
        if pick < 0 {
            return Some(*value);
        }
    }
    entries.last().map(|(v, _)| *v)
}

pub fn pick<T: Copy>(rng: &mut Xoroshiro, entries: &[(T, u32)]) -> Option<T> {
    weighted(rng, entries)
}

pub fn gaussian(rng: &mut Xoroshiro) -> f64 {
    let sum: f64 = (0..4).map(|_| rng.next_double()).sum();
    (sum - 2.0) * 3.0f64.sqrt()
}

impl IntProvider {
    pub fn sample(&self, rng: &mut Xoroshiro) -> i32 {
        self.sample_depth(rng, 0)
    }

    fn sample_depth(&self, rng: &mut Xoroshiro, depth: u8) -> i32 {
        match *self {
            Self::Constant(v) => v,
            Self::Uniform(min, max) => between(rng, min, max),
            Self::BiasedToBottom(min, max) => {
                let inner = below(rng, max.saturating_sub(min).saturating_add(1));
                min.saturating_add(below(rng, inner.saturating_add(1)))
            }
            Self::Trapezoid { min, max, plateau } => trapezoid(rng, min, max, plateau),
            Self::Weighted(entries) => weighted(rng, entries).unwrap_or(0),
            Self::Clamped(inner, min, max) => {
                let v = if depth < 4 {
                    inner.sample_depth(rng, depth + 1)
                } else {
                    min
                };
                v.clamp(min, max.max(min))
            }
            Self::ClampedNormal {
                mean,
                deviation,
                min,
                max,
            } => {
                let v = f64::from(mean) + gaussian(rng) * f64::from(deviation);
                let v = v.clamp(f64::from(min), f64::from(max.max(min)));
                v.floor() as i32
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeightProvider {
    Constant(Anchor),
    Uniform(Anchor, Anchor),
    Trapezoid(Anchor, Anchor, i32),
    VeryBiasedToBottom(Anchor, Anchor, i32),
}

impl HeightProvider {
    pub fn sample(&self, rng: &mut Xoroshiro) -> i32 {
        match *self {
            Self::Constant(a) => a.resolve(),
            Self::Uniform(a, b) => between(rng, a.resolve(), b.resolve()),
            Self::Trapezoid(a, b, plateau) => {
                let (min, max) = (a.resolve(), b.resolve());
                if min > max {
                    return min;
                }
                trapezoid(rng, min, max, plateau)
            }
            Self::VeryBiasedToBottom(a, b, inner) => {
                let (min, max) = (a.resolve(), b.resolve());
                let inner = inner.max(1);
                if max - min - inner < 0 {
                    return min;
                }
                let k = between(rng, min + inner, max);
                let l = between(rng, min, k - 1);
                between(rng, min, l - 1 + inner)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Survive {
    Vegetation,
    TallVegetation,
    SugarCane,
    Always,
    DryVegetation,
    Cactus,
    LilyPad,
    Mushroom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Predicate {
    True,
    Tag(Tag, [i8; 3]),
    Survive(Survive, [i8; 3]),
    Solid([i8; 3]),
    Replaceable([i8; 3]),
    InsideWorld([i8; 3]),
    All(&'static [Predicate]),
    Any(&'static [Predicate]),
    Not(&'static Predicate),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Modifier {
    Count(IntProvider),
    InSquare,
    Biome,
    Heightmap(Heightmap),
    HeightRange(HeightProvider),
    Rarity(u32),
    WaterDepth(i32),
    Filter(Predicate),
    Offset(IntProvider, IntProvider, IntProvider),
    NoiseThresholdCount {
        level: f64,
        below: i32,
        above: i32,
    },
    NoiseBasedCount {
        ratio: i32,
        factor: f64,
        offset: f64,
    },
}

pub fn sin(x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    let mut r = x - TAU * (x / TAU).round();
    if r > PI / 2.0 {
        r = PI - r;
    } else if r < -PI / 2.0 {
        r = -PI - r;
    }
    let r2 = r * r;
    let mut term = r;
    let mut sum = r;
    for n in 1..10u32 {
        let k = f64::from(2 * n);
        term *= -r2 / (k * (k + 1.0));
        sum += term;
    }
    sum
}

pub fn cos(x: f64) -> f64 {
    sin(x + PI / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_is_close_to_the_reference() {
        let mut worst = 0.0f64;
        for i in -2000..2000 {
            let x = f64::from(i) * 0.01;
            #[allow(clippy::disallowed_methods)]
            let reference = x.sin();
            worst = worst.max((sin(x) - reference).abs());
        }
        assert!(worst < 1e-12, "{worst}");
        assert!((cos(0.0) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn providers_stay_in_range() {
        let mut rng = Xoroshiro::from_seed(5);
        for _ in 0..2000 {
            assert!((2..=6).contains(&IntProvider::Uniform(2, 6).sample(&mut rng)));
            assert!((2..=4).contains(&IntProvider::BiasedToBottom(2, 4).sample(&mut rng)));
            let t = IntProvider::Trapezoid {
                min: -7,
                max: 7,
                plateau: 0,
            }
            .sample(&mut rng);
            assert!((-7..=7).contains(&t));
            let n = IntProvider::ClampedNormal {
                mean: 0.0,
                deviation: 3.0,
                min: -10,
                max: 10,
            }
            .sample(&mut rng);
            assert!((-10..=10).contains(&n));
            let y = HeightProvider::Trapezoid(Anchor::Absolute(-16), Anchor::Absolute(112), 0)
                .sample(&mut rng);
            assert!((-16..=112).contains(&y));
            let v =
                HeightProvider::VeryBiasedToBottom(Anchor::AboveBottom(0), Anchor::BelowTop(8), 8)
                    .sample(&mut rng);
            assert!((MIN_Y..=MAX_Y).contains(&v));
            assert!(IntProvider::Weighted(&[(0, 9), (1, 1)]).sample(&mut rng) <= 1);
        }
        assert_eq!(IntProvider::Weighted(&[]).sample(&mut rng), 0);
        assert_eq!(between(&mut rng, 3, 1), 3);
    }
}
