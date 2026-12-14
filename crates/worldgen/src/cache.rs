use std::collections::{BTreeMap, HashMap};

use lesslands_types::ChunkPos;
use lesslands_world::{Chunk, PalettedStorage};

const STORAGE_OVERHEAD: usize = 64;
const CHUNK_OVERHEAD: usize = 256;

fn storage_bytes<T>(storage: &PalettedStorage<T>) -> usize
where
    T: Copy + Eq,
{
    STORAGE_OVERHEAD + size_of_val(storage.words()) + size_of_val(storage.palette())
}

pub fn chunk_bytes(chunk: &Chunk) -> usize {
    let sections: usize = chunk
        .sections()
        .iter()
        .map(|s| storage_bytes(&s.blocks) + s.liquid.as_ref().map_or(0, storage_bytes))
        .sum();
    let biomes: usize = chunk.biomes().iter().map(storage_bytes).sum();
    CHUNK_OVERHEAD + sections + biomes
}

#[derive(Debug)]
struct Entry {
    stamp: u64,
    bytes: usize,
    chunk: Chunk,
}

#[derive(Debug, Default)]
pub struct Cache {
    budget: usize,
    used: usize,
    clock: u64,
    entries: HashMap<ChunkPos, Entry>,
    order: BTreeMap<u64, ChunkPos>,
}

impl Cache {
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            ..Self::default()
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn used(&self) -> usize {
        self.used
    }

    fn tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    pub fn contains(&self, pos: ChunkPos) -> bool {
        self.entries.contains_key(&pos)
    }

    pub fn get(&mut self, pos: ChunkPos) -> Option<Chunk> {
        let stamp = self.tick();
        let entry = self.entries.get_mut(&pos)?;
        self.order.remove(&entry.stamp);
        entry.stamp = stamp;
        self.order.insert(stamp, pos);
        Some(entry.chunk.clone())
    }

    pub fn put(&mut self, chunk: Chunk) {
        let pos = chunk.pos();
        self.remove(pos);
        let bytes = chunk_bytes(&chunk);
        if bytes > self.budget {
            return;
        }
        while self.used.saturating_add(bytes) > self.budget {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&oldest) {
                self.used = self.used.saturating_sub(evicted.bytes);
            }
        }
        let stamp = self.tick();
        self.order.insert(stamp, pos);
        self.entries.insert(
            pos,
            Entry {
                stamp,
                bytes,
                chunk,
            },
        );
        self.used = self.used.saturating_add(bytes);
    }

    pub fn remove(&mut self, pos: ChunkPos) {
        if let Some(old) = self.entries.remove(&pos) {
            self.order.remove(&old.stamp);
            self.used = self.used.saturating_sub(old.bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_world::{BlockStates, FlatGenerator};

    #[test]
    fn evicts_the_least_recently_used_within_the_byte_budget()
    -> Result<(), Box<dyn std::error::Error>> {
        let states = BlockStates::vanilla()?;
        let flat = FlatGenerator::vanilla(&states)?;
        let one = chunk_bytes(&flat.generate(ChunkPos::new(0, 0)));
        assert!(one > CHUNK_OVERHEAD);
        let mut cache = Cache::new(one * 3);
        for x in 0..3 {
            cache.put(flat.generate(ChunkPos::new(x, 0)));
        }
        assert_eq!(cache.len(), 3);
        assert!(cache.get(ChunkPos::new(0, 0)).is_some());
        cache.put(flat.generate(ChunkPos::new(9, 9)));
        assert_eq!(cache.len(), 3);
        assert!(cache.contains(ChunkPos::new(0, 0)));
        assert!(!cache.contains(ChunkPos::new(1, 0)));
        assert!(cache.used() <= one * 3);
        cache.put(flat.generate(ChunkPos::new(9, 9)));
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.used(), one * 3);

        let mut off = Cache::new(0);
        off.put(flat.generate(ChunkPos::new(0, 0)));
        assert!(off.is_empty());
        assert_eq!(off.get(ChunkPos::new(0, 0)), None);
        Ok(())
    }
}
