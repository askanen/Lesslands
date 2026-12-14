#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod budget;
pub mod config;
pub mod latency;
pub mod movement;
pub mod player;
pub mod verdict;
pub mod window;

pub use budget::Budgets;
pub use config::GuardConfig;
pub use latency::{LatencyTracker, Recidivism};
pub use movement::{MoveContext, MovementGuard};
pub use player::PlayerGuard;
pub use verdict::{Reason, Verdict};

#[cfg(test)]
mod properties;
