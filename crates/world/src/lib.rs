#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod block_entity;
pub mod block_states;
pub mod breaking;
pub mod chunk;
pub mod creative;
pub mod flat;
pub mod items;
pub mod nbt;
pub mod region;
pub mod source;
pub mod storage;
pub mod vanilla;

pub use block_entity::{BlockEntity, BlockEntityError, NamedStack};
pub use block_states::{BlockIdMode, BlockState, BlockStates, PropertyValue, StateId};
pub use breaking::{
    BreakConditions, BreakInfo, Drop, DropSpec, break_info, break_ticks, break_ticks_with,
    damage_per_tick, damage_per_tick_with, drop_rule, drops,
};
pub use chunk::{BiomeId, Chunk, SubChunk};
pub use flat::{FlatGenerator, Layer};
pub use items::{ArmorSlot, ItemDef, ItemId, ItemTable, Stack, Tool, ToolKind, ToolTier};
pub use region::{Region, RegionBounds, RegionError, RegionId};
pub use source::{
    ChunkReady, ChunkRequest, ChunkSource, RefuseReason, RequesterId, SourceBusy, Ticket,
};
pub use storage::{Bits, LocalPos, PalettedStorage};
pub use vanilla::{Vanilla, VanillaError};

#[cfg(test)]
mod properties;
