#![no_main]

use std::collections::HashSet;
use std::sync::LazyLock;

use lesslands_proto::packet::decode_body;
use lesslands_proto::packets::ItemStackRequest;
use lesslands_proto::packets::stack_request::status;
use lesslands_sim::inventory::{Context, Inventory, Place};
use lesslands_world::{BlockStates, ItemTable, Stack, Vanilla};
use libfuzzer_sys::fuzz_target;

static ITEMS: LazyLock<ItemTable> = LazyLock::new(|| {
    let states = BlockStates::vanilla().expect("vanilla block states");
    let vanilla = Vanilla::load().expect("vanilla data");
    ItemTable::new(&vanilla.items, &states).expect("item table")
});

static START: LazyLock<Inventory> = LazyLock::new(|| {
    let mut inv = Inventory::new();
    let fill = [
        (0, "minecraft:wooden_pickaxe", 1),
        (1, "minecraft:dirt", 40),
        (2, "minecraft:dirt", 64),
        (3, "minecraft:stone", 7),
        (9, "minecraft:iron_helmet", 1),
        (10, "minecraft:shield", 1),
        (11, "minecraft:bucket", 16),
        (35, "minecraft:cobblestone", 1),
    ];
    for (slot, name, count) in fill {
        let id = ITEMS.by_name(name).expect("item");
        inv.set(Place::Main(slot), Some(Stack::new(id, count)));
    }
    inv
});

fn check(inv: &Inventory) {
    let mut ids = HashSet::new();
    for place in Inventory::places() {
        if let Some(slot) = inv.get(place) {
            let def = ITEMS.get(slot.stack.item).expect("known item");
            assert!(slot.stack.count >= 1 && slot.stack.count <= def.max_stack);
            assert!(slot.net_id > 0 && ids.insert(slot.net_id));
            if let Place::Armor(i) = place {
                assert_eq!(def.armor.map(|a| a.index()), Some(usize::from(i)));
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&flags, body)) = data.split_first() else {
        return;
    };
    let Ok(packet) = decode_body::<ItemStackRequest>(body) else {
        return;
    };
    let mut inv = START.clone();
    for (n, request) in packet.requests.iter().enumerate() {
        let before = inv.total();
        let snapshot = inv.clone();
        let ctx = Context {
            creative: flags & 1 == 1,
            tick: n as u64,
            drop_room: u16::from(flags >> 1 & 7),
        };
        let out = inv.handle(&ITEMS, request, ctx);
        let dropped: u64 = out.drops.iter().map(|s| u64::from(s.count)).sum();
        assert_eq!(out.response.request_id, request.request_id);
        assert!(out.drops.len() <= usize::from(ctx.drop_room));
        if out.problem.is_some() {
            assert_eq!(out.response.status, status::ERROR);
            assert!(inv == snapshot);
        } else if ctx.creative {
            assert!(inv.total() + dropped <= before);
        } else {
            assert_eq!(inv.total() + dropped, before);
        }
        check(&inv);
    }
});
