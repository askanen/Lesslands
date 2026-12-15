#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod block_entities;
pub mod blocks;
pub mod bytes;
pub mod chunk;
pub mod crc;
pub mod meta;
pub mod player;
pub mod region;
pub mod service;
pub mod store;

pub use blocks::Blocks;
pub use chunk::{ChunkError, Decoded, decode_record, encode_record};
pub use meta::{MetaError, WorldMeta};
pub use player::{PlayerData, PlayerError, SavedBody, SavedItem, SavedVitals};
pub use region::{RegionError, RegionFile, RegionPos};
pub use service::{DiskSource, PlayerLoad, PlayerOutcome, Report, Saver, Settings, Stats, Storage};
pub use store::{DiskError, Identity, Log, Opened, Options, Severity, StoreError, WorldStore};

#[cfg(test)]
mod properties;
