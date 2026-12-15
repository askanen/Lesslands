use std::collections::HashMap;
use std::sync::LazyLock;

use lesslands_world::Vanilla;
use proptest::prelude::*;

use super::*;

struct Setup {
    states: BlockStates,
    items: ItemTable,
    table: Table,
}

static SETUP: LazyLock<Option<Setup>> = LazyLock::new(|| {
    let states = BlockStates::vanilla().ok()?;
    let items = ItemTable::new(&Vanilla::load().ok()?.items, &states).ok()?;
    let table = Table::new(&items, &states);
    Some(Setup {
        states,
        items,
        table,
    })
});

fn setup() -> &'static Setup {
    SETUP.as_ref().unwrap_or_else(|| unreachable!())
}

const GROUND: i32 = -61;
const LIMIT: i32 = 24;

struct Grid {
    blocks: HashMap<BlockPos, StateId>,
    air: StateId,
    ground: StateId,
}

impl Grid {
    fn new() -> Self {
        let s = setup();
        Self {
            blocks: HashMap::new(),
            air: s.states.air(),
            ground: state("minecraft:grass_block"),
        }
    }

    fn set(&mut self, pos: BlockPos, name: &str) {
        self.blocks.insert(pos, state(name));
    }
}

impl Blocks for Grid {
    fn block(&self, pos: BlockPos) -> Option<StateId> {
        if pos.x.unsigned_abs() > LIMIT.unsigned_abs()
            || pos.z.unsigned_abs() > LIMIT.unsigned_abs()
            || !(-64..320).contains(&pos.y)
        {
            return None;
        }
        Some(
            self.blocks
                .get(&pos)
                .copied()
                .unwrap_or(if pos.y <= GROUND {
                    self.ground
                } else {
                    self.air
                }),
        )
    }
}

fn state(name: &str) -> StateId {
    setup()
        .states
        .default_state(name)
        .unwrap_or_else(|| unreachable!())
}

fn item(name: &str) -> ItemId {
    setup()
        .items
        .by_name(name)
        .unwrap_or_else(|| unreachable!())
}

fn net(name: &str) -> i16 {
    setup().items.get(item(name)).map_or(0, |d| d.network_id)
}

fn body_at(x: f32, z: f32) -> Aabb {
    Aabb::new(
        vec3(x - 0.3, GROUND as f32 + 1.0, z - 0.3),
        vec3(x + 0.3, GROUND as f32 + 2.8, z + 0.3),
    )
}

fn actor(held: Option<&str>, yaw: f32) -> Actor {
    Actor {
        eye: vec3(0.5, GROUND as f32 + 1.0 + 1.62, 0.5),
        yaw,
        sneaking: false,
        creative: false,
        reach: 8.0,
        held: held.map(|n| Stack::new(item(n), 10)),
    }
}

fn click(pos: BlockPos, face: Face, y: f32, held: Option<&str>) -> Request {
    Request {
        clicked: pos,
        face: face as u8,
        click: vec3(0.5, y, 0.5),
        hotbar_slot: 0,
        hand: 0,
        held_network_id: held.map_or(0, net),
    }
}

fn decide_in(grid: &Grid, bodies: &[Aabb], actor: &Actor, req: &Request) -> Decision {
    let s = setup();
    let w = World {
        blocks: grid,
        states: &s.states,
        table: &s.table,
        items: &s.items,
        bodies,
    };
    decide(&w, actor, req)
}

type Placed = (BlockPos, String, Vec<(String, String)>);

fn nth(p: &[Placed], i: usize) -> &Placed {
    p.get(i)
        .unwrap_or_else(|| unreachable!("no block {i} in {p:?}"))
}

fn placed(d: &Decision) -> Vec<Placed> {
    let Decision::Place(plan) = d else {
        return Vec::new();
    };
    plan.blocks
        .iter()
        .map(|&(pos, id)| {
            let st = setup().states.state(id).unwrap_or_else(|| unreachable!());
            let props = st
                .properties
                .iter()
                .map(|(k, v)| {
                    let v = match v {
                        PropertyValue::Byte(b) => b.to_string(),
                        PropertyValue::Short(b) => b.to_string(),
                        PropertyValue::Int(b) => b.to_string(),
                        PropertyValue::String(b) => b.to_string(),
                    };
                    (k.to_string(), v)
                })
                .collect();
            (pos, st.name.to_string(), props)
        })
        .collect()
}

