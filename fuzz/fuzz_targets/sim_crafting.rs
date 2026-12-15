#![no_main]

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use lesslands_proto::packet::decode_body;
use lesslands_proto::packets::ItemStackRequest;
use lesslands_proto::packets::inventory::{FullContainerName, container};
use lesslands_proto::packets::stack_request::{SlotRef, StackAction, StackRequest, status};
use lesslands_sim::furnace::Smelter;
use lesslands_sim::inventory::{Books, Context, GRID_FIRST_SLOT, Inventory, Place, Window};
use lesslands_sim::recipes::{Recipe, Recipes};
use lesslands_world::{BlockStates, ItemId, ItemTable, Stack, Vanilla};
use libfuzzer_sys::fuzz_target;

static ITEMS: LazyLock<ItemTable> = LazyLock::new(|| {
    let states = BlockStates::vanilla().expect("vanilla block states");
    let vanilla = Vanilla::load().expect("vanilla data");
    ItemTable::new(&vanilla.items, &states).expect("item table")
});

static RECIPES: LazyLock<Recipes> =
    LazyLock::new(|| Recipes::vanilla(&ITEMS).expect("vanilla recipes"));

static BOOK: LazyLock<Vec<&'static Recipe>> = LazyLock::new(|| RECIPES.iter().collect());

const NAMES: [&str; 12] = [
    "minecraft:oak_log",
    "minecraft:oak_planks",
    "minecraft:birch_planks",
    "minecraft:stick",
    "minecraft:cobblestone",
    "minecraft:coal",
    "minecraft:iron_ingot",
    "minecraft:wheat",
    "minecraft:milk_bucket",
    "minecraft:sugar",
    "minecraft:egg",
    "minecraft:diamond",
];

fn item(n: u8) -> ItemId {
    let name = NAMES[usize::from(n) % NAMES.len()];
    ITEMS.by_name(name).expect("item")
}

fn start(seed: &[u8], window: Window) -> Inventory {
    let mut inv = Inventory::new();
    inv.open_window(window);
    for chunk in seed.chunks_exact(3).take(24) {
        let id = item(chunk[1]);
        let count = (chunk[2] % 64).max(1).min(ITEMS.max_stack(id));
        let place = match chunk[0] % 49 {
            n if n < 36 => Place::Main(n),
            n => Place::Grid(n - 36),
        };
        inv.set(place, Some(Stack::new(id, count)));
    }
    inv
}

fn slot(inv: &Inventory, n: u8, stale: bool) -> SlotRef {
    let (container_id, slot, place) = match n % 49 {
        n if n < 9 => (container::HOTBAR, n, Place::Main(n)),
        n if n < 36 => (container::INVENTORY, n, Place::Main(n)),
        n => (container::CRAFTING_INPUT, GRID_FIRST_SLOT + n - 36, Place::Grid(n - 36)),
    };
    let id = inv.get(place).map_or(0, |s| s.net_id);
    SlotRef {
        container: FullContainerName::of(container_id),
        slot,
        stack_network_id: if stale { id + 1 } else { id },
    }
}

fn structured(inv: &Inventory, ops: &[u8], request_id: i32) -> StackRequest {
    let mut actions = Vec::new();
    for op in ops.chunks_exact(4).take(12) {
        let action = match op[0] % 6 {
            0 | 1 => {
                let index = usize::from(u16::from_le_bytes([op[1], op[2]])) % BOOK.len();
                let recipe_network_id = BOOK[index].network_id;
                let crafts = op[3] % 70;
                if op[0] % 6 == 0 {
                    StackAction::CraftRecipe {
                        recipe_network_id,
                        crafts,
                    }
                } else {
                    StackAction::AutoCraftRecipe {
                        recipe_network_id,
                        crafts,
                        ingredients: Vec::new(),
                    }
                }
            }
            2 => StackAction::Consume {
                count: op[2] % 70,
                source: slot(inv, op[1], op[3] & 1 == 1),
            },
            3 => StackAction::Create {
                results_slot: op[1] % 4,
            },
            4 => StackAction::Place {
                count: op[2] % 80,
                source: SlotRef {
                    container: FullContainerName::of(container::CREATED_OUTPUT),
                    slot: 50,
                    stack_network_id: request_id,
                },
                destination: slot(inv, op[1] % 36, false),
            },
            _ => StackAction::Place {
                count: op[3] % 70,
                source: slot(inv, op[1], false),
                destination: slot(inv, op[2], false),
            },
        };
        actions.push(action);
    }
    StackRequest {
        request_id,
        actions,
        filter_strings: Vec::new(),
        filter_cause: 0,
    }
}

fn counts(inv: &Inventory) -> BTreeMap<ItemId, i64> {
    let mut out = BTreeMap::new();
    for place in Inventory::places().chain(Inventory::block_places()) {
        if let Some(s) = inv.get(place) {
            *out.entry(s.stack.item).or_insert(0) += i64::from(s.stack.count);
        }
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
    assert_eq!(inv.get(Place::Created), None);
}

fuzz_target!(|data: &[u8]| {
    let Some((&flags, rest)) = data.split_first() else {
        return;
    };
    let window = match flags >> 2 & 3 {
        0 => Window::None,
        1 | 2 => Window::Table,
        _ => Window::Smelter(Smelter::Furnace),
    };
    let (seed, rest) = rest.split_at(rest.len().min(72));
    let mut inv = start(seed, window);
    let requests = if flags & 1 == 1 {
        match decode_body::<ItemStackRequest>(rest) {
            Ok(p) => p.requests,
            Err(_) => return,
        }
    } else {
        rest.chunks(48)
            .take(4)
            .enumerate()
            .map(|(n, ops)| structured(&inv, ops, -1 - 2 * n as i32))
            .collect()
    };
    let books = Books {
        creative: None,
        recipes: Some(&RECIPES),
    };
    for (n, request) in requests.iter().enumerate() {
        let snapshot = inv.clone();
        let before = counts(&inv);
        let ctx = Context {
            creative: false,
            tick: n as u64,
            drop_room: u16::from(flags >> 4 & 7),
        };
        let out = inv.handle_with(&ITEMS, request, ctx, books);
        assert_eq!(out.response.request_id, request.request_id);
        if out.problem.is_some() {
            assert_eq!(out.response.status, status::ERROR);
            assert!(inv == snapshot);
            continue;
        }
        check(&inv);
        let mut delta: BTreeMap<ItemId, i64> = before.iter().map(|(k, v)| (*k, -v)).collect();
        for (k, v) in counts(&inv) {
            *delta.entry(k).or_insert(0) += v;
        }
        for d in &out.drops {
            *delta.entry(d.item).or_insert(0) += i64::from(d.count);
        }
        let mut made: BTreeMap<ItemId, i64> = BTreeMap::new();
        let mut used = 0i64;
        for action in &request.actions {
            let (StackAction::CraftRecipe {
                recipe_network_id,
                crafts,
            }
            | StackAction::AutoCraftRecipe {
                recipe_network_id,
                crafts,
                ..
            }) = action
            else {
                continue;
            };
            let recipe = RECIPES.get(*recipe_network_id).expect("a crafted recipe exists");
            let crafts = i64::from(*crafts);
            for o in &recipe.outputs {
                *made.entry(o.item).or_insert(0) += i64::from(o.count) * crafts;
            }
            used += recipe.ingredients().len() as i64 * crafts;
        }
        let net: i64 = delta.values().sum();
        let produced: i64 = made.values().sum();
        assert_eq!(net, produced - used);
        for (k, v) in &delta {
            assert!(*v <= made.get(k).copied().unwrap_or(0));
        }
    }
});
