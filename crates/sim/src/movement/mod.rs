#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod aabb;
pub mod constants;
pub mod correction;
pub mod fluid;
pub mod history;
pub mod physics;
mod pose;
pub mod world;

#[cfg(test)]
pub(crate) mod testkit;

pub use aabb::Aabb;
pub use correction::{CorrectionConfig, Divergence};
pub use fluid::eye_fluid;
pub use history::{RewindHistory, Snapshot};
pub use physics::{Body, Controls, StepOutcome, step};
pub use world::{BlockQuery, Fluid, FluidKind, Medium, Shape, SolidBlocks, WorldView};
