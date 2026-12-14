use std::fmt;

use lesslands_types::ChunkPos;

use crate::chunk::Chunk;
use crate::region::RegionId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequesterId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ticket(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkRequest {
    pub pos: ChunkPos,
    pub requester: RequesterId,
    pub region: RegionId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceBusy {
    Rate,
    InFlight,
    Queue,
    Requesters,
    Closed,
}

impl fmt::Display for SourceBusy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Rate => "the requester is over its chunk rate",
            Self::InFlight => "the requester has too many chunks in flight",
            Self::Queue => "the chunk queue is full",
            Self::Requesters => "too many requesters",
            Self::Closed => "the chunk source is stopped",
        })
    }
}

impl std::error::Error for SourceBusy {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefuseReason {
    OutsideLimit,
    Failed,
}

impl fmt::Display for RefuseReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutsideLimit => "outside the world radius limit",
            Self::Failed => "generation failed",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkReady {
    Loaded(Chunk),
    Generated(Chunk),
    Refused(ChunkPos, RefuseReason),
}

impl ChunkReady {
    pub fn pos(&self) -> ChunkPos {
        match self {
            Self::Loaded(c) | Self::Generated(c) => c.pos(),
            Self::Refused(pos, _) => *pos,
        }
    }
}

pub trait ChunkSource: Send + Sync {
    fn request(&self, req: ChunkRequest) -> Result<Ticket, SourceBusy>;
    fn update_interest(
        &self,
        requester: RequesterId,
        center: ChunkPos,
        heading: Option<(f32, f32)>,
    );
    fn cancel(&self, ticket: Ticket);
    fn release(&self, requester: RequesterId);
    fn drain_ready(&self, region: RegionId, max: usize, out: &mut Vec<ChunkReady>);
    fn in_flight(&self) -> usize;
}
