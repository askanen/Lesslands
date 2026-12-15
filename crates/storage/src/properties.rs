#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::collections::HashMap;
use std::sync::LazyLock;

use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::chunk::{MIN_Y, SECTION_COUNT};
use lesslands_world::storage::LocalPos;
use lesslands_world::{
    BiomeId, BlockEntity, BlockIdMode, BlockStates, Chunk, NamedStack, PalettedStorage, StateId,
};
use proptest::prelude::*;
use proptest::test_runner::Config;

use crate::blocks::Blocks;
use crate::chunk::{
    ChunkError, decode_payload, decode_record, encode_payload, encode_record, wrap_payload,
};
use crate::meta::WorldMeta;
use crate::region::{
    ENTRIES, Entry, MemDisk, RegionFile, RegionPos, SLOT_LEN, Table, Write, decode_slot,
    encode_slot,
};

static STATES: LazyLock<BlockStates> = LazyLock::new(|| BlockStates::vanilla().unwrap());
static BLOCKS: LazyLock<Blocks> = LazyLock::new(|| Blocks::new(&STATES));

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

fn state(n: u32) -> StateId {
    let len = u32::try_from(STATES.len()).unwrap();
    STATES
        .from_network_id(n % len, BlockIdMode::Sequential)
        .unwrap()
}

#[derive(Debug, Clone)]
struct Recipe {
    pos: (i32, i32),
    biome: u16,
    blocks: Vec<(u16, u8, u32)>,
    biomes: Vec<(u16, u8, u16)>,
    liquids: Vec<(u8, u16, u32)>,
    dense: Option<(u8, u32)>,
    entities: Vec<(u16, u8, u8, i64)>,
}

fn recipe() -> impl Strategy<Value = Recipe> {
    (
        prop_oneof![
            (any::<i32>(), any::<i32>()),
            (-4096i32..4096, -4096i32..4096)
        ],
        any::<u16>(),
        prop::collection::vec((any::<u16>(), any::<u8>(), any::<u32>()), 0..300),
        prop::collection::vec((any::<u16>(), any::<u8>(), 0u16..200), 0..40),
        prop::collection::vec((any::<u8>(), any::<u16>(), any::<u32>()), 0..20),
        prop::option::of((any::<u8>(), any::<u32>())),
        prop::collection::vec((any::<u16>(), any::<u8>(), 1u8..=64, any::<i64>()), 0..6),
    )
        .prop_map(
            |(pos, biome, blocks, biomes, liquids, dense, entities)| Recipe {
                pos,
                biome,
                blocks,
                biomes,
                liquids,
                dense,
                entities,
            },
        )
}

fn build(r: &Recipe) -> Chunk {
    let air = STATES.air();
    let mut chunk = Chunk::new(ChunkPos::new(r.pos.0, r.pos.1), air, BiomeId(r.biome));
    let height = SECTION_COUNT as u32 * 16;
    for &(local, y, n) in &r.blocks {
        let p = LocalPos::from_index(local);
        let y = MIN_Y + i32::try_from(u32::from(y) * 3 % height).unwrap();
        chunk.set_block(p.x(), y, p.z(), state(n)).unwrap();
    }
    for &(local, y, b) in &r.biomes {
        let p = LocalPos::from_index(local);
        let y = MIN_Y + i32::try_from(u32::from(y) * 3 % height).unwrap();
        chunk.set_biome(p.x(), y, p.z(), BiomeId(b)).unwrap();
    }
    for &(section, local, n) in &r.liquids {
        let s = usize::from(section) % SECTION_COUNT;
        let sub = chunk.section_mut(s).unwrap();
        let liquid = sub
            .liquid
            .get_or_insert_with(|| PalettedStorage::uniform(air));
        liquid.set(LocalPos::from_index(local), state(n));
    }
    if let Some((section, seed)) = r.dense {
        let s = usize::from(section) % SECTION_COUNT;
        let sub = chunk.section_mut(s).unwrap();
        for p in LocalPos::all() {
            let n = seed.wrapping_add(u32::from(p.index() as u16).wrapping_mul(2_654_435_761));
            sub.blocks.set(p, state(n % 5000));
        }
    }
    let height = SECTION_COUNT as u32 * 16;
    for &(local, y, count, value) in &r.entities {
        let p = LocalPos::from_index(local);
        let y = MIN_Y + i32::try_from(u32::from(y) * 3 % height).unwrap();
        let (Some(bx), Some(bz)) = (r.pos.0.checked_mul(16), r.pos.1.checked_mul(16)) else {
            continue;
        };
        let pos = BlockPos::new(bx + i32::from(p.x()), y, bz + i32::from(p.z()));
        let mut e = BlockEntity::new(pos, "minecraft:furnace");
        e.items.push((
            count % 3,
            NamedStack {
                name: "minecraft:coal".into(),
                count,
                damage: u16::from(count),
            },
        ));
        e.values.push(("burn".into(), value));
        chunk.set_block_entity(e).unwrap();
    }
    chunk
}