fn get<'a>(props: &'a [(String, String)], key: &str) -> &'a str {
    props
        .iter()
        .find(|(k, _)| k == key)
        .map_or("", |(_, v)| v.as_str())
}

fn refusal(d: &Decision) -> Option<Refusal> {
    match d {
        Decision::Refuse { refusal, .. } => Some(*refusal),
        _ => None,
    }
}

const EAST: BlockPos = BlockPos::new(2, GROUND, 0);
const ABOVE_EAST: BlockPos = BlockPos::new(2, GROUND + 1, 0);

#[test]
fn stone_on_the_ground_goes_on_top() {
    let grid = Grid::new();
    let held = Some("minecraft:stone");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    let p = placed(&d);
    assert_eq!(p.len(), 1);
    assert_eq!(nth(&p, 0).0, ABOVE_EAST);
    assert_eq!(nth(&p, 0).1, "minecraft:stone");
    assert!(matches!(d, Decision::Place(ref plan) if plan.consume));
    let mut creative = actor(held, 0.0);
    creative.creative = true;
    let d = decide_in(&grid, &[], &creative, &click(EAST, Face::Up, 1.0, held));
    assert!(matches!(d, Decision::Place(ref plan) if !plan.consume));
}

#[test]
fn a_block_inside_a_player_is_refused() {
    let grid = Grid::new();
    let held = Some("minecraft:stone");
    let own = body_at(0.5, 0.5);
    let below = BlockPos::new(0, GROUND, 0);
    let d = decide_in(
        &grid,
        &[own],
        &actor(held, 0.0),
        &click(below, Face::Up, 1.0, held),
    );
    assert_eq!(refusal(&d), Some(Refusal::Obstructed));
    let other = body_at(2.9, 0.5);
    let d = decide_in(
        &grid,
        &[other],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    assert_eq!(refusal(&d), Some(Refusal::Obstructed));
    let beside = body_at(3.3, 0.5);
    let d = decide_in(
        &grid,
        &[beside],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    assert!(matches!(d, Decision::Place(_)), "{d:?}");
    let torch = Some("minecraft:torch");
    let d = decide_in(
        &grid,
        &[own],
        &actor(torch, 0.0),
        &click(below, Face::Up, 1.0, torch),
    );
    assert!(
        matches!(d, Decision::Place(_)),
        "torches have no collision: {d:?}"
    );
}

#[test]
fn far_clicks_are_refused_and_very_far_ones_strike() {
    let grid = Grid::new();
    let held = Some("minecraft:stone");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(BlockPos::new(9, GROUND, 0), Face::Up, 1.0, held),
    );
    assert_eq!(refusal(&d), Some(Refusal::TooFar));
    assert!(!Refusal::TooFar.strikes());
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(BlockPos::new(20, GROUND, 0), Face::Up, 1.0, held),
    );
    assert_eq!(refusal(&d), Some(Refusal::FarTooFar));
    assert!(Refusal::FarTooFar.strikes());
}

#[test]
fn the_held_item_must_match_and_be_a_block() {
    let grid = Grid::new();
    let stone = Some("minecraft:stone");
    let d = decide_in(
        &grid,
        &[],
        &actor(None, 0.0),
        &click(EAST, Face::Up, 1.0, None),
    );
    assert_eq!(d, Decision::Ignore);
    let d = decide_in(
        &grid,
        &[],
        &actor(None, 0.0),
        &click(EAST, Face::Up, 1.0, stone),
    );
    assert_eq!(refusal(&d), Some(Refusal::Desync));
    let pick = Some("minecraft:iron_pickaxe");
    let d = decide_in(
        &grid,
        &[],
        &actor(pick, 0.0),
        &click(EAST, Face::Up, 1.0, pick),
    );
    assert_eq!(d, Decision::Ignore);
    let fence = Some("minecraft:oak_fence");
    let d = decide_in(
        &grid,
        &[],
        &actor(fence, 0.0),
        &click(EAST, Face::Up, 1.0, fence),
    );
    assert_eq!(
        refusal(&d),
        Some(Refusal::Unsupported(item("minecraft:oak_fence")))
    );
}

