use std::collections::BTreeMap;

use lesslands_proto::packets::crafting::furnace_container;
use lesslands_proto::packets::inventory::FullContainerName;
use lesslands_proto::packets::stack_request::{SlotRef, StackAction, StackRequest};
use lesslands_world::ItemId;
use proptest::prelude::*;

use super::*;
use crate::inventory::{Context, Inventory, Place, Problem, Window};
use crate::recipes::testkit::{id, table};

const CTX: Context = Context {
    creative: false,
    tick: 1,
    drop_room: 64,
};

const NAMES: [&str; 6] = [
    "dirt",
    "cobblestone",
    "oak_log",
    "iron_pickaxe",
    "ender_pearl",
    "chest",
];

fn at(container: u8, slot: u8, stack_network_id: i32) -> SlotRef {
    SlotRef {
        container: FullContainerName::of(container),
        slot,
        stack_network_id,
    }
}

fn run(inv: &mut Inventory, request: i32, actions: Vec<StackAction>) -> crate::inventory::Outcome {
    inv.handle(
        table(),
        &StackRequest {
            request_id: request,
            actions,
            filter_strings: Vec::new(),
            filter_cause: 0,
        },
        CTX,
    )
}

fn net(inv: &Inventory, place: Place) -> i32 {
    inv.get(place).map_or(0, |s| s.net_id)
}

fn block(inv: &Inventory, container: u8, i: u8) -> SlotRef {
    at(container, i, net(inv, Place::Block(i)))
}

fn main_slot(inv: &Inventory, i: u8) -> SlotRef {
    at(container::INVENTORY, i, net(inv, Place::Main(i)))
}

fn single(kind: Kind) -> Window {
    Window::Chest {
        kind,
        double: false,
    }
}

#[test]
fn kinds_follow_their_blocks() {
    for kind in Kind::ALL {
        assert_eq!(Kind::of_block(kind.block()), Some(kind));
    }
    assert_eq!(Kind::of_block("minecraft:ender_chest"), None);
    assert!(Kind::Chest.pairs() && Kind::TrappedChest.pairs() && !Kind::Barrel.pairs());
    assert_eq!(Kind::Barrel.container(), container::BARREL);
    assert!(Kind::Barrel.accepts_container(container::LEVEL_ENTITY));
    assert!(!Kind::Chest.accepts_container(container::BARREL));
    assert_eq!(Kind::TrappedChest.entity_id(), "Chest");
}

#[test]
fn pairing_sides_match_the_facing() {
    let pos = BlockPos::new(0, 5, 0);
    let west = BlockPos::new(-1, 5, 0);
    let east = BlockPos::new(1, 5, 0);
    assert_eq!(neighbours(pos, Direction::North), [Some(west), Some(east)]);
    assert!(leads(pos, Direction::North, west));
    assert!(!leads(pos, Direction::North, east));
    assert!(leads(east, Direction::North, pos));
    assert!(!leads(west, Direction::North, pos));
    assert_eq!(facing("east"), Some(Direction::East));
    assert_eq!(facing("up"), None);
    assert!(adjacent(pos, west));
    assert!(!adjacent(pos, BlockPos::new(1, 5, 1)));
    assert!(!adjacent(pos, BlockPos::new(0, 6, 0)));
    assert!(!adjacent(
        BlockPos::new(i32::MAX, 0, 0),
        BlockPos::new(i32::MIN, 0, 0)
    ));
}

