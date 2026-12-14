use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use lesslands_types::ChunkPos;
use lesslands_world::chunk::{MAX_Y, MIN_Y};
use lesslands_world::{BiomeId, StateId};

use super::{Area, HEIGHTMAPS, Heightmap, MAX_WRITES, Rule, Traits, WINDOW, Write, WriteLog};

const SIDE: i32 = 48;
const COLUMNS: usize = (SIDE * SIDE) as usize;
const UNKNOWN: i32 = i32::MIN;
const SHADE_LEAVES: u32 = 3;

#[derive(Default)]
struct Fast(u64);

impl Hasher for Fast {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(*b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }

    fn write_u32(&mut self, n: u32) {
        self.0 = u64::from(n).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

type Overlay = HashMap<u32, StateId, BuildHasherDefault<Fast>>;

pub struct View<'a> {
    area: &'a Area,
    traits: &'a Traits,
    center: ChunkPos,
    x0: i32,
    z0: i32,
    overlay: Overlay,
    touched: [u32; WINDOW],
    tops: [i32; WINDOW],
    written_top: Vec<i32>,
    heights: Vec<i32>,
    log: WriteLog,
    seq: u32,
    step: u8,
    overflow: bool,
}

fn key(lx: i32, y: i32, lz: i32) -> u32 {
    (((y - MIN_Y) * SIDE + lz) * SIDE + lx) as u32
}

fn snapshot_top(area: &Area, index: usize) -> i32 {
    area.get(index).map_or(MIN_Y - 1, |s| {
        let chunk = s.chunk();
        chunk
            .sections()
            .iter()
            .rposition(|section| !section.blocks.is_uniform(chunk.air()))
            .map_or(MIN_Y - 1, |i| MIN_Y + (i as i32) * 16 + 15)
    })
}

impl<'a> View<'a> {
    pub fn new(area: &'a Area, traits: &'a Traits) -> Self {
        let center = area.get(4).map_or(ChunkPos::new(0, 0), |s| s.pos());
        let mut tops = [MIN_Y - 1; WINDOW];
        for (i, top) in tops.iter_mut().enumerate() {
            *top = snapshot_top(area, i);
        }
        Self {
            area,
            traits,
            center,
            x0: (center.x - 1) * 16,
            z0: (center.z - 1) * 16,
            overlay: Overlay::default(),
            touched: [0; WINDOW],
            tops,
            written_top: vec![UNKNOWN; COLUMNS],
            heights: vec![UNKNOWN; COLUMNS * HEIGHTMAPS.len()],
            log: WriteLog::new(center),
            seq: 0,
            step: 0,
            overflow: false,
        }
    }

    pub fn center(&self) -> ChunkPos {
        self.center
    }

    pub fn traits(&self) -> &Traits {
        self.traits
    }

    pub fn begin_step(&mut self, step: u8) {
        self.step = step;
    }

    pub fn writes(&self) -> usize {
        self.seq as usize
    }

    fn local(&self, x: i32, y: i32, z: i32) -> Option<(i32, i32)> {
        let lx = x.checked_sub(self.x0)?;
        let lz = z.checked_sub(self.z0)?;
        ((0..SIDE).contains(&lx) && (0..SIDE).contains(&lz) && (MIN_Y..=MAX_Y).contains(&y))
            .then_some((lx, lz))
    }

    pub fn inside(&self, x: i32, y: i32, z: i32) -> bool {
        self.local(x, y, z).is_some()
    }

    fn chunk_index(lx: i32, lz: i32) -> usize {
        ((lz / 16) * 3 + lx / 16) as usize
    }

    pub fn get(&self, x: i32, y: i32, z: i32) -> Option<StateId> {
        let (lx, lz) = self.local(x, y, z)?;
        let chunk = Self::chunk_index(lx, lz);
        let section = ((y - MIN_Y) >> 4) as u32;
        if self
            .touched
            .get(chunk)
            .is_some_and(|t| t & (1 << section) != 0)
            && let Some(state) = self.overlay.get(&key(lx, y, lz))
        {
            return Some(*state);
        }
        self.area
            .get(chunk)?
            .chunk()
            .block((lx % 16) as u8, y, (lz % 16) as u8)
    }