#[test]
fn malformed_requests_strike() {
    let grid = Grid::new();
    let held = Some("minecraft:stone");
    let a = actor(held, 0.0);
    let mut bad = click(EAST, Face::Up, 1.0, held);
    bad.face = 6;
    assert!(refusal(&decide_in(&grid, &[], &a, &bad)).is_some_and(Refusal::strikes));
    let mut bad = click(EAST, Face::Up, 1.0, held);
    bad.click.x = f32::NAN;
    assert!(refusal(&decide_in(&grid, &[], &a, &bad)).is_some_and(Refusal::strikes));
    let mut bad = click(EAST, Face::Up, 1.0, held);
    bad.hotbar_slot = 9;
    assert!(refusal(&decide_in(&grid, &[], &a, &bad)).is_some_and(Refusal::strikes));
    let air = BlockPos::new(2, GROUND + 3, 0);
    let d = decide_in(&grid, &[], &a, &click(air, Face::Up, 1.0, held));
    assert_eq!(refusal(&d), Some(Refusal::ClickedAir));
}

#[test]
fn logs_follow_the_clicked_face() {
    let mut grid = Grid::new();
    grid.set(ABOVE_EAST, "minecraft:stone");
    let held = Some("minecraft:oak_log");
    for (face, axis) in [(Face::Up, "y"), (Face::West, "x"), (Face::North, "z")] {
        let d = decide_in(
            &grid,
            &[],
            &actor(held, 0.0),
            &click(ABOVE_EAST, face, 0.5, held),
        );
        let p = placed(&d);
        assert_eq!(p.len(), 1, "{face:?} {d:?}");
        assert_eq!(get(&nth(&p, 0).2, "pillar_axis"), axis);
        assert_eq!(Some(nth(&p, 0).0), face.offset(ABOVE_EAST));
    }
}

#[test]
fn stairs_face_the_player_and_flip_on_the_upper_half() {
    let mut grid = Grid::new();
    grid.set(ABOVE_EAST, "minecraft:stone");
    let held = Some("minecraft:oak_stairs");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, -90.0),
        &click(ABOVE_EAST, Face::Up, 1.0, held),
    );
    let p = placed(&d);
    assert_eq!(nth(&p, 0).1, "minecraft:oak_stairs");
    assert_eq!(get(&nth(&p, 0).2, "weirdo_direction"), "0");
    assert_eq!(get(&nth(&p, 0).2, "upside_down_bit"), "0");
    assert_eq!(get(&nth(&p, 0).2, "minecraft:corner"), "none");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 180.0),
        &click(ABOVE_EAST, Face::West, 0.75, held),
    );
    let p = placed(&d);
    assert_eq!(get(&nth(&p, 0).2, "weirdo_direction"), "3");
    assert_eq!(get(&nth(&p, 0).2, "upside_down_bit"), "1");
}

#[test]
fn slabs_stack_into_a_double_slab() {
    let mut grid = Grid::new();
    let held = Some("minecraft:oak_slab");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    let p = placed(&d);
    assert_eq!(nth(&p, 0).1, "minecraft:oak_slab");
    assert_eq!(get(&nth(&p, 0).2, "minecraft:vertical_half"), "bottom");
    grid.set(ABOVE_EAST, "minecraft:oak_slab");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(ABOVE_EAST, Face::Up, 0.5, held),
    );
    let p = placed(&d);
    assert_eq!(nth(&p, 0).0, ABOVE_EAST);
    assert_eq!(nth(&p, 0).1, "minecraft:oak_double_slab");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    assert_eq!(nth(&placed(&d), 0).1, "minecraft:oak_double_slab");
    let stone = BlockPos::new(2, GROUND + 2, 1);
    grid.set(stone, "minecraft:stone");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(stone, Face::North, 0.8, held),
    );
    let p = placed(&d);
    assert_eq!(get(&nth(&p, 0).2, "minecraft:vertical_half"), "top");
    let other = Some("minecraft:spruce_slab");
    let d = decide_in(
        &grid,
        &[],
        &actor(other, 0.0),
        &click(ABOVE_EAST, Face::Up, 0.5, other),
    );
    let p = placed(&d);
    assert_eq!(nth(&p, 0).1, "minecraft:spruce_slab");
    assert_eq!(nth(&p, 0).0, BlockPos::new(2, GROUND + 2, 0));
}