fn blob(max: usize) -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..max)
}

fn mutate(bytes: &[u8], flips: &[(usize, u8)], cut: Option<usize>) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for &(at, mask) in flips {
        if !out.is_empty() {
            let len = out.len();
            out[at % len] ^= mask;
        }
    }
    if let Some(cut) = cut {
        out.truncate(cut % (bytes.len() + 1));
    }
    out
}

proptest! {
    #![proptest_config(config(96))]

    #[test]
    fn storage_chunks_round_trip(r in recipe(), version in any::<u32>(), level in 0u8..=10) {
        let chunk = build(&r);
        let record = encode_record(&chunk, &BLOCKS, version, level).unwrap();
        let decoded = decode_record(&record, chunk.pos(), &BLOCKS).unwrap();
        prop_assert_eq!(&decoded.chunk, &chunk);
        prop_assert_eq!(decoded.generator_version, version);
        prop_assert_eq!(decoded.substituted, 0);
        let again = encode_record(&decoded.chunk, &BLOCKS, version, level).unwrap();
        prop_assert_eq!(again, record);
    }

    #[test]
    fn storage_damaged_records_never_decode_to_another_chunk(
        r in recipe(),
        flips in prop::collection::vec((any::<usize>(), 1u8..=255), 1..4),
        cut in prop::option::of(any::<usize>()),
    ) {
        let chunk = build(&r);
        let record = encode_record(&chunk, &BLOCKS, 7, 1).unwrap();
        let bad = mutate(&record, &flips, cut);
        if bad != record {
            match decode_record(&bad, chunk.pos(), &BLOCKS) {
                Err(_) => {}
                Ok(d) => prop_assert_eq!(d.chunk, chunk),
            }
        }
    }

    #[test]
    fn storage_damaged_payloads_are_bounded(
        r in recipe(),
        flips in prop::collection::vec((any::<usize>(), any::<u8>()), 0..6),
        cut in prop::option::of(any::<usize>()),
    ) {
        let chunk = build(&r);
        let payload = encode_payload(&chunk, &BLOCKS).unwrap();
        let bad = mutate(&payload, &flips, cut);
        if let Ok((decoded, _)) = decode_payload(&bad, chunk.pos(), &BLOCKS) {
            let again = encode_payload(&decoded, &BLOCKS).unwrap();
            let (twice, substituted) = decode_payload(&again, chunk.pos(), &BLOCKS).unwrap();
            prop_assert_eq!(substituted, 0);
            prop_assert_eq!(twice, decoded);
        }
    }

    #[test]
    fn storage_arbitrary_bytes_never_panic(data in blob(4096), x in any::<i32>(), z in any::<i32>()) {
        let pos = ChunkPos::new(x, z);
        let _ = decode_record(&data, pos, &BLOCKS);
        if let Ok((chunk, _)) = decode_payload(&data, pos, &BLOCKS) {
            prop_assert_eq!(chunk.sections().len(), SECTION_COUNT);
        }
        let wrapped = wrap_payload(pos, 1, &data, 1).unwrap();
        prop_assert!(decode_record(&wrapped, pos, &BLOCKS).is_err());
        let _ = WorldMeta::decode(&data);
        let _ = decode_slot(&data, RegionPos::new(x, z));
    }

    #[test]
    fn storage_region_tables_round_trip(
        generation in any::<u64>(),
        entries in prop::collection::vec((0usize..ENTRIES, 1u32..2000, any::<u32>()), 0..50),
        flips in prop::collection::vec((any::<usize>(), 1u8..=255), 0..3),
    ) {
        let region = RegionPos::new(3, -9);
        let mut table = Table::empty(generation);
        let mut sector = crate::region::DATA_START;
        for (slot, len, version) in entries {
            let e = Entry { sector, len: len.max(32), version };
            sector = e.end();
            table.entries[slot] = e;
        }
        let bytes = encode_slot(region, &table);
        prop_assert_eq!(bytes.len(), SLOT_LEN);
        let decoded = decode_slot(&bytes, region);
        prop_assert_eq!(decoded.as_ref().ok(), Some(&table));
        let bad = mutate(&bytes, &flips, None);
        if bad != bytes {
            prop_assert!(decode_slot(&bad, region).is_err());
        }
    }

    #[test]
    fn storage_meta_round_trips(
        seed in any::<i64>(),
        version in any::<u32>(),
        spawn in (any::<i32>(), any::<i32>(), any::<i32>()),
        settings in "[a-z0-9:*,_ ]{0,200}",
    ) {
        let meta = WorldMeta {
            seed,
            generator: "flat".into(),
            generator_settings: settings,
            generator_version: version,
            spawn: BlockPos::new(spawn.0, spawn.1, spawn.2),
        };
        prop_assert_eq!(WorldMeta::decode(&meta.encode()).unwrap(), meta);
    }
}

