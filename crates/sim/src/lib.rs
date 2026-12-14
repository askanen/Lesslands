#![forbid(unsafe_code)]

pub mod chunk_encode;
pub mod inventory;
pub mod items;
pub mod movement;
pub mod player;

#[cfg(test)]
mod properties;
#[cfg(test)]
mod regressions;
