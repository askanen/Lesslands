#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::sync::LazyLock;

use lesslands_proto::Packet;
use lesslands_proto::io::{Reader, Writer};
use lesslands_proto::packets::LevelChunk;
use lesslands_proto::packets::common::{ChunkPos as WireChunkPos, Vec2, Vec3};
use lesslands_proto::packets::player_auth_input::{INPUT_FLAG_COUNT, InputFlag};
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::block_states::{BlockIdMode, BlockStates, StateId};
use lesslands_world::chunk::{BiomeId, Chunk, SECTION_COUNT, SubChunk};
use lesslands_world::storage::{LocalPos, PalettedStorage};
use proptest::prelude::*;
use proptest::test_runner::Config;

use crate::chunk_encode::{
    ChunkEncoding, ChunkMode, decode_biomes, decode_level_chunk, decode_sub_chunk, level_chunk,
    sub_chunk_entry,
};
use crate::movement::constants::MAX_AXIS_VELOCITY;
use crate::movement::testkit::{TestWorld, base_input};
use crate::movement::world::intersects_any;
use crate::movement::{Aabb, Body, Controls, Fluid, FluidKind, Shape, StepOutcome, step};

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

static STATES: LazyLock<BlockStates> = LazyLock::new(|| BlockStates::vanilla().unwrap());

fn finite_f32() -> impl Strategy<Value = f32> {
    any::<u32>().prop_map(|bits| {
        let v = f32::from_bits(bits);
        if v.is_finite() { v } else { 0.0 }
    })
}

fn any_f32() -> impl Strategy<Value = f32> {
    prop_oneof![
        3 => any::<u32>().prop_map(f32::from_bits),
        3 => -2.0f32..2.0,
        1 => Just(f32::NAN),
        1 => Just(f32::INFINITY),
        1 => Just(f32::NEG_INFINITY),
        1 => Just(f32::MAX),
        1 => Just(f32::MIN_POSITIVE),
    ]
}

fn ids() -> impl Strategy<Value = BlockIdMode> {
    prop::sample::select(vec![BlockIdMode::Hashes, BlockIdMode::Sequential])
}

#[derive(Debug, Clone)]
struct ChunkSpec {
    x: i32,
    z: i32,
    blocks: Vec<(usize, u8, u8, u8, u32)>,
    liquids: Vec<(usize, u8, u8, u8, u32)>,
    biomes: Vec<(usize, u8, u8, u8, u16)>,
    base_biome: u16,
}

fn chunk_spec() -> impl Strategy<Value = ChunkSpec> {
    let cell = (0..SECTION_COUNT, 0u8..16, 0u8..16, 0u8..16);
    (
        any::<i32>(),
        any::<i32>(),
        prop::collection::vec(
            cell.clone().prop_flat_map(|c| (Just(c), any::<u32>())),
            0..48,
        ),
        prop::collection::vec(
            cell.clone().prop_flat_map(|c| (Just(c), any::<u32>())),
            0..6,
        ),
        prop::collection::vec(cell.prop_flat_map(|c| (Just(c), any::<u16>())), 0..24),
        any::<u16>(),
    )
        .prop_map(|(x, z, blocks, liquids, biomes, base_biome)| ChunkSpec {
            x,
            z,
            blocks: blocks
                .into_iter()
                .map(|((s, a, b, c), v)| (s, a, b, c, v))
                .collect(),
            liquids: liquids
                .into_iter()
                .map(|((s, a, b, c), v)| (s, a, b, c, v))
                .collect(),
            biomes: biomes
                .into_iter()
                .map(|((s, a, b, c), v)| (s, a, b, c, v))
                .collect(),
            base_biome,
        })
}

fn state(raw: u32) -> StateId {
    STATES
        .from_network_id(raw % STATES.len() as u32, BlockIdMode::Sequential)
        .unwrap()
}

