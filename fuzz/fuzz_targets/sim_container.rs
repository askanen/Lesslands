#![no_main]

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use lesslands_proto::packet::decode_body;
use lesslands_proto::packets::ItemStackRequest;
use lesslands_proto::packets::crafting::furnace_container;
use lesslands_proto::packets::inventory::{FullContainerName, container};
use lesslands_proto::packets::stack_request::{SlotRef, StackAction, StackRequest, status};
use lesslands_sim::chest::{self, Chest, Kind};
use lesslands_sim::inventory::{Context, Inventory, Place, Window};
use lesslands_types::BlockPos;
use lesslands_world::{BlockEntity, BlockStates, ItemId, ItemTable, NamedStack, Stack, Vanilla};
use libfuzzer_sys::fuzz_target;

static ITEMS: LazyLock<ItemTable> = LazyLock::new(|| {
    let states = BlockStates::vanilla().expect("vanilla block states");
    let vanilla = Vanilla::load().expect("vanilla data");
    ItemTable::new(&vanilla.items, &states).expect("item table")
});

const NAMES: [&str; 8] = [
    "minecraft:cobblestone",
    "minecraft:oak_log",
    "minecraft:ender_pearl",
    "minecraft:iron_pickaxe",
    "minecraft:diamond_sword",
    "minecraft:chest",
    "minecraft:not_an_item",
    "minecraft:stick",
];

fn name(n: u8) -> &'static str {
    NAMES[usize::from(n) % NAMES.len()]
}

fn item(n: u8) -> Option<ItemId> {
    ITEMS.by_name(name(n))
}

type Key = (ItemId, u16);

fn tally(into: &mut BTreeMap<Key, i64>, stack: Stack) {
    *into.entry((stack.item, stack.damage)).or_insert(0) += i64::from(stack.count);
}

