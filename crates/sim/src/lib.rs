#![forbid(unsafe_code)]

pub mod chunk_encode;
pub mod creative;
pub mod inventory;
pub mod items;
pub mod movement;
pub mod placement;
pub mod player;
pub mod survival;

#[cfg(test)]
mod properties;
#[cfg(test)]
mod regressions;