#[test]
fn doors_take_two_blocks_and_a_hinge() {
    let mut grid = Grid::new();
    let held = Some("minecraft:wooden_door");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    let p = placed(&d);
    assert_eq!(p.len(), 2, "{d:?}");
    assert_eq!(nth(&p, 0).0, ABOVE_EAST);
    assert_eq!(nth(&p, 1).0, BlockPos::new(2, GROUND + 2, 0));
    assert_eq!(get(&nth(&p, 0).2, "upper_block_bit"), "0");
    assert_eq!(get(&nth(&p, 1).2, "upper_block_bit"), "1");
    assert_eq!(get(&nth(&p, 0).2, "minecraft:cardinal_direction"), "west");
    assert_eq!(get(&nth(&p, 0).2, "door_hinge_bit"), "0");
    grid.set(BlockPos::new(1, GROUND + 1, 0), "minecraft:stone");
    grid.set(BlockPos::new(1, GROUND + 2, 0), "minecraft:stone");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    assert_eq!(get(&nth(&placed(&d), 0).2, "door_hinge_bit"), "1");
    grid.set(BlockPos::new(2, GROUND + 2, 0), "minecraft:stone");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    assert_eq!(refusal(&d), Some(Refusal::NotReplaceable));
    let wall = BlockPos::new(3, GROUND + 1, 0);
    grid.set(wall, "minecraft:stone");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(wall, Face::West, 0.5, held),
    );
    assert_eq!(refusal(&d), Some(Refusal::NeedsSupport));
}

#[test]
fn torches_attach_to_the_clicked_face() {
    let mut grid = Grid::new();
    let held = Some("minecraft:torch");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    assert_eq!(get(&nth(&placed(&d), 0).2, "torch_facing_direction"), "top");
    grid.set(ABOVE_EAST, "minecraft:stone");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(ABOVE_EAST, Face::West, 0.5, held),
    );
    let p = placed(&d);
    assert_eq!(nth(&p, 0).0, BlockPos::new(1, GROUND + 1, 0));
    assert_eq!(get(&nth(&p, 0).2, "torch_facing_direction"), "east");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(ABOVE_EAST, Face::Down, 0.0, held),
    );
    assert!(refusal(&d).is_some());
}

