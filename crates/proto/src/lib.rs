#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod batch;
pub mod compression;
pub mod io;
pub mod packet;
pub mod packets;

pub use io::{DecodeError, EncodeError, Reader, Writer};
pub use packet::{Header, Packet};

#[cfg(test)]
mod properties;
