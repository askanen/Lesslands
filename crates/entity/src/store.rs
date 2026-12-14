use std::collections::HashMap;

use lesslands_types::ChunkPos;

use crate::arena::{Arena, Handle};
use crate::gate::{Caps, Class, EntityGate, Refused, Source};
use crate::ids::{RuntimeId, RuntimeIds};
use crate::item::ItemEntity;

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Item(ItemEntity),
}

impl Kind {
    pub const fn class(&self) -> Class {
        match self {
            Self::Item(_) => Class::Item,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    pub id: RuntimeId,
    pub chunk: ChunkPos,
    pub born: u64,
    pub kind: Kind,
}

impl Entity {
    pub const fn class(&self) -> Class {
        self.kind.class()
    }

    pub const fn item(&self) -> Option<&ItemEntity> {
        match &self.kind {
            Kind::Item(i) => Some(i),
        }
    }

    pub fn item_mut(&mut self) -> Option<&mut ItemEntity> {
        match &mut self.kind {
            Kind::Item(i) => Some(i),
        }
    }
}

type ChunkLists = [Vec<Handle>; Class::COUNT];

#[derive(Debug)]
pub struct Entities {
    arena: Arena<Entity>,
    index: HashMap<ChunkPos, ChunkLists>,
    gate: EntityGate,
    born: u64,
}

impl Entities {
    pub fn new(caps: Caps, max: usize) -> Self {
        Self {
            arena: Arena::with_max(max),
            index: HashMap::new(),
            gate: EntityGate::new(caps),
            born: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.arena.len()
    }

    pub fn is_empty(&self) -> bool {
        self.arena.is_empty()
    }

    pub const fn gate(&self) -> &EntityGate {
        &self.gate
    }

    pub fn admit(&self, chunk: ChunkPos, class: Class, source: Source) -> Result<(), Refused> {
        if self.arena.len() >= self.arena.max() {
            return Err(Refused::Full);
        }
        self.gate.admit(chunk, class, source)
    }

    pub fn spawn(
        &mut self,
        ids: &mut RuntimeIds,
        chunk: ChunkPos,
        source: Source,
        kind: Kind,
    ) -> Result<Handle, Refused> {
        let class = kind.class();
        self.admit(chunk, class, source)?;
        let id = ids.allocate().ok_or(Refused::NoId)?;
        let entity = Entity {
            id,
            chunk,
            born: self.born,
            kind,
        };
        let handle = self.arena.insert(entity).map_err(|_| Refused::Full)?;
        self.born = self.born.wrapping_add(1);
        self.gate.add(chunk, class);
        self.list_mut(chunk, class).push(handle);
        Ok(handle)
    }

    pub fn remove(&mut self, handle: Handle) -> Option<Entity> {
        let entity = self.arena.remove(handle)?;
        self.unlink(handle, entity.chunk, entity.class());
        Some(entity)
    }

    pub fn relocate(&mut self, handle: Handle, to: ChunkPos) -> Result<(), Refused> {
        let Some(entity) = self.arena.get(handle) else {
            return Ok(());
        };
        let (from, class) = (entity.chunk, entity.class());
        if from == to {
            return Ok(());
        }
        self.gate.admit_move(from, to, class)?;
        self.unlink(handle, from, class);
        self.gate.add(to, class);
        self.list_mut(to, class).push(handle);
        if let Some(e) = self.arena.get_mut(handle) {
            e.chunk = to;
        }
        Ok(())
    }

    fn list_mut(&mut self, chunk: ChunkPos, class: Class) -> &mut Vec<Handle> {
        let lists = self.index.entry(chunk).or_default();
        let [items, xp] = lists;
        match class {
            Class::Item => items,
            Class::Xp => xp,
        }
    }

    fn unlink(&mut self, handle: Handle, chunk: ChunkPos, class: Class) {
        self.gate.sub(chunk, class);
        let mut empty = false;
        if let Some(lists) = self.index.get_mut(&chunk) {
            if let Some(list) = lists.get_mut(class.index())
                && let Some(at) = list.iter().position(|&h| h == handle)
            {
                list.remove(at);
            }
            empty = lists.iter().all(Vec::is_empty);
        }
        if empty {
            self.index.remove(&chunk);
        }
    }

    pub fn get(&self, handle: Handle) -> Option<&Entity> {
        self.arena.get(handle)
    }

    pub fn get_mut(&mut self, handle: Handle) -> Option<&mut Entity> {
        self.arena.get_mut(handle)
    }

    pub fn iter(&self) -> impl Iterator<Item = (Handle, &Entity)> {
        self.arena.iter()
    }

    pub fn handles(&self) -> Vec<Handle> {
        self.arena.handles()
    }

    pub fn in_chunk(&self, chunk: ChunkPos, class: Class) -> &[Handle] {
        self.index
            .get(&chunk)
            .and_then(|lists| lists.get(class.index()))
            .map_or(&[], Vec::as_slice)
    }

    pub fn count(&self, chunk: ChunkPos, class: Class) -> u16 {
        self.gate.count(chunk, class)
    }

    pub fn oldest_in(&self, chunk: ChunkPos, class: Class) -> Option<Handle> {
        self.in_chunk(chunk, class)
            .iter()
            .copied()
            .min_by_key(|&h| self.arena.get(h).map_or(u64::MAX, |e| e.born))
    }

    pub fn fullest_around(&self, chunk: ChunkPos, class: Class) -> ChunkPos {
        let mut best = chunk;
        let mut most = self.count(chunk, class);
        for dx in -1..=1i32 {
            for dz in -1..=1i32 {
                let c = ChunkPos::new(chunk.x.wrapping_add(dx), chunk.z.wrapping_add(dz));
                let n = self.count(c, class);
                if n > most {
                    best = c;
                    most = n;
                }
            }
        }
        best
    }

    pub fn max(&self) -> usize {
        self.arena.max()
    }

    pub fn chunks(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.index.keys().copied()
    }

    pub fn indexed_chunks(&self) -> usize {
        self.index.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::ClassCaps;
    use lesslands_world::{ItemId, Stack};

    fn item() -> Kind {
        let stack = Stack {
            item: any_item_id(),
            count: 1,
            damage: 0,
        };
        Kind::Item(ItemEntity::new(stack, [0.0; 3], [0.0; 3], 0))
    }

    fn any_item_id() -> ItemId {
        let table = lesslands_world::ItemTable::new(
            &lesslands_world::Vanilla::load()
                .map(|v| v.items)
                .unwrap_or_default(),
            &lesslands_world::BlockStates::vanilla().unwrap_or_else(|_| unreachable!()),
        )
        .unwrap_or_else(|_| unreachable!());
        table.ids().next().unwrap_or_else(|| unreachable!())
    }

    fn caps() -> Caps {
        Caps {
            item: ClassCaps { soft: 1, hard: 2 },
            xp: ClassCaps { soft: 1, hard: 1 },
            neighbourhood_factor: 3,
        }
    }

    #[test]
    fn spawn_remove_and_relocate_keep_the_index_in_step() {
        let mut store = Entities::new(caps(), 16);
        let mut ids = RuntimeIds::new();
        let a = ChunkPos::new(0, 0);
        let b = ChunkPos::new(5, 5);
        let h1 = store.spawn(&mut ids, a, Source::BlockDrop, item());
        let h2 = store.spawn(&mut ids, a, Source::BlockDrop, item());
        assert!(h1.is_ok() && h2.is_ok());
        assert_eq!(
            store.spawn(&mut ids, a, Source::BlockDrop, item()),
            Err(Refused::ChunkFull)
        );
        assert_eq!(ids.allocated(), 2);
        let (Ok(h1), Ok(h2)) = (h1, h2) else {
            return;
        };
        assert_eq!(store.oldest_in(a, Class::Item), Some(h1));
        assert_eq!(store.relocate(h1, b), Ok(()));
        assert_eq!(store.in_chunk(a, Class::Item), &[h2]);
        assert_eq!(store.in_chunk(b, Class::Item), &[h1]);
        assert_eq!(store.get(h1).map(|e| e.chunk), Some(b));
        assert!(store.remove(h2).is_some());
        assert!(store.remove(h2).is_none());
        assert_eq!(store.count(a, Class::Item), 0);
        assert_eq!(store.indexed_chunks(), 1);
        assert_eq!(store.fullest_around(ChunkPos::new(4, 4), Class::Item), b);
    }

    #[test]
    fn the_store_bound_refuses_before_allocating_an_id() {
        let mut store = Entities::new(Caps::default(), 1);
        let mut ids = RuntimeIds::new();
        assert!(
            store
                .spawn(&mut ids, ChunkPos::new(0, 0), Source::BlockDrop, item())
                .is_ok()
        );
        assert_eq!(
            store.spawn(&mut ids, ChunkPos::new(9, 0), Source::BlockDrop, item()),
            Err(Refused::Full)
        );
        assert_eq!(ids.allocated(), 1);
    }
}