fn world(views: &[Inventory; 2], shared: &[Option<Stack>], dropped: &[Stack]) -> BTreeMap<Key, i64> {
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

fn check(inv: &Inventory) {
    let mut ids = HashSet::new();
    for place in Inventory::places().chain(Inventory::block_places()) {
        if let Some(slot) = inv.get(place) {
            let def = ITEMS.get(slot.stack.item).expect("known item");
            assert!(slot.stack.count >= 1 && slot.stack.count <= def.max_stack);
            assert!(slot.net_id > 0 && ids.insert(slot.net_id));
        }
    }
    for i in inv.window().slots()..chest::DOUBLE_SLOTS {
        assert_eq!(inv.get(Place::Block(i as u8)), None);
    }
}

fn record(data: &[u8]) -> Option<BlockEntity> {
    let (&head, rest) = data.split_first()?;
    let pos = BlockPos::new(i32::from(head as i8), 64, i32::from((head >> 4) as i8));
    let kinds = ["minecraft:chest", "minecraft:trapped_chest", "minecraft:barrel", "minecraft:furnace"];
    let mut e = BlockEntity::new(pos, kinds[usize::from(head) % kinds.len()]);
    let (items, values) = rest.split_at(rest.len().min(5 * 40));
    let mut slots = HashSet::new();
    for c in items.chunks_exact(5) {
        if c[2] == 0 || !slots.insert(c[0]) {
            continue;
        }
        e.items.push((
            c[0],
            NamedStack {
                name: name(c[1]).into(),
                count: c[2],
                damage: u16::from_le_bytes([c[3], c[4]]),
            },
        ));
    }
    let mut keys = HashSet::new();
    for c in values.chunks_exact(9).take(4) {
        let key = ["pair_x", "pair_z", "other", "pair_x"][usize::from(c[0] % 4)];
        if !keys.insert(key) {
            continue;
        }
        let mut v = [0u8; 8];
        v.copy_from_slice(&c[1..9]);
        let value = match c[0] >> 2 & 3 {
            0 => i64::from(pos.x) + i64::from(c[1] as i8 % 2),
            1 => i64::from(pos.z) + i64::from(c[1] as i8 % 2),
            _ => i64::from_le_bytes(v),
        };
        e.values.push((key.into(), value));
    }
    Some(e)
}

fn load(data: &[u8]) {
    let Some(e) = record(data) else {
        return;
    };
    let Some(c) = Chest::from_record(&e, &ITEMS) else {
        assert!(Kind::of_block(&e.kind).is_none());
        return;
    };
    for s in c.contents() {
        assert!(s.count >= 1 && s.count <= ITEMS.max_stack(s.item));
        let limit = ITEMS.tool(s.item).map_or(0, |t| t.durability.saturating_sub(1));
        assert!(s.damage <= limit);
    }
    if let Some(p) = c.pair {
        assert!(c.kind.pairs() && chest::adjacent(e.pos, p));
    }
    let again = c.to_record(e.pos, &ITEMS);
    assert_eq!(again.validate(), Ok(()));
    assert_eq!(Chest::from_record(&again, &ITEMS).as_ref(), Some(&c));
    let _ = chest::network_nbt(c.kind, e.pos, c.pair).expect("small compound");
}

fn slot(client: &Inventory, kind: Kind, n: u8, selector: u8, stale: bool) -> SlotRef {
    let (container_id, index, place) = match n % 96 {
        n if n < 9 => (container::HOTBAR, n, Place::Main(n)),
        n if n < 36 => (container::INVENTORY, n, Place::Main(n)),
        36 => (container::CURSOR, 0, Place::Cursor),
        n => {
            let i = n - 37;
            let id = match selector % 16 {
                0 => container::LEVEL_ENTITY,
                1 => container::BARREL,
                2 => furnace_container::FUEL,
                3 => container::CRAFTING_INPUT,
                _ => kind.container(),
            };
            (id, i, Place::Block(i))
        }
    };
    let id = client.get(place).map_or(0, |s| s.net_id);
    SlotRef {
        container: FullContainerName::of(container_id),
        slot: index,
        stack_network_id: if stale { id.wrapping_add(1) } else { id },
    }
}

fn structured(client: &Inventory, kind: Kind, ops: &[u8], request_id: i32) -> StackRequest {
    let mut actions = Vec::new();
    for op in ops.chunks_exact(5).take(6) {
        let stale = op[4] & 0x80 != 0;
        let source = slot(client, kind, op[1], op[4], stale);
        let destination = slot(client, kind, op[2], op[4] >> 4, false);
        let count = op[3] % 70;
        actions.push(match op[0] % 6 {
            0 | 1 => StackAction::Take {
                count,
                source,
                destination,
            },
            2 | 3 => StackAction::Place {
                count,
                source,
                destination,
            },
            4 => StackAction::Swap {
                source,
                destination,
            },
            _ => StackAction::Drop {
                count,
                source,
                randomly: false,
            },
        });
    }
    StackRequest {
        request_id,
        actions,
        filter_strings: Vec::new(),
        filter_cause: 0,
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&flags, rest)) = data.split_first() else {
        return;
    };
    if flags & 0x80 != 0 {
        load(rest);
        return;
    }
    let kind = Kind::ALL[usize::from(flags >> 1 & 3) % Kind::ALL.len()];
    let window = Window::Chest {
        kind,
        double: flags & 0x20 != 0 && kind.pairs(),
    };
    let (seed, rest) = rest.split_at(rest.len().min(90));
    let mut shared: Vec<Option<Stack>> = vec![None; window.slots()];
    let mut views = [Inventory::new(), Inventory::new()];
    for c in seed.chunks_exact(3) {
        let Some(id) = item(c[1]) else {
            continue;
        };
        let stack = Stack::new(id, (c[2] % 64).max(1).min(ITEMS.max_stack(id)));
        match c[0] % 3 {
            0 => {
                if let Some(cell) = shared.get_mut(usize::from(c[0] / 3) % chest::DOUBLE_SLOTS) {
                    *cell = Some(stack);
                }
            }
            n => views[usize::from(n - 1)].set(Place::Main(c[0] / 3 % 36), Some(stack)),
        }
    }
    for v in &mut views {
        v.open_window(window);
        v.sync_block(&shared);
    }
    let mut clients = views.clone();
    let mut dropped = Vec::new();
    let start = world(&views, &shared, &dropped);
    let requests: Vec<(usize, StackRequest)> = if flags & 1 == 1 {
        match decode_body::<ItemStackRequest>(rest) {
            Ok(p) => p
                .requests
                .into_iter()
                .enumerate()
                .map(|(n, r)| (n % 2, r))
                .collect(),
            Err(_) => return,
        }
    } else {
        rest.chunks(31)
            .take(8)
            .enumerate()
            .filter_map(|(n, chunk)| {
                let (&who, ops) = chunk.split_first()?;
                let me = usize::from(who & 1);
                if who & 2 != 0 {
                    clients[me] = views[me].clone();
                }
                Some((me, structured(&clients[me], kind, ops, -1 - 2 * n as i32)))
            })
            .collect()
    };
    for (n, (me, request)) in requests.iter().enumerate() {
        let me = *me;
        let before = views[me].clone();
        let ctx = Context {
            creative: false,
            tick: n as u64,
            drop_room: u16::from(flags >> 3 & 3) * 16,
        };
        let out = views[me].handle(&ITEMS, request, ctx);
        assert_eq!(out.response.request_id, request.request_id);
        if out.problem.is_some() {
            assert_eq!(out.response.status, status::ERROR);
            assert!(views[me] == before);
            assert!(out.drops.is_empty());
            continue;
        }
        check(&views[me]);
        dropped.extend(out.drops);
        let now = views[me].block_stacks();
        if now != shared {
            shared = now;
            let other = 1 - me;
            views[other].sync_block(&shared);
            check(&views[other]);
        }
        assert_eq!(views[0].block_stacks(), shared);
        assert_eq!(views[1].block_stacks(), shared);
        assert_eq!(world(&views, &shared, &dropped), start);
    }
});