fn build_chunk(spec: &ChunkSpec) -> Chunk {
    let air = STATES.air();
    let mut chunk = Chunk::new(ChunkPos::new(spec.x, spec.z), air, BiomeId(spec.base_biome));
    for &(section, x, y, z, raw) in &spec.blocks {
        let wy = lesslands_world::chunk::MIN_Y + (section as i32) * 16 + i32::from(y);
        chunk.set_block(x, wy, z, state(raw)).unwrap();
    }
    for &(section, x, y, z, raw) in &spec.liquids {
        let id = state(raw);
        if id == air {
            continue;
        }
        let sub: &mut SubChunk = chunk.section_mut(section).unwrap();
        let liquid = sub
            .liquid
            .get_or_insert_with(|| PalettedStorage::uniform(air));
        liquid.set(LocalPos::new(x, y, z), id);
    }
    for &(section, x, y, z, biome) in &spec.biomes {
        let wy = lesslands_world::chunk::MIN_Y + (section as i32) * 16 + i32::from(y);
        chunk.set_biome(x, wy, z, BiomeId(biome)).unwrap();
    }
    chunk
}

fn wire(packet: &LevelChunk) -> LevelChunk {
    let mut w = Writer::new();
    packet.encode(&mut w).unwrap();
    let bytes = w.into_inner();
    let mut r = Reader::new(&bytes);
    let again = LevelChunk::decode(&mut r).unwrap();
    assert_eq!(r.remaining(), 0);
    again
}

fn chunk_is_sound(chunk: &Chunk) -> bool {
    chunk.sections().len() == SECTION_COUNT
        && chunk.biomes().len() == SECTION_COUNT
        && chunk.sections().iter().all(|s| {
            s.blocks.palette().len() <= s.blocks.bits().capacity()
                && s.blocks
                    .palette()
                    .iter()
                    .all(|id| (id.get() as usize) < STATES.len())
                && s.liquid.as_ref().is_none_or(|l| {
                    l.palette().len() <= l.bits().capacity()
                        && l.palette()
                            .iter()
                            .all(|id| (id.get() as usize) < STATES.len())
                })
        })
}

fn level(
    sub_chunk_count: u32,
    limit: Option<i32>,
    dimension: i32,
    cache: bool,
    payload: Vec<u8>,
) -> LevelChunk {
    LevelChunk {
        position: WireChunkPos { x: 0, z: 0 },
        dimension,
        sub_chunk_count,
        sub_chunk_limit: limit,
        cache_enabled: cache,
        blob_hashes: Vec::new(),
        raw_payload: payload,
        client_biome_update: false,
    }
}