#[test]
fn records_round_trip_and_hostile_ones_are_clamped() {
    let pos = BlockPos::new(3, -60, 7);
    let mut chest = Chest::new(Kind::TrappedChest);
    chest.slots[0] = Some(Stack::new(id("dirt"), 64));
    chest.slots[26] = Some(Stack {
        item: id("iron_pickaxe"),
        count: 1,
        damage: 12,
    });
    chest.pair = Some(BlockPos::new(3, -60, 8));
    let record = chest.to_record(pos, table());
    assert_eq!(record.validate(), Ok(()));
    assert_eq!(Chest::from_record(&record, table()), Some(chest.clone()));

    let mut hostile = record.clone();
    hostile.items = vec![
        (
            0,
            NamedStack {
                name: "minecraft:ender_pearl".into(),
                count: 200,
                damage: 0,
            },
        ),
        (
            1,
            NamedStack {
                name: "minecraft:not_an_item".into(),
                count: 1,
                damage: 0,
            },
        ),
        (
            2,
            NamedStack {
                name: "minecraft:iron_pickaxe".into(),
                count: 9,
                damage: u16::MAX,
            },
        ),
        (
            3,
            NamedStack {
                name: "minecraft:dirt".into(),
                count: 0,
                damage: 7,
            },
        ),
        (
            200,
            NamedStack {
                name: "minecraft:dirt".into(),
                count: 1,
                damage: 0,
            },
        ),
    ];
    hostile.values = vec![(KEY_PAIR_X.into(), i64::MAX), (KEY_PAIR_Z.into(), 8)];
    let loaded = Chest::from_record(&hostile, table()).unwrap_or_else(|| unreachable!());
    assert_eq!(loaded.slots[0], Some(Stack::new(id("ender_pearl"), 16)));
    assert_eq!(loaded.slots[1], None);
    let pick = loaded.slots[2].unwrap_or_else(|| unreachable!());
    assert_eq!(pick.count, 1);
    assert!(pick.damage < table().tool(id("iron_pickaxe")).map_or(0, |t| t.durability));
    assert_eq!(loaded.slots[3], None);
    assert_eq!(loaded.pair, None);
    assert_eq!(loaded.contents().count(), 2);

    hostile.values = vec![(KEY_PAIR_X.into(), 5), (KEY_PAIR_Z.into(), 7)];
    assert_eq!(
        Chest::from_record(&hostile, table()).and_then(|c| c.pair),
        None
    );
    hostile.kind = "minecraft:barrel".into();
    hostile.values = vec![(KEY_PAIR_X.into(), 4), (KEY_PAIR_Z.into(), 7)];
    assert_eq!(
        Chest::from_record(&hostile, table()).and_then(|c| c.pair),
        None
    );
    hostile.kind = "minecraft:furnace".into();
    assert_eq!(Chest::from_record(&hostile, table()), None);
}

#[test]
fn client_data_names_the_pair() {
    let pos = BlockPos::new(-2, 70, 9);
    let pair = BlockPos::new(-1, 70, 9);
    let bytes = network_nbt(Kind::Chest, pos, Some(pair)).unwrap_or_default();
    let (name, root) =
        nbt::read(&bytes, Encoding::NetworkLittleEndian).unwrap_or_else(|e| unreachable!("{e:?}"));
    assert_eq!(&*name, "");
    assert_eq!(
        root,
        Tag::Compound(vec![
            ("id".into(), Tag::String("Chest".into())),
            ("x".into(), Tag::Int(-2)),
            ("y".into(), Tag::Int(70)),
            ("z".into(), Tag::Int(9)),
            ("pairx".into(), Tag::Int(-1)),
            ("pairz".into(), Tag::Int(9)),
        ])
    );
    let barrel = tag(Kind::Barrel, pos, Some(pair));
    assert_eq!(
        barrel,
        Tag::Compound(vec![
            ("id".into(), Tag::String("Barrel".into())),
            ("x".into(), Tag::Int(-2)),
            ("y".into(), Tag::Int(70)),
            ("z".into(), Tag::Int(9)),
        ])
    );
}

#[test]
fn chest_windows_bound_their_slots() {
    let mut inv = Inventory::new();
    inv.set(Place::Main(0), Some(Stack::new(id("dirt"), 10)));
    let level = container::LEVEL_ENTITY;
    let put = |inv: &mut Inventory, container: u8, slot: u8| {
        let source = main_slot(inv, 0);
        let destination = at(container, slot, 0);
        run(
            inv,
            -1,
            vec![StackAction::Place {
                count: 1,
                source,
                destination,
            }],
        )
        .problem
    };
    assert_eq!(
        put(&mut inv, level, 0),
        Some(Problem::Refused("container not open"))
    );
    inv.open_window(single(Kind::Chest));
    assert_eq!(put(&mut inv, level, 26), None);
    assert_eq!(
        put(&mut inv, level, 27),
        Some(Problem::Invalid("container slot out of range"))
    );
    assert_eq!(
        put(&mut inv, container::BARREL, 0),
        Some(Problem::Invalid("wrong container for the open window"))
    );
    assert_eq!(
        put(&mut inv, furnace_container::FUEL, 1),
        Some(Problem::Invalid("wrong container for the open window"))
    );
    assert_eq!(
        put(&mut inv, 200, 0),
        Some(Problem::Refused("container not open"))
    );
    inv.open_window(Window::Chest {
        kind: Kind::Chest,
        double: true,
    });
    assert_eq!(put(&mut inv, level, 53), None);
    assert_eq!(
        put(&mut inv, level, 54),
        Some(Problem::Invalid("container slot out of range"))
    );
    assert_eq!(inv.block_stacks().len(), DOUBLE_SLOTS);
    inv.open_window(single(Kind::Barrel));
    assert_eq!(put(&mut inv, container::BARREL, 3), None);
    assert_eq!(put(&mut inv, level, 4), None);
    assert_eq!(inv.block_stacks().len(), SLOTS);
    inv.open_window(Window::Smelter(crate::furnace::Smelter::Furnace));
    assert_eq!(
        put(&mut inv, level, 0),
        Some(Problem::Invalid("wrong container for the open window"))
    );
}

