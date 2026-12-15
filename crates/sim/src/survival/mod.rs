#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod breath;
pub mod fall;
pub mod hunger;
pub mod motion;
pub mod vitals;

#[cfg(test)]
mod properties;

pub use breath::Breath;
pub use fall::{FallTracker, fall_damage};
pub use hunger::Hunger;
pub use motion::{Motion, MotionTracker};
pub use vitals::{Damage, DamageSource, Life, LifeError, Stats, Vitals};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Difficulty {
    Peaceful,
    Easy,
    #[default]
    Normal,
    Hard,
}

impl Difficulty {
    pub const fn starvation_floor(self) -> f32 {
        match self {
            Self::Peaceful => vitals::MAX_HEALTH,
            Self::Easy => 10.0,
            Self::Normal => 1.0,
            Self::Hard => 0.0,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Peaceful => "peaceful",
            Self::Easy => "easy",
            Self::Normal => "normal",
            Self::Hard => "hard",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Peaceful, Self::Easy, Self::Normal, Self::Hard]
            .into_iter()
            .find(|d| d.name() == name)
    }
}
