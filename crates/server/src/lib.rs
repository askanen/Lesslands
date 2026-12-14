#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod log;

pub mod app;
pub mod config;
pub mod console;
pub mod game;
pub mod jwks;
pub mod key_file;
pub mod metrics;
pub mod outbox;
pub mod persist;
pub mod pump;
pub mod toml;

#[cfg(test)]
mod test_keys;