#[derive(Debug, Clone)]
enum Op {
    Commit(Vec<(u16, u16, u8)>),
    Crash(Vec<(u16, u16, u8)>, usize, usize),
    Reopen,
}

fn op() -> impl Strategy<Value = Op> {
    let batch = prop::collection::vec((0u16..64, 32u16..3000, any::<u8>()), 1..6);
    prop_oneof![
        3 => batch.clone().prop_map(Op::Commit),
        2 => (batch, 0usize..8, 0usize..14_000).prop_map(|(b, at, torn)| Op::Crash(b, at, torn)),
        1 => Just(Op::Reopen),
    ]
}

fn payload(slot: u16, len: u16, fill: u8) -> Vec<u8> {
    let mut v = vec![fill; usize::from(len)];
    v[..2].copy_from_slice(&slot.to_le_bytes());
    v
}

proptest! {
    #![proptest_config(config(128))]

    #[test]
    fn storage_region_crashes_keep_one_committed_state(ops in prop::collection::vec(op(), 1..25)) {
        let region = RegionPos::new(-2, 5);
        let chunk = |slot: u16| region.chunk(usize::from(slot)).unwrap();
        let mut file = RegionFile::create(MemDisk::default(), region).unwrap();
        let mut model: HashMap<u16, Vec<u8>> = HashMap::new();
        for op in ops {
            match op {
                Op::Commit(batch) => {
                    let records: Vec<(u16, Vec<u8>)> =
                        batch.iter().map(|&(s, l, f)| (s, payload(s, l, f))).collect();
                    let writes: Vec<Write<'_>> = records
                        .iter()
                        .map(|(s, r)| Write { pos: chunk(*s), record: r, version: u32::from(*s) })
                        .collect();
                    file.commit(&writes).unwrap();
                    for (s, r) in records {
                        model.insert(s, r);
                    }
                }
                Op::Crash(batch, at, torn) => {
                    let records: Vec<(u16, Vec<u8>)> =
                        batch.iter().map(|&(s, l, f)| (s, payload(s, l, f))).collect();
                    let mut disk = file.into_disk();
                    disk.writes = 0;
                    disk.crash_at_write = Some(at);
                    disk.torn = torn;
                    let mut crashing = RegionFile::open(disk, region).unwrap();
                    let writes: Vec<Write<'_>> = records
                        .iter()
                        .map(|(s, r)| Write { pos: chunk(*s), record: r, version: u32::from(*s) })
                        .collect();
                    let result = crashing.commit(&writes);
                    let mut disk = crashing.into_disk();
                    disk.crash_at_write = None;
                    file = RegionFile::open(disk, region).unwrap();
                    let mut after = model.clone();
                    for (s, r) in records {
                        after.insert(s, r);
                    }
                    let mut seen = HashMap::new();
                    for s in 0..64u16 {
                        if let Some(r) = file.read(chunk(s)).unwrap() {
                            seen.insert(s, r);
                        }
                    }
                    if result.is_ok() {
                        prop_assert_eq!(&seen, &after);
                    } else {
                        prop_assert!(seen == model || seen == after, "a crash mixed two states");
                    }
                    model = seen;
                }
                Op::Reopen => {
                    file = RegionFile::open(file.into_disk(), region).unwrap();
                }
            }
            for (s, r) in &model {
                let read = file.read(chunk(*s)).unwrap();
                prop_assert_eq!(read.as_ref(), Some(r));
                prop_assert_eq!(file.entry(chunk(*s)).map(|e| e.version), Some(u32::from(*s)));
            }
        }
    }
}

#[test]
fn storage_unknown_states_are_reported() {
    let chunk = build(&Recipe {
        pos: (0, 0),
        biome: 1,
        blocks: vec![(5, 70, 3)],
        biomes: Vec::new(),
        liquids: Vec::new(),
        dense: None,
        entities: vec![(5, 30, 2, 77)],
    });
    let payload = encode_payload(&chunk, &BLOCKS).unwrap();
    let target = BLOCKS.key(state(3)).unwrap().to_vec();
    let mut renamed = target.clone();
    let name_len = usize::from(u16::from_le_bytes([renamed[0], renamed[1]]));
    renamed[2 + name_len - 1] ^= 0x20;
    let at = payload
        .windows(target.len())
        .position(|w| w == target.as_slice())
        .unwrap();
    let mut changed = payload.clone();
    changed[at..at + target.len()].copy_from_slice(&renamed);
    let (decoded, substituted) = decode_payload(&changed, chunk.pos(), &BLOCKS).unwrap();
    assert_eq!(substituted, 1);
    assert_ne!(decoded, chunk);
    assert!(matches!(
        decode_payload(&[], chunk.pos(), &BLOCKS),
        Err(ChunkError::Truncated(_))
    ));
}
