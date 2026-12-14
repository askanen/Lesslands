#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod arena;
pub mod gate;
pub mod ids;
pub mod item;
pub mod rng;
pub mod store;

pub use arena::{Arena, Handle};
pub use gate::{Caps, Class, ClassCaps, EntityGate, Refused, Source};
pub use ids::{RuntimeId, RuntimeIds};
pub use item::{ItemEntity, Vec3f};
pub use rng::Rng;
pub use store::{Entities, Entity, Kind};

#[cfg(test)]
mod properties;