    pub fn has(&self, x: i32, y: i32, z: i32, mask: u64) -> bool {
        self.get(x, y, z)
            .is_some_and(|state| self.traits.has(state, mask))
    }

    pub fn biome(&self, x: i32, y: i32, z: i32) -> Option<BiomeId> {
        let (lx, lz) = self.local(x, y, z)?;
        self.area
            .get(Self::chunk_index(lx, lz))?
            .chunk()
            .biome((lx % 16) as u8, y, (lz % 16) as u8)
    }

    pub fn set(&mut self, x: i32, y: i32, z: i32, state: StateId, rule: Rule) -> bool {
        let Some((lx, lz)) = self.local(x, y, z) else {
            return false;
        };
        let Some(current) = self.get(x, y, z) else {
            return false;
        };
        if self.traits.is_protected(current) || !rule.allows(current, self.traits) {
            return false;
        }
        if self.seq as usize >= MAX_WRITES {
            self.overflow = true;
            return false;
        }
        let chunk = Self::chunk_index(lx, lz);
        let write = Write {
            state,
            rule,
            y: y as i16,
            x: (lx % 16) as u8,
            z: (lz % 16) as u8,
            step: self.step,
        };
        if !self.log.push(chunk, write) {
            return false;
        }
        self.seq += 1;
        self.overlay.insert(key(lx, y, lz), state);
        if let Some(t) = self.touched.get_mut(chunk) {
            *t |= 1 << ((y - MIN_Y) >> 4);
        }
        let column = (lz * SIDE + lx) as usize;
        if let Some(top) = self.written_top.get_mut(column) {
            *top = (*top).max(y);
        }
        let start = column * HEIGHTMAPS.len();
        if let Some(cached) = self.heights.get_mut(start..start + HEIGHTMAPS.len()) {
            cached.fill(UNKNOWN);
        }
        true
    }

    pub fn shaded(&self, x: i32, y: i32, z: i32) -> bool {
        let Some((lx, lz)) = self.local(x, MIN_Y, z) else {
            return false;
        };
        let column = (lz * SIDE + lx) as usize;
        let top = self
            .tops
            .get(Self::chunk_index(lx, lz))
            .copied()
            .unwrap_or(MAX_Y)
            .max(self.written_top.get(column).copied().unwrap_or(UNKNOWN))
            .min(MAX_Y);
        let mut leaves = 0;
        for above in y.saturating_add(1)..=top {
            let Some(state) = self.get(x, above, z) else {
                continue;
            };
            if self.traits.counts(state, Heightmap::MotionBlockingNoLeaves) {
                return true;
            }
            if self.traits.has(state, self.traits.leaves) {
                leaves += 1;
                if leaves >= SHADE_LEAVES {
                    return true;
                }
            }
        }
        false
    }

    pub fn height(&mut self, map: Heightmap, x: i32, z: i32) -> Option<i32> {
        let (lx, lz) = self.local(x, MIN_Y, z)?;
        let column = (lz * SIDE + lx) as usize;
        let slot = column * HEIGHTMAPS.len() + map as usize;
        if let Some(&h) = self.heights.get(slot)
            && h != UNKNOWN
        {
            return Some(h);
        }
        let snapshot_top = self
            .tops
            .get(Self::chunk_index(lx, lz))
            .copied()
            .unwrap_or(MAX_Y);
        let written = self.written_top.get(column).copied().unwrap_or(UNKNOWN);
        let mut y = snapshot_top.max(written).min(MAX_Y);
        let mut found = MIN_Y;
        while y >= MIN_Y {
            if let Some(state) = self.get(x, y, z)
                && self.traits.counts(state, map)
            {
                found = y + 1;
                break;
            }
            y -= 1;
        }
        if let Some(h) = self.heights.get_mut(slot) {
            *h = found;
        }
        Some(found)
    }

    pub fn overflowed(&self) -> bool {
        self.overflow
    }

    pub fn into_log(self) -> Option<WriteLog> {
        (!self.overflow).then_some(self.log)
    }
}