#[test]
fn furnaces_face_the_player_and_ui_blocks_are_interacted_with() {
    let mut grid = Grid::new();
    let held = Some("minecraft:furnace");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    assert_eq!(
        get(&nth(&placed(&d), 0).2, "minecraft:cardinal_direction"),
        "north"
    );
    let d = decide_in(
        &grid,
        &[],
        &actor(held, -90.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    assert_eq!(
        get(&nth(&placed(&d), 0).2, "minecraft:cardinal_direction"),
        "west"
    );
    let chest = Some("minecraft:chest");
    let d = decide_in(
        &grid,
        &[],
        &actor(chest, 90.0),
        &click(EAST, Face::Up, 1.0, chest),
    );
    assert_eq!(
        get(&nth(&placed(&d), 0).2, "minecraft:cardinal_direction"),
        "east"
    );
    grid.set(ABOVE_EAST, "minecraft:crafting_table");
    let stone = Some("minecraft:stone");
    let d = decide_in(
        &grid,
        &[],
        &actor(stone, 0.0),
        &click(ABOVE_EAST, Face::Up, 1.0, stone),
    );
    assert!(matches!(d, Decision::Interact { pos, .. } if pos == ABOVE_EAST));
    let mut sneaking = actor(stone, 0.0);
    sneaking.sneaking = true;
    let d = decide_in(
        &grid,
        &[],
        &sneaking,
        &click(ABOVE_EAST, Face::Up, 1.0, stone),
    );
    assert_eq!(nth(&placed(&d), 0).0, BlockPos::new(2, GROUND + 2, 0));
    sneaking.held = None;
    let d = decide_in(
        &grid,
        &[],
        &sneaking,
        &click(ABOVE_EAST, Face::Up, 1.0, None),
    );
    assert!(matches!(d, Decision::Interact { .. }));
}

#[test]
fn barrels_face_the_player_or_up_and_down_when_close() {
    let mut grid = Grid::new();
    let held = Some("minecraft:barrel");
    let facing = |grid: &Grid, actor: &Actor, req: &Request| {
        let d = decide_in(grid, &[], actor, req);
        let p = placed(&d);
        assert_eq!(nth(&p, 0).1, "minecraft:barrel");
        assert_eq!(get(&nth(&p, 0).2, "open_bit"), "0");
        get(&nth(&p, 0).2, "facing_direction").to_owned()
    };
    assert_eq!(
        facing(&grid, &actor(held, 0.0), &click(EAST, Face::Up, 1.0, held)),
        "2"
    );
    let far = BlockPos::new(4, GROUND, 0);
    assert_eq!(
        facing(&grid, &actor(held, -90.0), &click(far, Face::Up, 1.0, held)),
        "4"
    );
    let below_eye = BlockPos::new(1, GROUND, 0);
    assert_eq!(
        facing(
            &grid,
            &actor(held, -90.0),
            &click(below_eye, Face::Up, 1.0, held)
        ),
        "4"
    );
    let low = BlockPos::new(1, GROUND - 1, 0);
    grid.set(BlockPos::new(1, GROUND, 0), "minecraft:air");
    assert_eq!(
        facing(&grid, &actor(held, -90.0), &click(low, Face::Up, 1.0, held)),
        "1"
    );
    let high = BlockPos::new(1, GROUND + 4, 0);
    grid.set(high, "minecraft:stone");
    assert_eq!(
        facing(
            &grid,
            &actor(held, 0.0),
            &click(high, Face::Down, 0.0, held)
        ),
        "0"
    );
}

#[test]
fn leaves_are_persistent_and_tall_grass_is_replaced_whole() {
    let mut grid = Grid::new();
    let held = Some("minecraft:oak_leaves");
    let d = decide_in(
        &grid,
        &[],
        &actor(held, 0.0),
        &click(EAST, Face::Up, 1.0, held),
    );
    assert_eq!(get(&nth(&placed(&d), 0).2, "persistent_bit"), "1");
    let lower = ABOVE_EAST;
    let upper = BlockPos::new(2, GROUND + 2, 0);
    let s = setup();
    let tall = state("minecraft:tall_grass");
    grid.blocks.insert(lower, tall);
    let top = with(&s.states, tall, &[("upper_block_bit", Value::Bit(true))])
        .unwrap_or_else(|| unreachable!());
    grid.blocks.insert(upper, top);
    let stone = Some("minecraft:stone");
    let d = decide_in(
        &grid,
        &[],
        &actor(stone, 0.0),
        &click(upper, Face::West, 0.5, stone),
    );
    let p = placed(&d);
    assert_eq!(p.len(), 2, "{d:?}");
    assert_eq!(
        (nth(&p, 0).0, nth(&p, 0).1.as_str()),
        (upper, "minecraft:stone")
    );
    assert_eq!(
        (nth(&p, 1).0, nth(&p, 1).1.as_str()),
        (lower, "minecraft:air")
    );
}

const HELD: [&str; 10] = [
    "minecraft:stone",
    "minecraft:oak_log",
    "minecraft:oak_stairs",
    "minecraft:oak_slab",
    "minecraft:wooden_door",
    "minecraft:torch",
    "minecraft:furnace",
    "minecraft:oak_fence",
    "minecraft:iron_pickaxe",
    "minecraft:crafting_table",
];

const SCENERY: [&str; 6] = [
    "minecraft:stone",
    "minecraft:oak_slab",
    "minecraft:crafting_table",
    "minecraft:short_grass",
    "minecraft:water",
    "minecraft:wooden_door",
];

static PLACED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[test]
fn the_property_test_reaches_placements() {
    arbitrary_requests_never_place_where_they_must_not();
    let placed = PLACED.load(std::sync::atomic::Ordering::Relaxed);
    assert!(placed > 20, "{placed}");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn arbitrary_requests_never_place_where_they_must_not(
        x in -7i32..7, y in -62i32..-57, z in -7i32..7,
        face_raw in 0u8..9,
        pick in 0usize..16,
        cx in -0.015f32..1.015, cy in -0.015f32..1.015, cz in -0.015f32..1.015,
        hotbar in 0i32..10, hand_raw in 0u8..12,
        held in proptest::option::of(proptest::sample::select(HELD.as_slice())),
        other in proptest::option::of(proptest::sample::select(HELD.as_slice())),
        lie in 0u8..8,
        yaw in -720.0f32..720.0,
        sneaking: bool, creative: bool,
        ex in -3.0f32..4.0, ez in -3.0f32..4.0,
        scenery in proptest::collection::vec((-4i32..5, -60i32..-57, -4i32..5, proptest::sample::select(SCENERY.as_slice())), 0..12),
        bodies in proptest::collection::vec((-3.0f32..4.0, -61.0f32..-57.0, -3.0f32..4.0), 0..3),
    ) {
        let face = match face_raw {
            0..=5 => face_raw,
            6 | 7 => 1,
            _ => 6,
        };
        let clicked = scenery
            .get(pick)
            .map_or(BlockPos::new(x, if y > GROUND { GROUND } else { y }, z), |&(bx, by, bz, _)| BlockPos::new(bx, by, bz));
        let mut grid = Grid::new();
        for (bx, by, bz, n) in scenery {
            grid.set(BlockPos::new(bx, by, bz), n);
        }
        let claimed = if lie == 0 { other } else { held };
        let hand = hand_raw.saturating_sub(9);
        let held_name = held;
        let actor = Actor {
            eye: vec3(ex, GROUND as f32 + 2.62, ez),
            yaw,
            sneaking,
            creative,
            reach: 8.0,
            held: held_name.map(|n| Stack::new(item(n), 5)),
        };
        let boxes: Vec<Aabb> = bodies
            .iter()
            .map(|&(bx, by, bz)| Aabb::new(vec3(bx - 0.3, by, bz - 0.3), vec3(bx + 0.3, by + 1.8, bz + 0.3)))
            .collect();
        let req = Request {
            clicked,
            face,
            click: vec3(cx, cy, cz),
            hotbar_slot: hotbar,
            hand,
            held_network_id: claimed.map_or(0, net),
        };
        let d = decide_in(&grid, &boxes, &actor, &req);
        if let Decision::Place(plan) = &d {
            let s = setup();
            let held = actor.held.ok_or_else(|| TestCaseError::fail("placed without an item"))?;
            prop_assert_eq!(plan.item, held.item);
            prop_assert!(s.table.get(held.item).is_some());
            prop_assert_eq!(plan.consume, !creative);
            prop_assert!(face < 6 && hand == 0 && (0..9).contains(&hotbar));
            prop_assert_eq!(claimed, held_name);
            let clicked = grid.block(req.clicked).ok_or_else(|| TestCaseError::fail("unloaded"))?;
            prop_assert!(clicked != s.states.air());
            let side = Face::from_wire(face).and_then(|f| f.offset(req.clicked));
            let main = plan.main().ok_or_else(|| TestCaseError::fail("empty plan"))?;
            prop_assert!(main.0 == req.clicked || Some(main.0) == side, "{:?}", plan);
            prop_assert!(plan.blocks.len() <= MAX_PLACED);
            for &(pos, id) in &plan.blocks {
                if id == s.states.air() {
                    continue;
                }
                prop_assert!(within_reach(actor.eye, pos, actor.reach));
                let name = &*s.states.state(id).map_or("".into(), |st| st.name.clone());
                let soft = name.ends_with("torch");
                if !soft {
                    let full = Aabb::block(pos);
                    let slab = name.ends_with("_slab");
                    for b in &boxes {
                        if !slab {
                            prop_assert!(!b.intersects(&full), "{} inside a player", name);
                        }
                    }
                }
            }
        }
        PLACED.fetch_add(usize::from(matches!(d, Decision::Place(_))), std::sync::atomic::Ordering::Relaxed);
        if let Decision::Interact { pos, .. } = d {
            prop_assert_eq!(pos, req.clicked);
        }
    }
}