proptest! {
    #![proptest_config(config(24))]

    #[test]
    fn level_chunks_round_trip(spec in chunk_spec(), ids in ids()) {
        let chunk = build_chunk(&spec);
        let packet = level_chunk(&chunk, &STATES, ChunkEncoding { ids, mode: ChunkMode::Full }).unwrap();
        prop_assert_eq!(packet.sub_chunk_count as usize, chunk.filled_sections());
        let again = wire(&packet);
        prop_assert_eq!(&again, &packet);
        let (decoded, rest) = decode_level_chunk(&again, &STATES, ids).unwrap();
        prop_assert!(rest.is_empty());
        prop_assert_eq!(&decoded, &chunk);
        let reencoded = level_chunk(&decoded, &STATES, ChunkEncoding { ids, mode: ChunkMode::Full }).unwrap();
        prop_assert_eq!(reencoded, packet);
    }

    #[test]
    fn sub_chunk_request_mode_keeps_only_the_biomes(spec in chunk_spec(), ids in ids()) {
        let chunk = build_chunk(&spec);
        let packet = level_chunk(&chunk, &STATES, ChunkEncoding { ids, mode: ChunkMode::SubChunkRequests }).unwrap();
        prop_assert_eq!(packet.sub_chunk_count, 0);
        prop_assert_eq!(packet.sub_chunk_limit, Some(chunk.filled_sections() as i32));
        let again = wire(&packet);
        let (decoded, rest) = decode_level_chunk(&again, &STATES, ids).unwrap();
        prop_assert!(rest.is_empty());
        prop_assert_eq!(decoded.biomes(), chunk.biomes());
        prop_assert_eq!(decoded.filled_sections(), 0);
    }

    #[test]
    fn sub_chunk_entries_decode_back_to_their_section(
        spec in chunk_spec(),
        ids in ids(),
        index in -6i8..22,
    ) {
        let chunk = build_chunk(&spec);
        let entry = sub_chunk_entry(&chunk, index, &STATES, ids).unwrap();
        if let Some(payload) = entry.payload {
            let mut r = Reader::new(&payload);
            let (got, sub) = decode_sub_chunk(&mut r, &STATES, ids).unwrap();
            prop_assert_eq!(r.remaining(), 0);
            prop_assert_eq!(got, index);
            let section = lesslands_world::chunk::section_from_index(index).unwrap();
            prop_assert_eq!(Some(&sub), chunk.section(section));
        }
    }

    #[test]
    fn mutated_level_chunks_never_panic_and_decode_soundly(
        spec in chunk_spec(),
        ids in ids(),
        flips in prop::collection::vec((any::<usize>(), any::<u8>()), 0..6),
        cut in any::<usize>(),
        count in prop_oneof![Just(None), (0u32..40).prop_map(Some)],
    ) {
        let chunk = build_chunk(&spec);
        let packet = level_chunk(&chunk, &STATES, ChunkEncoding { ids, mode: ChunkMode::Full }).unwrap();
        let mut payload = packet.raw_payload.clone();
        for (at, mask) in flips {
            if !payload.is_empty() {
                let len = payload.len();
                payload[at % len] ^= mask;
            }
        }
        if cut.is_multiple_of(2) {
            payload.truncate((cut / 2) % (payload.len() + 1));
        }
        let mutated = LevelChunk {
            sub_chunk_count: count.unwrap_or(packet.sub_chunk_count),
            raw_payload: payload,
            ..packet
        };
        if let Ok((decoded, rest)) = decode_level_chunk(&mutated, &STATES, ids) {
            prop_assert!(rest.len() <= mutated.raw_payload.len());
            prop_assert!(chunk_is_sound(&decoded));
            let again = level_chunk(&decoded, &STATES, ChunkEncoding { ids, mode: ChunkMode::Full });
            prop_assert!(again.is_ok());
        }
    }
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn level_chunk_decode_of_arbitrary_payloads_is_sound(
        count in prop_oneof![0u32..30, any::<u32>()],
        limit in proptest::option::of(any::<i32>()),
        dimension in prop_oneof![Just(0), any::<i32>()],
        cache in any::<bool>(),
        payload in prop::collection::vec(any::<u8>(), 0..400),
        ids in ids(),
    ) {
        let packet = level(count, limit, dimension, cache, payload);
        if let Ok((chunk, rest)) = decode_level_chunk(&packet, &STATES, ids) {
            prop_assert!(chunk_is_sound(&chunk));
            prop_assert!(rest.len() <= packet.raw_payload.len());
            prop_assert_eq!(dimension, 0);
            prop_assert!(!cache);
        }
    }

    #[test]
    fn level_chunk_decode_of_structured_garbage_never_panics(
        header in prop::collection::vec(prop_oneof![Just(9u8), 0u8..4, Just(1u8), Just(0xFC), any::<u8>()], 0..16),
        tail in prop::collection::vec(any::<u8>(), 0..300),
        count in 0u32..26,
        ids in ids(),
    ) {
        let mut payload = header;
        payload.extend(tail);
        let packet = level(count, None, 0, false, payload);
        if let Ok((chunk, _)) = decode_level_chunk(&packet, &STATES, ids) {
            prop_assert!(chunk_is_sound(&chunk));
        }
    }

    #[test]
    fn sub_chunk_decode_of_arbitrary_bytes_is_sound(
        data in prop::collection::vec(any::<u8>(), 0..300),
        prefix in any::<bool>(),
        ids in ids(),
    ) {
        let mut bytes = data;
        if prefix && bytes.len() > 2 {
            bytes[0] = 9;
            bytes[1] %= 3;
            bytes[2] = (bytes[2] % 24).wrapping_sub(4);
        }
        let mut r = Reader::new(&bytes);
        if let Ok((index, sub)) = decode_sub_chunk(&mut r, &STATES, ids) {
            prop_assert!((-4..=19).contains(&index));
            prop_assert!(sub.blocks.palette().len() <= sub.blocks.bits().capacity());
            prop_assert!(r.remaining() <= bytes.len());
        }
    }

    #[test]
    fn biome_decode_of_arbitrary_bytes_is_sound(data in prop::collection::vec(any::<u8>(), 0..300)) {
        let mut r = Reader::new(&data);
        if let Ok(biomes) = decode_biomes(&mut r) {
            prop_assert_eq!(biomes.len(), SECTION_COUNT);
            prop_assert!(biomes.iter().all(|s| s.palette().len() <= s.bits().capacity()));
        }
    }
}

