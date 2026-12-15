mod view;

use std::collections::HashMap;
use std::sync::Arc;

use lesslands_types::ChunkPos;
use lesslands_world::chunk::{MAX_Y, MIN_Y};
use lesslands_world::{BlockIdMode, BlockStates, Chunk, StateId};

use crate::cache::chunk_bytes;

pub use view::View;

pub const WINDOW: usize = 9;
pub const MAX_WRITES: usize = 1 << 20;
pub const LOG_OVERHEAD: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    chunk: Chunk,
}

impl Snapshot {
    pub fn new(chunk: Chunk) -> Self {
        Self { chunk }
    }

    pub fn chunk(&self) -> &Chunk {
        &self.chunk
    }

    pub fn pos(&self) -> ChunkPos {
        self.chunk.pos()
    }

    pub fn bytes(&self) -> usize {
        chunk_bytes(&self.chunk)
    }
}

pub fn window(center: ChunkPos) -> [ChunkPos; WINDOW] {
    let mut out = [center; WINDOW];
    for (i, slot) in out.iter_mut().enumerate() {
        let (dx, dz) = offset(i);
        *slot = ChunkPos::new(center.x + dx, center.z + dz);
    }
    out
}

pub fn offset(index: usize) -> (i32, i32) {
    ((index % 3) as i32 - 1, (index / 3) as i32 - 1)
}

