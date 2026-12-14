#![no_main]

use std::collections::HashMap;
use std::sync::LazyLock;

use lesslands_proto::packet::decode_body;
use lesslands_proto::packets::InventoryTransaction;
use lesslands_proto::packets::common::Vec3;
use lesslands_proto::packets::inventory::TransactionData;
use lesslands_proto::packets::player_auth_input::UseItemAction;
use lesslands_sim::inventory::{Inventory, Place};
use lesslands_sim::movement::Aabb;
use lesslands_sim::placement::{self, Actor, Blocks, Decision, Face, MAX_PLACED, Request, Table};
use lesslands_types::BlockPos;
use lesslands_world::{BlockStates, ItemTable, Stack, StateId, Vanilla};
use libfuzzer_sys::fuzz_target;

struct Setup {
    states: BlockStates,
    items: ItemTable,
    table: Table,
}

static SETUP: LazyLock<Setup> = LazyLock::new(|| {
    let states = BlockStates::vanilla().expect("vanilla block states");
    let items = ItemTable::new(&Vanilla::load().expect("vanilla data").items, &states).expect("item table");
    let table = Table::new(&items, &states);
    Setup {
        states,
        items,
        table,
    }
});

const HELD: [&str; 12] = [
    "minecraft:stone",
    "minecraft:oak_log",
    "minecraft:oak_stairs",
    "minecraft:oak_slab",
    "minecraft:wooden_door",
    "minecraft:torch",
    "minecraft:furnace",
    "minecraft:oak_leaves",
    "minecraft:anvil",
    "minecraft:oak_fence",
    "minecraft:iron_pickaxe",
    "minecraft:crafting_table",
];

const SCENERY: [&str; 8] = [
    "minecraft:stone",
    "minecraft:oak_slab",
    "minecraft:crafting_table",
    "minecraft:short_grass",
    "minecraft:tall_grass",
    "minecraft:water",
    "minecraft:wooden_door",
    "minecraft:torch",
];

struct Grid(HashMap<BlockPos, StateId>);

impl Blocks for Grid {
    fn block(&self, pos: BlockPos) -> Option<StateId> {
        if pos.x.unsigned_abs() > 16 || pos.z.unsigned_abs() > 16 || !(-8..24).contains(&pos.y) {
            return None;
        }
        let s = &SETUP.states;
        Some(self.0.get(&pos).copied().unwrap_or(if pos.y < 0 {
            s.default_state("minecraft:dirt").expect("dirt")
        } else {
            s.air()
        }))
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((head, body)) = data.split_at_checked(8) else {
        return;
    };
    let Ok(packet) = decode_body::<InventoryTransaction>(body) else {
        return;
    };
    let TransactionData::UseItem(t) = &packet.data else {
        return;
    };
    if t.action_type != UseItemAction::ClickBlock {
        return;
    }
    let s = &*SETUP;
    let mut grid = Grid(HashMap::new());
    for (i, &b) in head.iter().enumerate().skip(4) {
        let pos = BlockPos::new(i as i32 - 5, i32::from(b >> 5) - 1, i32::from(b & 7) - 3);
        let name = SCENERY[usize::from(b >> 3 & 7)];
        grid.0.insert(pos, s.states.default_state(name).expect("scenery"));
    }
    let held_name = HELD.get(usize::from(head[0] % 16));
    let mut inv = Inventory::new();
    if let Some(name) = held_name {
        let id = s.items.by_name(name).expect("item");
        inv.set(Place::Main(0), Some(Stack::new(id, 1 + head[1] % 64)));
    }
    let bodies = [
        Aabb::new(
            Vec3 { x: 0.2, y: 0.0, z: 0.2 },
            Vec3 { x: 0.8, y: 1.8, z: 0.8 },
        ),
        Aabb::new(
            Vec3 {
                x: f32::from(head[2] % 8) - 3.7,
                y: f32::from(head[2] >> 4) * 0.25,
                z: f32::from(head[3] % 8) - 3.7,
            },
            Vec3 {
                x: f32::from(head[2] % 8) - 3.1,
                y: f32::from(head[2] >> 4) * 0.25 + 1.8,
                z: f32::from(head[3] % 8) - 3.1,
            },
        ),
    ];
    let creative = head[1] & 0x80 != 0;
    let actor = Actor {
        eye: Vec3 {
            x: 0.5,
            y: 1.62,
            z: 0.5,
        },
        yaw: f32::from(head[3]) * 1.5 - 180.0,
        sneaking: head[1] & 0x40 != 0,
        creative,
        reach: if creative { 14.0 } else { 8.0 },
        held: inv.held().map(|slot| slot.stack),
    };
    let req = Request {
        clicked: BlockPos::new(t.block_position.x, t.block_position.y, t.block_position.z),
        face: t.block_face,
        click: t.clicked_position,
        hotbar_slot: t.hotbar_slot,
        hand: t.hand,
        held_network_id: t.held_item.network_id,
    };
    let world = placement::World {
        blocks: &grid,
        states: &s.states,
        table: &s.table,
        items: &s.items,
        bodies: &bodies,
    };
    let decision = placement::decide(&world, &actor, &req);
    match decision {
        Decision::Place(plan) => {
            let held = actor.held.expect("placed without an item");
            assert_eq!(plan.item, held.item);
            assert_eq!(plan.consume, !creative);
            assert!(req.face < 6 && req.hand == 0 && (0..9).contains(&req.hotbar_slot));
            assert_eq!(s.items.get(held.item).map(|d| d.network_id), Some(req.held_network_id));
            assert!(!plan.blocks.is_empty() && plan.blocks.len() <= MAX_PLACED);
            let (main, _) = plan.blocks[0];
            let side = Face::from_wire(req.face).and_then(|f| f.offset(req.clicked));
            assert!(main == req.clicked || Some(main) == side);
            let clicked = grid.block(req.clicked).expect("clicked a loaded block");
            assert_ne!(clicked, s.states.air());
            for &(pos, id) in &plan.blocks {
                assert!(grid.block(pos).is_some());
                if id == s.states.air() {
                    continue;
                }
                assert!(placement::within_reach(actor.eye, pos, actor.reach));
                let name = &*s.states.state(id).expect("state").name;
                if !name.ends_with("torch") && !name.ends_with("_slab") && s.states.is_solid(id) {
                    let cube = Aabb::block(pos);
                    assert!(bodies.iter().all(|b| !b.intersects(&cube)), "{name} inside a body");
                }
            }
            let before = inv.total();
            if plan.consume {
                assert!(inv.take_held(1).is_some());
            }
            assert_eq!(inv.total() + u64::from(plan.consume), before);
        }
        Decision::Interact { pos, .. } => assert_eq!(pos, req.clicked),
        Decision::Ignore => {}
        Decision::Refuse { resend, .. } => assert!(!resend.is_empty() && resend.len() <= 3),
    }
});
