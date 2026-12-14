#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod admission;
pub mod cache;
#[cfg(any(test, feature = "fuzzing"))]
pub mod check;
pub mod generator;
pub mod schedule;
pub mod service;
pub mod settings;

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