fn shape() -> impl Strategy<Value = Shape> {
    prop_oneof![
        Just(Shape::Empty),
        Just(Shape::Full),
        Just(TestWorld::slab()),
    ]
}

fn fluid() -> impl Strategy<Value = Fluid> {
    (any::<bool>(), 0u8..16).prop_map(|(lava, depth)| {
        Fluid::new(
            if lava {
                FluidKind::Lava
            } else {
                FluidKind::Water
            },
            depth,
        )
    })
}

fn test_world() -> impl Strategy<Value = TestWorld> {
    (
        -3i32..8,
        prop_oneof![Just(256i32), 0i32..40],
        prop::collection::vec((-6i32..6, -3i32..8, -6i32..6, shape()), 0..60),
        prop::collection::vec((-6i32..6, -3i32..8, -6i32..6, fluid()), 0..60),
        prop::collection::vec((-6i32..6, -3i32..8, -6i32..6), 0..12),
    )
        .prop_map(|(floor_top, loaded, blocks, fluids, climbables)| {
            let mut world = TestWorld::flat();
            world.floor_top = floor_top;
            world.loaded = loaded;
            for (x, y, z, shape) in blocks {
                world.set(x, y, z, shape);
            }
            for (x, y, z, f) in fluids {
                world.set_fluid(x, y, z, f);
            }
            for (x, y, z) in climbables {
                world.set_climbable(x, y, z);
            }
            world
        })
}