#[test]
fn a_request_from_a_stale_view_is_refused() {
    let window = single(Kind::Chest);
    let mut shared: Vec<Option<Stack>> = vec![None; SLOTS];
    shared[0] = Some(Stack::new(id("cobblestone"), 32));
    let mut a = Inventory::new();
    let mut b = Inventory::new();
    for v in [&mut a, &mut b] {
        v.open_window(window);
        v.sync_block(&shared);
    }
    let stale = block(&b, container::LEVEL_ENTITY, 0);
    let source = block(&a, container::LEVEL_ENTITY, 0);
    let destination = main_slot(&a, 4);
    let out = run(
        &mut a,
        -1,
        vec![StackAction::Take {
            count: 10,
            source,
            destination,
        }],
    );
    assert_eq!(out.problem, None);
    shared = a.block_stacks();
    assert_eq!(b.sync_block(&shared), vec![Place::Block(0)]);
    let destination = main_slot(&b, 0);
    let before = b.clone();
    let out = run(
        &mut b,
        -1,
        vec![StackAction::Take {
            count: 32,
            source: stale,
            destination,
        }],
    );
    assert_eq!(out.problem, Some(Problem::Refused("stack id out of sync")));
    assert_eq!(b, before);
    let fresh = block(&b, container::LEVEL_ENTITY, 0);
    let out = run(
        &mut b,
        -2,
        vec![StackAction::Take {
            count: 22,
            source: fresh,
            destination,
        }],
    );
    assert_eq!(out.problem, None);
    assert_eq!(b.get(Place::Main(0)).map(|s| s.stack.count), Some(22));
}

#[derive(Debug, Clone)]
struct Op {
    viewer: usize,
    refresh: bool,
    action: u8,
    from: prop::sample::Index,
    to: u8,
    count: u8,
    container: u8,
    stale: bool,
    wild: u8,
}

fn op() -> impl Strategy<Value = Op> {
    (
        0usize..2,
        any::<bool>(),
        0u8..20,
        any::<prop::sample::Index>(),
        any::<u8>(),
        any::<u8>(),
        0u8..40,
        prop::bool::weighted(0.05),
        any::<u8>(),
    )
        .prop_map(
            |(viewer, refresh, action, from, to, count, container, stale, wild)| Op {
                viewer,
                refresh,
                action,
                from,
                to,
                count,
                container,
                stale,
                wild,
            },
        )
}

fn slot_of(client: &Inventory, kind: Kind, n: u8, container: u8, stale: bool) -> SlotRef {
    let (container, slot, place) = match n {
        0..36 => (
            if n < 9 {
                container::HOTBAR
            } else {
                container::INVENTORY
            },
            n,
            Place::Main(n),
        ),
        36 => (container::CURSOR, 0, Place::Cursor),
        _ => {
            let i = n - 37;
            let id = match container {
                0..34 => kind.container(),
                34..37 => container::LEVEL_ENTITY,
                37 => container::BARREL,
                _ => furnace_container::FUEL,
            };
            (id, i, Place::Block(i))
        }
    };
    let id = net(client, place);
    at(container, slot, if stale { id + 1 } else { id })
}

fn index_of(place: Place) -> u8 {
    match place {
        Place::Main(i) => i,
        Place::Cursor => 36,
        Place::Block(i) => 37 + i,
        _ => 0,
    }
}

