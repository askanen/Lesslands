#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::disallowed_methods
)]

pub mod admission;
pub mod cache;
#[cfg(any(test, feature = "fuzzing"))]
pub mod check;
pub mod climate;
pub mod decorate;
pub mod density;
pub mod generator;
pub mod math;
pub mod noise;
pub mod pipeline;
pub mod rng;
pub mod schedule;
pub mod service;
pub mod settings;
pub mod terrain;
pub mod vanilla;

pub use admission::Admission;
pub use cache::{Cache, chunk_bytes};
pub use generator::{GenerateError, Generator};
pub use schedule::{Action, Scheduler};
pub use service::Service;
pub use settings::Settings;

#[cfg(test)]
mod properties;
#[cfg(test)]
mod testkit;