fn controls() -> impl Strategy<Value = Controls> {
    (
        (any_f32(), any_f32(), any_f32(), any_f32()),
        prop::array::uniform8(any::<bool>()),
        prop::array::uniform8(any::<bool>()),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(|((mx, my, yaw, pitch), f, g, jh, jump_start)| Controls {
            raw_move: Vec2 { x: mx, y: my },
            yaw,
            pitch,
            sprint_start: f[0],
            sprint_stop: f[1],
            sneak_start: f[2],
            sneak_stop: f[3],
            sneak_down: f[4],
            descend: f[5],
            jump_start: f[6] || jump_start,
            jump_held: f[7] || jh,
            swim_start: g[0],
            swim_stop: g[1],
            crawl_start: g[2],
            crawl_stop: g[3],
            want_down: g[4],
            want_down_slow: g[5],
            ascend: g[6],
            auto_jump_in_water: g[7],
        })
}

fn start_position() -> impl Strategy<Value = Vec3> {
    prop_oneof![
        3 => (-8.0f32..8.0, -4.0f32..12.0, -8.0f32..8.0).prop_map(|(x, y, z)| Vec3 { x, y, z }),
        1 => (-30_000_000.0f32..30_000_000.0, -2000.0f32..2000.0, -30_000_000.0f32..30_000_000.0)
            .prop_map(|(x, y, z)| Vec3 { x, y, z }),
    ]
}

fn body() -> impl Strategy<Value = Body> {
    (
        start_position(),
        (finite_f32(), finite_f32(), finite_f32()),
        prop::array::uniform8(any::<bool>()),
        any::<u8>(),
    )
        .prop_map(|(feet, (vx, vy, vz), flags, jump_delay)| {
            let mut b = Body::at_feet(feet);
            b.velocity = Vec3 {
                x: vx,
                y: vy,
                z: vz,
            };
            b.on_ground = flags[0];
            b.sneaking = flags[1];
            b.sprinting = flags[2];
            b.horizontal_collision = flags[3];
            b.vertical_collision = flags[4];
            b.swimming = flags[5];
            b.crawling = flags[6];
            b.in_water = flags[7];
            b.swim_grace = jump_delay % 16;
            b.swim_amount = f32::from(jump_delay % 11) / 10.0;
            b.jump_delay = jump_delay;
            b.fit_height();
            b
        })
}

fn finite_body(b: &Body) -> bool {
    let v = [
        b.bounds.min.x,
        b.bounds.min.y,
        b.bounds.min.z,
        b.bounds.max.x,
        b.bounds.max.y,
        b.bounds.max.z,
        b.velocity.x,
        b.velocity.y,
        b.velocity.z,
    ];
    v.iter().all(|f| f.is_finite())
}

fn tolerance(at: f32) -> f32 {
    0.01 + at.abs() * 4.0 * f32::EPSILON
}

fn within_cap(world: &TestWorld, before: &Body, after: &Body) -> bool {
    let embedded = intersects_any(world, &before.bounds) != Some(false);
    let slack = if embedded { 1.0 } else { 0.0 };
    let (a, b) = (before.feet(), after.feet());
    let ok = |from: f32, to: f32| {
        (to - from).abs() <= MAX_AXIS_VELOCITY + slack + tolerance(from.abs().max(to.abs()))
    };
    ok(a.x, b.x) && ok(a.y, b.y) && ok(a.z, b.z)
}

fn input_flags_strategy() -> impl Strategy<Value = Vec<i32>> {
    prop::collection::vec(0..INPUT_FLAG_COUNT as i32, 0..24)
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn stepping_with_arbitrary_inputs_stays_finite_and_within_the_speed_cap(
        body in body(),
        steps in prop::collection::vec(controls(), 1..10),
        world in test_world(),
    ) {
        let mut current = body;
        for controls in &steps {
            let before = current;
            let outcome = step(&mut current, controls, &world);
            prop_assert!(finite_body(&current), "{current:?} after {outcome:?}");
            prop_assert!(current.velocity.x.abs() <= MAX_AXIS_VELOCITY + 1.0);
            prop_assert!(current.velocity.z.abs() <= MAX_AXIS_VELOCITY + 1.0);
            prop_assert!(current.velocity.y.abs() <= MAX_AXIS_VELOCITY + 1.0);
            match outcome {
                StepOutcome::Moved => prop_assert!(
                    within_cap(&world, &before, &current),
                    "{before:?} -> {current:?}"
                ),
                StepOutcome::Frozen => {
                    prop_assert_eq!(current.bounds, before.bounds);
                    prop_assert_eq!(current.velocity, Vec3::default());
                }
            }
            let height = current.bounds.max.y - current.bounds.min.y;
            prop_assert!(height > 0.5 && height < 2.0);
            prop_assert!((height - current.pose_height()).abs() < 1e-3);
            prop_assert!((0.0..=1.0).contains(&current.swim_amount));
        }
    }

    #[test]
    fn stepping_is_deterministic(
        body in body(),
        steps in prop::collection::vec(controls(), 1..6),
        world in test_world(),
    ) {
        let (mut a, mut b) = (body, body);
        for controls in &steps {
            let oa = step(&mut a, controls, &world);
            let ob = step(&mut b, controls, &world);
            prop_assert_eq!(oa, ob);
            prop_assert_eq!(a, b);
        }
    }

    #[test]
    fn a_body_in_an_unloaded_world_freezes_in_place(
        feet in start_position(),
        controls in controls(),
        vel in (finite_f32(), finite_f32(), finite_f32()),
    ) {
        let mut world = TestWorld::flat();
        world.loaded = -1;
        let mut b = Body::at_feet(feet);
        b.velocity = Vec3 { x: vel.0, y: vel.1, z: vel.2 };
        let before = b;
        prop_assert_eq!(step(&mut b, &controls, &world), StepOutcome::Frozen);
        prop_assert_eq!(b.bounds, before.bounds);
        prop_assert_eq!(b.velocity, Vec3::default());
    }

    #[test]
    fn controls_from_any_input_are_finite_and_mirror_the_flags(
        raw in (any_f32(), any_f32()),
        yaw in any_f32(),
        flags in input_flags_strategy(),
        pos in start_position(),
    ) {
        let mut input = base_input(pos, 1);
        input.raw_move_vector = Vec2 { x: raw.0, y: raw.1 };
        input.yaw = yaw;
        for f in &flags {
            input.input_flags.insert(InputFlag::from_raw(*f).unwrap());
        }
        let c = Controls::from_input(&input);
        prop_assert!(c.raw_move.x.is_finite() && c.raw_move.y.is_finite() && c.yaw.is_finite());
        prop_assert_eq!(c.sprint_start, input.input_flags.contains(InputFlag::StartSprinting));
        prop_assert_eq!(c.sneak_stop, input.input_flags.contains(InputFlag::StopSneaking));
        prop_assert_eq!(c.jump_start, input.input_flags.contains(InputFlag::StartJumping));
        let mut b = Body::at_feet(pos);
        let mut world = TestWorld::flat();
        world.loaded = 100_000_000;
        let before = b;
        let outcome = step(&mut b, &c, &world);
        prop_assert!(finite_body(&b));
        if outcome == StepOutcome::Moved {
            prop_assert!(within_cap(&world, &before, &b));
        }
    }

    #[test]
    fn long_runs_never_leave_the_finite_range(
        body in body(),
        c in controls(),
        world in test_world(),
    ) {
        let mut b = body;
        for _ in 0..120 {
            let before = b;
            if step(&mut b, &c, &world) == StepOutcome::Moved {
                prop_assert!(within_cap(&world, &before, &b));
            }
            prop_assert!(finite_body(&b));
        }
    }

    #[test]
    fn aabb_helpers_never_panic(
        min in (finite_f32(), finite_f32(), finite_f32()),
        size in (0.0f32..4.0, 0.0f32..4.0, 0.0f32..4.0),
        d in (finite_f32(), finite_f32(), finite_f32()),
        block in (-100i32..100, -100i32..100, -100i32..100),
    ) {
        let lo = Vec3 { x: min.0, y: min.1, z: min.2 };
        let hi = Vec3 { x: min.0 + size.0, y: min.1 + size.1, z: min.2 + size.2 };
        let a = Aabb::new(lo, hi);
        let delta = Vec3 { x: d.0, y: d.1, z: d.2 };
        let b = Aabb::block(BlockPos::new(block.0, block.1, block.2));
        let _ = (a.offset(delta), a.stretch(delta), a.shrink_horizontal(0.025));
        let _ = (a.is_degenerate(), a.intersects(&b));
        let clipped = crate::movement::aabb::clip(&b, &a, delta);
        let _ = clipped;
    }
}

mod inventory_requests {
    use super::*;
    use lesslands_proto::packets::inventory::{FullContainerName, container};
    use lesslands_proto::packets::stack_request::{SlotRef, StackAction, StackRequest, status};
    use lesslands_world::{ItemTable, Stack, Vanilla};

    use crate::inventory::{Context, Inventory, Place};

    static ITEMS: LazyLock<ItemTable> = LazyLock::new(|| {
        ItemTable::new(
            &Vanilla::load().unwrap().items,
            &BlockStates::vanilla().unwrap(),
        )
        .unwrap()
    });

    const NAMES: [&str; 6] = [
        "minecraft:dirt",
        "minecraft:stone",
        "minecraft:wooden_pickaxe",
        "minecraft:bucket",
        "minecraft:iron_helmet",
        "minecraft:shield",
    ];

    const CONTAINERS: [(u8, u8); 8] = [
        (container::HOTBAR, 9),
        (container::INVENTORY, 36),
        (container::COMBINED_HOTBAR_AND_INVENTORY, 36),
        (container::ARMOR, 4),
        (container::OFFHAND, 2),
        (container::CURSOR, 1),
        (container::CRAFTING_INPUT, 32),
        (container::CREATED_OUTPUT, 1),
    ];

    #[derive(Debug, Clone)]
    struct RawSlot {
        container: u8,
        slot: u8,
        id: u8,
        noise: i32,
    }

    fn raw_slot() -> impl Strategy<Value = RawSlot> {
        (any::<u8>(), any::<u8>(), any::<u8>(), any::<i32>()).prop_map(
            |(container, slot, id, noise)| RawSlot {
                container,
                slot,
                id,
                noise,
            },
        )
    }

    #[derive(Debug, Clone)]
    enum RawAction {
        Take(u8, RawSlot, RawSlot),
        Place(u8, RawSlot, RawSlot),
        Swap(RawSlot, RawSlot),
        Drop(u8, RawSlot),
        Destroy(u8, RawSlot),
        Mine(i32, RawSlot),
        Craft,
    }

    fn raw_action() -> impl Strategy<Value = RawAction> {
        prop_oneof![
            4 => (0u8..70, raw_slot(), raw_slot()).prop_map(|(c, a, b)| RawAction::Take(c, a, b)),
            3 => (0u8..70, raw_slot(), raw_slot()).prop_map(|(c, a, b)| RawAction::Place(c, a, b)),
            3 => (raw_slot(), raw_slot()).prop_map(|(a, b)| RawAction::Swap(a, b)),
            2 => (0u8..70, raw_slot()).prop_map(|(c, a)| RawAction::Drop(c, a)),
            1 => (0u8..70, raw_slot()).prop_map(|(c, a)| RawAction::Destroy(c, a)),
            1 => (any::<i32>(), raw_slot()).prop_map(|(h, a)| RawAction::Mine(h, a)),
            1 => Just(RawAction::Craft),
        ]
    }

    fn filled(inv: &Inventory) -> Vec<u8> {
        (0..36u8)
            .filter(|&i| inv.get(Place::Main(i)).is_some())
            .collect()
    }

    fn resolve(inv: &Inventory, raw: &RawSlot, recent: &[i32]) -> SlotRef {
        let full = filled(inv);
        if raw.container.is_multiple_of(3) && !full.is_empty() {
            let slot = full[usize::from(raw.slot) % full.len()];
            let actual = inv.get(Place::Main(slot)).map_or(0, |s| s.net_id);
            return SlotRef {
                container: FullContainerName::of(container::COMBINED_HOTBAR_AND_INVENTORY),
                slot,
                stack_network_id: if raw.id.is_multiple_of(16) {
                    raw.noise
                } else {
                    actual
                },
            };
        }
        let (container_id, size) = CONTAINERS[usize::from(raw.container) % CONTAINERS.len()];
        let slot = if raw.slot.is_multiple_of(16) {
            raw.slot
        } else {
            raw.slot % size
        };
        let place = match container_id {
            container::HOTBAR | container::INVENTORY | container::COMBINED_HOTBAR_AND_INVENTORY => {
                Some(Place::Main(slot))
            }
            container::ARMOR => Some(Place::Armor(slot)),
            container::OFFHAND => Some(Place::Offhand),
            container::CURSOR => Some(Place::Cursor),
            _ => None,
        };
        let actual = place.and_then(|p| inv.get(p)).map_or(0, |s| s.net_id);
        let stack_network_id = match raw.id % 8 {
            0..=4 => actual,
            5 => recent
                .get(usize::from(raw.id) % recent.len().max(1))
                .copied()
                .unwrap_or(-1),
            6 => 0,
            _ => raw.noise,
        };
        SlotRef {
            container: FullContainerName::of(container_id),
            slot,
            stack_network_id,
        }
    }

    fn amount(inv: &Inventory, source: &SlotRef, raw: u8) -> u8 {
        let held = match source.container.container_id {
            container::HOTBAR | container::INVENTORY | container::COMBINED_HOTBAR_AND_INVENTORY => {
                inv.get(Place::Main(source.slot))
            }
            container::CURSOR => inv.get(Place::Cursor),
            _ => None,
        };
        match held {
            Some(s) if !raw.is_multiple_of(5) => 1 + raw % s.stack.count,
            _ => raw,
        }
    }

    fn action(inv: &Inventory, raw: &RawAction, recent: &[i32]) -> StackAction {
        let r = |s: &RawSlot| resolve(inv, s, recent);
        match raw {
            RawAction::Take(count, a, b) => {
                let source = r(a);
                StackAction::Take {
                    count: amount(inv, &source, *count),
                    source,
                    destination: r(b),
                }
            }
            RawAction::Place(count, a, b) => {
                let source = r(a);
                StackAction::Place {
                    count: amount(inv, &source, *count),
                    source,
                    destination: r(b),
                }
            }
            RawAction::Swap(a, b) => StackAction::Swap {
                source: r(a),
                destination: r(b),
            },
            RawAction::Drop(count, a) => {
                let source = r(a);
                StackAction::Drop {
                    count: amount(inv, &source, *count),
                    source,
                    randomly: false,
                }
            }
            RawAction::Destroy(count, a) => {
                let source = r(a);
                StackAction::Destroy {
                    count: amount(inv, &source, *count),
                    source,
                }
            }
            RawAction::Mine(hotbar, a) => StackAction::MineBlock {
                hotbar_slot: hotbar % 12,
                predicted_durability: 0,
                stack_network_id: r(a).stack_network_id,
            },
            RawAction::Craft => StackAction::CraftRecipe {
                recipe_network_id: 1,
                crafts: 1,
            },
        }
    }

    fn check_shape(inv: &Inventory) -> Result<(), TestCaseError> {
        let mut ids = std::collections::HashSet::new();
        for place in Inventory::places() {
            if let Some(slot) = inv.get(place) {
                let def = ITEMS.get(slot.stack.item).unwrap();
                prop_assert!(slot.stack.count >= 1);
                prop_assert!(slot.stack.count <= def.max_stack);
                prop_assert!(slot.net_id > 0);
                prop_assert!(ids.insert(slot.net_id));
                if let Place::Armor(i) = place {
                    prop_assert_eq!(def.armor.map(|a| a.index()), Some(usize::from(i)));
                }
                if place == Place::Offhand {
                    prop_assert_eq!(&*def.name, "minecraft:shield");
                }
            }
        }
        Ok(())
    }

    proptest! {
        #![proptest_config(config(256))]

        #[test]
        fn requests_never_create_or_lose_items(
            fill in prop::collection::vec((0u8..36, 0usize..NAMES.len(), 1u8..=64), 0..20),
            creative in any::<bool>(),
            requests in prop::collection::vec(
                (prop::collection::vec(raw_action(), 1..3), 0u16..3),
                1..30,
            ),
        ) {
            let mut inv = Inventory::new();
            for (slot, name, count) in fill {
                let id = ITEMS.by_name(NAMES[name]).unwrap();
                let count = count.min(ITEMS.max_stack(id));
                inv.set(Place::Main(slot), Some(Stack::new(id, count)));
            }
            check_shape(&inv)?;
            let mut recent: Vec<i32> = Vec::new();
            for (n, (raws, drop_room)) in requests.into_iter().enumerate() {
                let request_id = -1 - 2 * n as i32;
                let actions = raws.iter().map(|a| action(&inv, a, &recent)).collect();
                let request = StackRequest {
                    request_id,
                    actions,
                    filter_strings: Vec::new(),
                    filter_cause: 0,
                };
                let before = inv.clone();
                let total = inv.total();
                let ctx = Context { creative, tick: n as u64, drop_room };
                let out = inv.handle(&ITEMS, &request, ctx);
                let dropped: u64 = out.drops.iter().map(|s| u64::from(s.count)).sum();
                prop_assert!(out.drops.len() <= usize::from(drop_room));
                prop_assert_eq!(out.response.request_id, request_id);
                match out.problem {
                    Some(_) => {
                        prop_assert_eq!(out.response.status, status::ERROR);
                        prop_assert_eq!(&inv, &before);
                        prop_assert!(out.drops.is_empty());
                    }
                    None => {
                        prop_assert_eq!(out.response.status, status::OK);
                        if creative {
                            prop_assert!(inv.total() + dropped <= total);
                        } else {
                            prop_assert_eq!(inv.total() + dropped, total);
                        }
                        recent.push(request_id);
                    }
                }
                check_shape(&inv)?;
            }
        }
    }
}