fn action(client: &Inventory, kind: Kind, op: &Op) -> StackAction {
    let span = 37 + u8::try_from(client.window().slots()).unwrap_or(0);
    let filled: Vec<Place> = (0..span)
        .map(|n| match n {
            0..36 => Place::Main(n),
            36 => Place::Cursor,
            _ => Place::Block(n - 37),
        })
        .filter(|p| client.get(*p).is_some())
        .collect();
    let from = if filled.is_empty() || op.wild.is_multiple_of(10) {
        op.from.index(96).try_into().unwrap_or(0)
    } else {
        index_of(filled[op.from.index(filled.len())])
    };
    let to = if op.wild % 10 == 1 {
        op.to
    } else {
        op.to % span
    };
    let held = filled
        .iter()
        .find(|p| index_of(**p) == from)
        .and_then(|p| client.get(*p))
        .map_or(1, |s| s.stack.count);
    let count = if op.wild % 10 == 2 {
        op.count
    } else {
        1 + op.count % held.max(1)
    };
    let source = slot_of(client, kind, from, op.container, op.stale);
    let destination = slot_of(client, kind, to, op.container, false);
    match op.action {
        0..6 => StackAction::Take {
            count,
            source,
            destination,
        },
        6..12 => StackAction::Place {
            count,
            source,
            destination,
        },
        12..16 => StackAction::Swap {
            source,
            destination,
        },
        16..19 => StackAction::Drop {
            count,
            source,
            randomly: false,
        },
        _ => StackAction::Destroy { count, source },
    }
}

fn tally(into: &mut BTreeMap<(ItemId, u16), u64>, stack: Stack) {
    *into.entry((stack.item, stack.damage)).or_insert(0) += u64::from(stack.count);
}

fn world_total(
    views: &[Inventory; 2],
    shared: &[Option<Stack>],
    dropped: &[Stack],
) -> BTreeMap<(ItemId, u16), u64> {
    let mut out = BTreeMap::new();
    for v in views {
        for place in Inventory::places() {
            if let Some(s) = v.get(place) {
                tally(&mut out, s.stack);
            }
        }
    }
    for s in shared.iter().flatten().chain(dropped) {
        tally(&mut out, *s);
    }
    out
}

fn stack_of(name: usize, count: u8, damage: u16) -> Stack {
    let item = id(NAMES[name % NAMES.len()]);
    let max = table().max_stack(item).max(1);
    let damage = table()
        .tool(item)
        .map_or(0, |t| damage % t.durability.max(1));
    Stack {
        item,
        count: 1 + count % max,
        damage,
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn two_viewers_never_create_or_lose_items(
        kind in prop::sample::select(Kind::ALL.to_vec()),
        double in any::<bool>(),
        fill in prop::collection::vec((0u8..2, 0u8..54, 0usize..6, any::<u8>(), any::<u16>()), 0..40),
        ops in prop::collection::vec(op(), 1..40),
    ) {
        let window = Window::Chest { kind, double: double && kind.pairs() };
        let mut shared: Vec<Option<Stack>> = vec![None; window.slots()];
        let mut views = [Inventory::new(), Inventory::new()];
        for (who, slot, name, count, damage) in fill {
            let stack = stack_of(name, count, damage);
            match who {
                0 => {
                    if let Some(cell) = shared.get_mut(usize::from(slot)) {
                        *cell = Some(stack);
                    }
                }
                _ => {
                    let v = &mut views[usize::from(slot) % 2];
                    v.set(Place::Main(slot % 36), Some(stack));
                }
            }
        }
        for v in &mut views {
            v.open_window(window);
            v.sync_block(&shared);
        }
        let mut clients = views.clone();
        let mut dropped: Vec<Stack> = Vec::new();
        let start = world_total(&views, &shared, &dropped);
        for (n, op) in ops.iter().enumerate() {
            let me = op.viewer;
            if op.refresh {
                clients[me] = views[me].clone();
            }
            let request = -1 - i32::try_from(n).unwrap_or(0);
            let act = action(&clients[me], kind, op);
            let before = views[me].clone();
            let out = run(&mut views[me], request, vec![act]);
            clients[me] = views[me].clone();
            if let Some(problem) = out.problem {
                prop_assert_eq!(&views[me], &before, "{:?}", problem);
                prop_assert!(out.drops.is_empty());
                continue;
            }
            dropped.extend(out.drops);
            let now = views[me].block_stacks();
            if now != shared {
                shared = now;
                let other = 1 - me;
                views[other].sync_block(&shared);
            }
            for v in &views {
                prop_assert_eq!(&v.block_stacks(), &shared);
            }
            prop_assert_eq!(&world_total(&views, &shared, &dropped), &start);
        }
    }
}
