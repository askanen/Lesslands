#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use lesslands_types::ChunkPos;
use lesslands_world::{ItemTable, Stack};
use proptest::prelude::*;

use crate::arena::{Arena, Handle};
use crate::gate::{Caps, Class, ClassCaps, Source};
use crate::ids::RuntimeIds;
use crate::item::ItemEntity;
use crate::store::{Entities, Kind};

#[derive(Debug, Clone)]
enum Op {
    Spawn { chunk: u8, source: u8 },
    Remove { pick: usize },
    Relocate { pick: usize, chunk: u8 },
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        5 => (any::<u8>(), any::<u8>()).prop_map(|(chunk, source)| Op::Spawn { chunk, source }),
        1 => any::<usize>().prop_map(|pick| Op::Remove { pick }),
        3 => (any::<usize>(), any::<u8>()).prop_map(|(pick, chunk)| Op::Relocate { pick, chunk }),
    ]
}

const CHUNKS: [ChunkPos; 8] = [
    ChunkPos::new(0, 0),
    ChunkPos::new(1, 0),
    ChunkPos::new(0, 1),
    ChunkPos::new(-1, -1),
    ChunkPos::new(2, 2),
    ChunkPos::new(i32::MAX, 0),
    ChunkPos::new(i32::MIN, 0),
    ChunkPos::new(-2, 0),
];

const SOURCES: [Source; 4] = [
    Source::Natural,
    Source::BlockDrop,
    Source::PlayerDrop,
    Source::Moved,
];

static STACK: LazyLock<Stack> = LazyLock::new(|| {
    let table = ItemTable::new(
        &lesslands_world::Vanilla::load().unwrap().items,
        &lesslands_world::BlockStates::vanilla().unwrap(),
    )
    .unwrap();
    Stack::new(table.by_name("minecraft:dirt").unwrap(), 1)
});

fn stack() -> Stack {
    *STACK
}

fn check(store: &Entities, caps: &Caps) -> Result<(), TestCaseError> {
    let mut recount: HashMap<(ChunkPos, Class), u16> = HashMap::new();
    for (h, e) in store.iter() {
        *recount.entry((e.chunk, e.class())).or_default() += 1;
        prop_assert!(store.in_chunk(e.chunk, e.class()).contains(&h));
    }
    for chunk in CHUNKS {
        for class in Class::ALL {
            let n = recount.get(&(chunk, class)).copied().unwrap_or(0);
            prop_assert_eq!(store.count(chunk, class), n);
            prop_assert_eq!(store.in_chunk(chunk, class).len(), usize::from(n));
            prop_assert!(n <= caps.of(class).hard);
        }
    }
    prop_assert!(store.indexed_chunks() <= store.len());
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn no_operation_sequence_exceeds_the_hard_caps(
        soft in 0u16..4,
        extra in 0u16..4,
        factor in 1u16..4,
        ops in prop::collection::vec(op(), 0..300),
    ) {
        let caps = Caps {
            item: ClassCaps { soft, hard: soft + extra.max(1) },
            xp: ClassCaps { soft: 1, hard: 2 },
            neighbourhood_factor: factor,
        };
        prop_assert_eq!(caps.validate(), Ok(()));
        let stack = stack();
        let mut store = Entities::new(caps, 64);
        let mut ids = RuntimeIds::new();
        let mut handles: Vec<Handle> = Vec::new();
        let mut removed: Vec<Handle> = Vec::new();
        let mut seen_ids = HashSet::new();
        for op in ops {
            match op {
                Op::Spawn { chunk, source } => {
                    let chunk = CHUNKS[usize::from(chunk) % CHUNKS.len()];
                    let source = SOURCES[usize::from(source) % SOURCES.len()];
                    let before = store.gate().count(chunk, Class::Item);
                    let admitted = store.admit(chunk, Class::Item, source);
                    let kind = Kind::Item(ItemEntity::new(stack, [0.0; 3], [0.0; 3], 0));
                    let result = store.spawn(&mut ids, chunk, source, kind);
                    prop_assert_eq!(result.is_ok(), admitted.is_ok());
                    if let Ok(h) = result {
                        prop_assert!(before < store.gate().limit(Class::Item, source));
                        let id = store.get(h).unwrap().id;
                        prop_assert!(seen_ids.insert(id));
                        handles.push(h);
                    }
                }
                Op::Remove { pick } => {
                    if !handles.is_empty() {
                        let h = handles.swap_remove(pick % handles.len());
                        prop_assert!(store.remove(h).is_some());
                        removed.push(h);
                    }
                }
                Op::Relocate { pick, chunk } => {
                    if !handles.is_empty() {
                        let h = handles[pick % handles.len()];
                        let to = CHUNKS[usize::from(chunk) % CHUNKS.len()];
                        let from = store.get(h).unwrap().chunk;
                        match store.relocate(h, to) {
                            Ok(()) => prop_assert_eq!(store.get(h).unwrap().chunk, to),
                            Err(_) => prop_assert_eq!(store.get(h).unwrap().chunk, from),
                        }
                    }
                }
            }
            check(&store, &caps)?;
            for &h in &removed {
                prop_assert!(store.get(h).is_none());
            }
            prop_assert_eq!(store.len(), handles.len());
        }
    }

    #[test]
    fn arena_handles_resolve_only_while_alive(
        ops in prop::collection::vec((any::<bool>(), any::<usize>()), 0..400),
    ) {
        let mut arena = Arena::with_max(32);
        let mut live: Vec<(Handle, usize)> = Vec::new();
        let mut dead: Vec<Handle> = Vec::new();
        for (n, (insert, pick)) in ops.into_iter().enumerate() {
            if insert {
                match arena.insert(n) {
                    Ok(h) => live.push((h, n)),
                    Err(v) => {
                        prop_assert_eq!(v, n);
                        prop_assert_eq!(arena.len(), 32);
                    }
                }
            } else if !live.is_empty() {
                let (h, v) = live.swap_remove(pick % live.len());
                prop_assert_eq!(arena.remove(h), Some(v));
                dead.push(h);
            }
            for &(h, v) in &live {
                prop_assert_eq!(arena.get(h), Some(&v));
            }
            for &h in &dead {
                prop_assert_eq!(arena.get(h), None);
            }
            prop_assert_eq!(arena.len(), live.len());
            let order: Vec<u32> = arena.iter().map(|(h, _)| h.slot()).collect();
            prop_assert!(order.windows(2).all(|w| w[0] < w[1]));
        }
    }
}