pub fn index(dx: i32, dz: i32) -> Option<usize> {
    ((-1..=1).contains(&dx) && (-1..=1).contains(&dz)).then(|| ((dz + 1) * 3 + dx + 1) as usize)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Classes {
    pub air: u64,
    pub motion: u64,
    pub fluid: u64,
    pub leaves: u64,
    pub protected: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Traits {
    bits: Vec<u64>,
    air: u64,
    motion: u64,
    fluid: u64,
    leaves: u64,
    protected: u64,
    rules: Vec<u64>,
}

impl Traits {
    pub fn new(states: &BlockStates, tags: &[(&str, &[&str])]) -> Self {
        let mut by_name: HashMap<&str, u64> = HashMap::new();
        for (bit, (_, members)) in tags.iter().enumerate().take(64) {
            for member in *members {
                *by_name.entry(member).or_default() |= 1 << bit;
            }
        }
        let bits = (0..states.len())
            .map(|raw| {
                u32::try_from(raw)
                    .ok()
                    .and_then(|raw| states.from_network_id(raw, BlockIdMode::Sequential))
                    .and_then(|id| states.state(id))
                    .and_then(|state| by_name.get(&*state.name).copied())
                    .unwrap_or(0)
            })
            .collect();
        Self {
            bits,
            ..Self::default()
        }
    }

    pub fn with_classes(mut self, classes: Classes) -> Self {
        self.air = classes.air;
        self.motion = classes.motion;
        self.fluid = classes.fluid;
        self.leaves = classes.leaves;
        self.protected = classes.protected;
        self
    }

    pub fn with_rules(mut self, rules: Vec<u64>) -> Self {
        self.rules = rules;
        self
    }

    pub fn rule(&self, class: u8) -> u64 {
        self.rules.get(usize::from(class)).copied().unwrap_or(0)
    }

    pub fn is_protected(&self, state: StateId) -> bool {
        self.has(state, self.protected)
    }

    pub fn of(&self, state: StateId) -> u64 {
        self.bits.get(state.get() as usize).copied().unwrap_or(0)
    }

    pub fn has(&self, state: StateId, mask: u64) -> bool {
        self.of(state) & mask != 0
    }

    pub fn is_air(&self, state: StateId) -> bool {
        self.has(state, self.air)
    }

    pub fn counts(&self, state: StateId, map: Heightmap) -> bool {
        let bits = self.of(state);
        match map {
            Heightmap::WorldSurface => bits & self.air == 0,
            Heightmap::OceanFloor => bits & self.motion != 0,
            Heightmap::MotionBlocking => bits & (self.motion | self.fluid) != 0,
            Heightmap::MotionBlockingNoLeaves => {
                bits & self.fluid != 0 || (bits & self.motion != 0 && bits & self.leaves == 0)
            }
        }
    }

    pub fn len(&self) -> usize {
        self.bits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bits.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Heightmap {
    WorldSurface,
    OceanFloor,
    MotionBlocking,
    MotionBlockingNoLeaves,
}

pub const HEIGHTMAPS: [Heightmap; 4] = [
    Heightmap::WorldSurface,
    Heightmap::OceanFloor,
    Heightmap::MotionBlocking,
    Heightmap::MotionBlockingNoLeaves,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rule {
    Always,
    Exact(StateId),
    Class(u8),
}

impl Rule {
    pub fn allows(self, current: StateId, traits: &Traits) -> bool {
        match self {
            Self::Always => true,
            Self::Exact(expected) => current == expected,
            Self::Class(class) => traits.has(current, traits.rule(class)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Write {
    pub state: StateId,
    pub rule: Rule,
    pub y: i16,
    pub x: u8,
    pub z: u8,
    pub step: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WriteLog {
    source: ChunkPos,
    buckets: [Vec<Write>; WINDOW],
}

impl WriteLog {
    pub fn new(source: ChunkPos) -> Self {
        Self {
            source,
            buckets: Default::default(),
        }
    }

    pub fn source(&self) -> ChunkPos {
        self.source
    }

    pub fn for_target(&self, target: ChunkPos) -> &[Write] {
        index(target.x - self.source.x, target.z - self.source.z)
            .and_then(|i| self.buckets.get(i))
            .map_or(&[], Vec::as_slice)
    }

    pub fn bucket(&self, index: usize) -> &[Write] {
        self.buckets.get(index).map_or(&[], Vec::as_slice)
    }

    pub fn len(&self) -> usize {
        self.buckets.iter().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.buckets.iter().all(Vec::is_empty)
    }

    pub fn bytes(&self) -> usize {
        LOG_OVERHEAD + self.len() * size_of::<Write>()
    }

    pub(crate) fn push(&mut self, index: usize, write: Write) -> bool {
        match self.buckets.get_mut(index) {
            Some(bucket) => {
                bucket.push(write);
                true
            }
            None => false,
        }
    }

    pub fn targets(&self) -> impl Iterator<Item = (ChunkPos, &[Write])> + '_ {
        self.buckets.iter().enumerate().map(move |(i, b)| {
            let (dx, dz) = offset(i);
            (
                ChunkPos::new(self.source.x + dx, self.source.z + dz),
                b.as_slice(),
            )
        })
    }
}

pub type Area = [Arc<Snapshot>; WINDOW];
pub type Logs = [Arc<WriteLog>; WINDOW];

pub fn merge(terrain: &Snapshot, logs: &Logs, traits: &Traits) -> Chunk {
    let pos = terrain.pos();
    let mut entries: Vec<(u8, i32, i32, usize, Write)> = Vec::new();
    for log in logs {
        let source = log.source();
        for (seq, write) in log.for_target(pos).iter().enumerate() {
            entries.push((write.step, source.x, source.z, seq, *write));
        }
    }
    entries.sort_unstable_by_key(|&(step, x, z, seq, _)| (step, x, z, seq));
    let mut chunk = terrain.chunk().clone();
    for (_, _, _, _, write) in entries {
        let y = i32::from(write.y);
        if !(MIN_Y..=MAX_Y).contains(&y) {
            continue;
        }
        let Some(current) = chunk.block(write.x, y, write.z) else {
            continue;
        };
        if write.rule.allows(current, traits)
            && !traits.is_protected(current)
            && current != write.state
        {
            let _ = chunk.set_block(write.x, y, write.z, write.state);
        }
    }
    chunk
}

#[cfg(test)]
mod tests;
