#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::collections::{BTreeMap, HashMap};

use lesslands_types::ChunkPos;
use proptest::prelude::*;
use proptest::test_runner::Config;

use crate::block_states::{
    BlockIdMode, BlockState, BlockStates, BlockStatesError, MAX_PROPERTIES, MAX_STATES,
    MAX_STRING_LEN, PropertyValue, StateId, VANILLA_BLOCK_STATES, network_hash, parse_block_states,
};
use crate::chunk::{
    BiomeId, Chunk, ChunkError, MAX_SECTION, MAX_Y, MIN_SECTION, MIN_Y, SECTION_COUNT,
    section_from_index, section_index, section_of,
};
use crate::nbt::{self, Encoding, TAG_END, Tag};
use crate::storage::{Bits, LocalPos, PalettedStorage, VOLUME};
use crate::vanilla::{
    self, BIOME_DEFINITIONS, DATA_DRIVEN_BLOCKS, ENTITY_IDENTIFIERS, VANILLA_ITEMS, VOXEL_SHAPES,
};

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

fn blob(max: usize) -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..max)
}

fn flips() -> impl Strategy<Value = Vec<(usize, u8)>> {
    prop::collection::vec((any::<usize>(), any::<u8>()), 0..6)
}

fn mutate(bytes: &[u8], flips: &[(usize, u8)], cut: usize) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for &(at, mask) in flips {
        if !out.is_empty() {
            let len = out.len();
            out[at % len] ^= mask;
        }
    }
    if cut.is_multiple_of(3) {
        out.truncate((cut / 3) % (bytes.len() + 1));
    }
    out
}

fn bits() -> impl Strategy<Value = Bits> {
    prop::sample::select(vec![
        Bits::B0,
        Bits::B1,
        Bits::B2,
        Bits::B3,
        Bits::B4,
        Bits::B5,
        Bits::B6,
        Bits::B8,
        Bits::B16,
    ])
}

fn ops(values: u32, max_ops: usize) -> impl Strategy<Value = Vec<(u16, u32)>> {
    prop::collection::vec((0u16..VOLUME as u16, 0..values), 0..max_ops)
}

fn build(ops: &[(u16, u32)]) -> (PalettedStorage<u32>, Vec<u32>) {
    let mut storage = PalettedStorage::uniform(0u32);
    let mut model = vec![0u32; VOLUME];
    for &(index, value) in ops {
        storage.set(LocalPos::from_index(index), value);
        model[usize::from(index)] = value;
    }
    (storage, model)
}

fn matches_model(storage: &PalettedStorage<u32>, model: &[u32]) -> bool {
    LocalPos::all().all(|pos| storage.get(pos) == model[pos.index()])
}

fn invariants_hold(storage: &PalettedStorage<u32>) -> bool {
    storage.words().len() == storage.bits().word_count()
        && !storage.palette().is_empty()
        && storage.palette().len() <= storage.bits().capacity()
        && {
            let palette: std::collections::HashSet<u32> =
                storage.palette().iter().copied().collect();
            LocalPos::all().all(|pos| palette.contains(&storage.get(pos)))
        }
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn local_positions_round_trip(x in any::<u8>(), y in any::<u8>(), z in any::<u8>(), index in any::<u16>()) {
        let pos = LocalPos::new(x, y, z);
        prop_assert_eq!((pos.x(), pos.y(), pos.z()), (x & 15, y & 15, z & 15));
        prop_assert!(pos.index() < VOLUME);
        prop_assert_eq!(LocalPos::from_index(index).index(), usize::from(index) & 0x0FFF);
        let again = LocalPos::from_index(pos.index() as u16);
        prop_assert_eq!(again, pos);
    }

    #[test]
    fn bit_widths_are_consistent(raw in any::<u8>(), len in 0usize..5000) {
        if let Some(b) = Bits::from_u8(raw) {
            prop_assert_eq!(b.get(), raw);
            let needed = if b == Bits::B0 { 0 } else { VOLUME };
            prop_assert!(b.per_word() * b.word_count() >= needed);
            prop_assert!(b.capacity() >= 1);
        }
        match Bits::for_palette_len(len) {
            Some(b) => {
                prop_assert!(b.capacity() >= len);
                for other in [Bits::B0, Bits::B1, Bits::B2, Bits::B3, Bits::B4, Bits::B5, Bits::B6, Bits::B8, Bits::B16] {
                    if other.capacity() >= len {
                        prop_assert!(other >= b);
                    }
                }
            }
            None => prop_assert!(len > VOLUME),
        }
    }

    #[test]
    fn storage_matches_a_plain_array(ops in ops(40, 200)) {
        let (storage, model) = build(&ops);
        prop_assert!(matches_model(&storage, &model));
        prop_assert!(invariants_hold(&storage));
    }

    #[test]
    fn storage_compaction_keeps_every_value(ops in ops(300, 400)) {
        let (mut storage, model) = build(&ops);
        storage.compact();
        prop_assert!(matches_model(&storage, &model));
        prop_assert!(invariants_hold(&storage));
        let mut used: Vec<u32> = model.clone();
        used.sort_unstable();
        used.dedup();
        prop_assert_eq!(storage.palette().len(), used.len());
        prop_assert_eq!(storage.bits(), Bits::for_palette_len(used.len()).unwrap());
    }

    #[test]
    fn storage_parts_round_trip(ops in ops(300, 300)) {
        let (storage, model) = build(&ops);
        let rebuilt = PalettedStorage::from_parts(
            storage.bits(),
            storage.words().to_vec(),
            storage.palette().to_vec(),
        )
        .unwrap();
        prop_assert_eq!(&rebuilt, &storage);
        prop_assert!(matches_model(&rebuilt, &model));
    }

    #[test]
    fn storage_fill_layer_sets_exactly_one_layer(y in 0u8..16, value in 0u32..50, ops in ops(20, 60)) {
        let (mut storage, mut model) = build(&ops);
        storage.fill_layer(y, value);
        for pos in LocalPos::all() {
            if pos.y() == y {
                model[pos.index()] = value;
            }
        }
        prop_assert!(matches_model(&storage, &model));
    }

    #[test]
    fn storage_from_arbitrary_parts_never_panics_and_is_sound(
        bits in bits(),
        words in prop::collection::vec(any::<u32>(), 0..2100),
        right_size in any::<bool>(),
        palette_len in 0usize..80,
        pick_capacity in any::<bool>(),
        seed in any::<u32>(),
    ) {
        let mut words = words;
        if right_size {
            words.resize(bits.word_count(), seed);
        }
        let len = if pick_capacity { bits.capacity().min(300) } else { palette_len };
        let palette: Vec<u32> = (0..len as u32).map(|i| i ^ seed).collect();
        if let Ok(mut storage) = PalettedStorage::from_parts(bits, words, palette) {
            prop_assert!(invariants_hold(&storage));
            let before = storage.get(LocalPos::new(1, 2, 3));
            storage.set(LocalPos::new(1, 2, 3), before.wrapping_add(1));
            prop_assert_eq!(storage.get(LocalPos::new(1, 2, 3)), before.wrapping_add(1));
        }
    }

    #[test]
    fn storage_refuses_inconsistent_parts(bits in bits(), extra in 1usize..4, palette_len in 1usize..8) {
        let words = vec![0u32; bits.word_count() + extra];
        let palette: Vec<u32> = (0..palette_len as u32).collect();
        prop_assert!(PalettedStorage::from_parts(bits, words, palette.clone()).is_err());
        prop_assert!(PalettedStorage::<u32>::from_parts(bits, vec![0; bits.word_count()], Vec::new()).is_err());
        if bits != Bits::B16 && bits.capacity() < 4096 {
            let too_many: Vec<u32> = (0..=bits.capacity() as u32).collect();
            prop_assert!(PalettedStorage::from_parts(bits, vec![0; bits.word_count()], too_many).is_err());
        }
    }
}

proptest! {
    #![proptest_config(config(4))]

    #[test]
    fn storage_survives_a_palette_larger_than_a_sub_chunk(
        order in Just((0u32..4110).collect::<Vec<_>>()).prop_shuffle(),
    ) {
        let mut storage = PalettedStorage::uniform(u32::MAX);
        let mut model = vec![u32::MAX; VOLUME];
        for (i, value) in order.iter().enumerate() {
            let index = i % VOLUME;
            storage.set(LocalPos::from_index(index as u16), *value);
            model[index] = *value;
        }
        prop_assert!(matches_model(&storage, &model));
        prop_assert!(invariants_hold(&storage));
    }
}

fn id_pool() -> impl Strategy<Value = u32> {
    0u32..64
}

proptest! {
    #![proptest_config(config(128))]

    #[test]
    fn section_arithmetic_is_consistent(y in -200i32..400, section in 0usize..40, index in any::<i8>()) {
        match section_of(y) {
            Some(s) => {
                prop_assert!((MIN_Y..=MAX_Y).contains(&y));
                prop_assert!(s < SECTION_COUNT);
                prop_assert_eq!(s as i32, (y - MIN_Y) / 16);
            }
            None => prop_assert!(!(MIN_Y..=MAX_Y).contains(&y)),
        }
        match section_index(section) {
            Some(i) => {
                prop_assert!(section < SECTION_COUNT);
                prop_assert!((MIN_SECTION..=MAX_SECTION).contains(&i));
                prop_assert_eq!(section_from_index(i), Some(section));
            }
            None => prop_assert!(section >= SECTION_COUNT),
        }
        match section_from_index(index) {
            Some(s) => {
                prop_assert!(s < SECTION_COUNT);
                prop_assert_eq!(section_index(s), Some(index));
            }
            None => prop_assert!(!(MIN_SECTION..=MAX_SECTION).contains(&index)),
        }
    }

    #[test]
    fn chunks_match_a_map_of_blocks(
        blocks in prop::collection::vec((0u8..16, -80i32..340, 0u8..16, id_pool()), 0..120),
        biomes in prop::collection::vec((0u8..16, -80i32..340, 0u8..16, 0u16..8), 0..40),
    ) {
        let mut chunk = Chunk::new(ChunkPos::new(3, -4), StateId(0), BiomeId(1));
        let mut model: HashMap<(u8, i32, u8), u32> = HashMap::new();
        for (x, y, z, id) in &blocks {
            let result = chunk.set_block(*x, *y, *z, StateId(*id));
            if (MIN_Y..=MAX_Y).contains(y) {
                prop_assert_eq!(result, Ok(()));
                model.insert((*x, *y, *z), *id);
            } else {
                prop_assert_eq!(result, Err(ChunkError::OutOfRange(*y)));
            }
        }
        let mut biome_model: HashMap<(u8, i32, u8), u16> = HashMap::new();
        for (x, y, z, id) in &biomes {
            let result = chunk.set_biome(*x, *y, *z, BiomeId(*id));
            prop_assert_eq!(result.is_ok(), (MIN_Y..=MAX_Y).contains(y));
            if result.is_ok() {
                biome_model.insert((*x, *y, *z), *id);
            }
        }
        for ((x, y, z), id) in &model {
            prop_assert_eq!(chunk.block(*x, *y, *z), Some(StateId(*id)));
        }
        prop_assert_eq!(chunk.block(0, MIN_Y - 1, 0), None);
        prop_assert_eq!(chunk.block(0, MAX_Y + 1, 0), None);
        for ((x, y, z), id) in &biome_model {
            prop_assert_eq!(chunk.biome(*x, *y, *z), Some(BiomeId(*id)));
        }
        let non_air = |id: &&u32| **id != 0;
        let filled = model
            .iter()
            .filter(|(_, id)| non_air(id))
            .map(|((_, y, _), _)| (*y - MIN_Y) as usize / 16 + 1)
            .max()
            .unwrap_or(0);
        prop_assert_eq!(chunk.filled_sections(), filled);
        for x in 0..16u8 {
            for z in 0..16u8 {
                let expected = model
                    .iter()
                    .filter(|((mx, _, mz), id)| *mx == x && *mz == z && non_air(id))
                    .map(|((_, y, _), _)| *y)
                    .max();
                prop_assert_eq!(chunk.highest_block(x, z), expected);
            }
        }
    }
}

fn property_value() -> impl Strategy<Value = PropertyValue> {
    prop_oneof![
        any::<u8>().prop_map(PropertyValue::Byte),
        any::<i16>().prop_map(PropertyValue::Short),
        any::<i32>().prop_map(PropertyValue::Int),
        "\\PC{0,20}".prop_map(|s| PropertyValue::String(s.into())),
    ]
}

fn block_state() -> impl Strategy<Value = BlockState> {
    (
        "[a-z_:]{1,24}",
        prop::collection::btree_map("[a-z_]{1,10}", property_value(), 0..5),
        any::<i32>(),
    )
        .prop_map(|(name, props, version)| BlockState {
            name: name.into(),
            properties: props.into_iter().map(|(k, v)| (k.into(), v)).collect(),
            version,
        })
}

fn push_var(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn push_zigzag(out: &mut Vec<u8>, v: i32) {
    push_var(out, ((v << 1) ^ (v >> 31)) as u32);
}

fn push_str(out: &mut Vec<u8>, s: &str) {
    push_var(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

fn encode_state(state: &BlockState, order: usize) -> Vec<u8> {
    let mut out = vec![10];
    push_str(&mut out, "");
    let mut fields: Vec<Vec<u8>> = Vec::new();
    let mut name = vec![8];
    push_str(&mut name, "name");
    push_str(&mut name, &state.name);
    fields.push(name);
    let mut states = vec![10];
    push_str(&mut states, "states");
    for (key, value) in &state.properties {
        match value {
            PropertyValue::Byte(v) => {
                states.push(1);
                push_str(&mut states, key);
                states.push(*v);
            }
            PropertyValue::Short(v) => {
                states.push(2);
                push_str(&mut states, key);
                states.extend_from_slice(&v.to_le_bytes());
            }
            PropertyValue::Int(v) => {
                states.push(3);
                push_str(&mut states, key);
                push_zigzag(&mut states, *v);
            }
            PropertyValue::String(v) => {
                states.push(8);
                push_str(&mut states, key);
                push_str(&mut states, v);
            }
        }
    }
    states.push(0);
    fields.push(states);
    let mut version = vec![3];
    push_str(&mut version, "version");
    push_zigzag(&mut version, state.version);
    fields.push(version);
    fields.rotate_left(order % 3);
    for field in fields {
        out.extend_from_slice(&field);
    }
    out.push(0);
    out
}

fn encode_all(states: &[BlockState], order: usize) -> Vec<u8> {
    states
        .iter()
        .enumerate()
        .flat_map(|(i, s)| encode_state(s, order + i))
        .collect()
}

fn sorted(mut states: Vec<BlockState>) -> Vec<BlockState> {
    for s in &mut states {
        s.properties
            .sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    }
    states
}

fn parsed_is_bounded(states: &[BlockState]) -> bool {
    states.len() <= MAX_STATES
        && states.iter().all(|s| {
            s.name.len() <= MAX_STRING_LEN
                && s.properties.len() <= MAX_PROPERTIES
                && s.properties.windows(2).all(|w| w[0].0 < w[1].0)
                && s.properties.iter().all(|(k, v)| {
                    k.len() <= MAX_STRING_LEN
                        && match v {
                            PropertyValue::String(v) => v.len() <= MAX_STRING_LEN,
                            _ => true,
                        }
                })
        })
}

fn catalogue() -> impl Strategy<Value = Vec<BlockState>> {
    prop::collection::vec(block_state(), 0..12).prop_map(|extra| {
        let mut seen: BTreeMap<(String, Vec<String>), BlockState> = BTreeMap::new();
        let air = BlockState {
            name: "minecraft:air".into(),
            properties: Vec::new(),
            version: 1,
        };
        for state in std::iter::once(air).chain(extra) {
            let key = (
                state.name.to_string(),
                state
                    .properties
                    .iter()
                    .map(|(k, v)| format!("{k}={v:?}"))
                    .collect(),
            );
            seen.entry(key).or_insert(state);
        }
        seen.into_values().collect()
    })
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn block_state_nbt_round_trip(
        states in prop::collection::vec(block_state(), 0..8),
        order in any::<usize>(),
    ) {
        let bytes = encode_all(&states, order);
        prop_assert_eq!(parse_block_states(&bytes), Ok(sorted(states)));
    }

    #[test]
    fn block_state_nbt_truncations_are_prefixes_or_errors(
        states in prop::collection::vec(block_state(), 1..5),
        cut in any::<usize>(),
    ) {
        let bytes = encode_all(&states, 0);
        let full = parse_block_states(&bytes).unwrap();
        let cut = cut % (bytes.len() + 1);
        if let Ok(partial) = parse_block_states(&bytes[..cut]) {
            prop_assert!(partial.len() <= full.len());
            prop_assert_eq!(&partial[..], &full[..partial.len()]);
        }
    }

    #[test]
    fn block_state_nbt_of_arbitrary_bytes_is_bounded(data in blob(200)) {
        if let Ok(states) = parse_block_states(&data) {
            prop_assert!(parsed_is_bounded(&states));
        }
        let _ = BlockStates::from_nbt(&data);
    }

    #[test]
    fn block_state_nbt_of_mutated_documents_is_bounded(
        states in prop::collection::vec(block_state(), 1..6),
        order in any::<usize>(),
        flips in flips(),
        cut in any::<usize>(),
    ) {
        let mutated = mutate(&encode_all(&states, order), &flips, cut);
        if let Ok(parsed) = parse_block_states(&mutated) {
            prop_assert!(parsed_is_bounded(&parsed));
        }
        let _ = BlockStates::from_nbt(&mutated);
    }

    #[test]
    fn block_state_nbt_refuses_oversized_pieces(
        key_len in 0usize..300,
        property_count in 0usize..40,
    ) {
        let long = BlockState {
            name: "a".repeat(key_len).into(),
            properties: Vec::new(),
            version: 0,
        };
        let parsed = parse_block_states(&encode_state(&long, 0));
        if key_len > MAX_STRING_LEN {
            prop_assert_eq!(parsed, Err(BlockStatesError::StringTooLong(key_len as u32)));
        } else {
            prop_assert!(parsed.is_ok());
        }
        let many = BlockState {
            name: "b".into(),
            properties: (0..property_count)
                .map(|i| (format!("k{i:02}").into(), PropertyValue::Byte(1)))
                .collect(),
            version: 0,
        };
        let parsed = parse_block_states(&encode_state(&many, 0));
        if property_count > MAX_PROPERTIES {
            prop_assert_eq!(parsed, Err(BlockStatesError::TooManyProperties));
        } else {
            prop_assert!(parsed.is_ok());
        }
    }

    #[test]
    fn block_state_nbt_refuses_duplicate_properties(
        key in "[a-z]{1,8}",
        a in any::<u8>(),
        b in any::<u8>(),
    ) {
        let mut bytes = vec![10];
        push_str(&mut bytes, "");
        bytes.push(8);
        push_str(&mut bytes, "name");
        push_str(&mut bytes, "x");
        bytes.push(10);
        push_str(&mut bytes, "states");
        for v in [a, b] {
            bytes.push(1);
            push_str(&mut bytes, &key);
            bytes.push(v);
        }
        bytes.push(0);
        bytes.push(3);
        push_str(&mut bytes, "version");
        push_zigzag(&mut bytes, 1);
        bytes.push(0);
        prop_assert_eq!(parse_block_states(&bytes), Err(BlockStatesError::DuplicateField));
    }

    #[test]
    fn catalogues_map_ids_and_hashes_both_ways(states in catalogue(), shuffle in any::<usize>()) {
        let mut shuffled = states.clone();
        let len = shuffled.len();
        shuffled.rotate_left(shuffle % len);
        let table = BlockStates::from_states(shuffled).unwrap();
        prop_assert_eq!(table.len(), states.len());
        let mut hashes = std::collections::HashSet::new();
        let mut scratch = Vec::new();
        for i in 0..table.len() as u32 {
            let id = StateId(i);
            let state = table.state(id).unwrap();
            for mode in [BlockIdMode::Hashes, BlockIdMode::Sequential] {
                let net = table.network_id(id, mode).unwrap();
                prop_assert_eq!(table.from_network_id(net, mode), Some(id));
            }
            let hash = table.network_id(id, BlockIdMode::Hashes).unwrap();
            prop_assert_eq!(hash, network_hash(state, &mut scratch));
            prop_assert!(hashes.insert(hash));
            let props: Vec<(&str, PropertyValue)> =
                state.properties.iter().map(|(k, v)| (&**k, v.clone())).collect();
            let found = table.find(&state.name, &props).unwrap();
            prop_assert_eq!(table.state(found), Some(state));
        }
        prop_assert!(table.state(StateId(table.len() as u32)).is_none());
        prop_assert_eq!(table.network_id(StateId(table.len() as u32), BlockIdMode::Sequential), None);
        prop_assert_eq!(table.from_network_id(table.len() as u32, BlockIdMode::Sequential), None);
        prop_assert_eq!(&*table.state(table.air()).unwrap().name, "minecraft:air");
    }

    #[test]
    fn catalogues_survive_the_nbt_round_trip(states in catalogue(), order in any::<usize>()) {
        let direct = BlockStates::from_states(sorted(states.clone())).unwrap();
        let through_nbt = BlockStates::from_nbt(&encode_all(&states, order)).unwrap();
        prop_assert_eq!(direct.len(), through_nbt.len());
        for i in 0..direct.len() as u32 {
            prop_assert_eq!(direct.state(StateId(i)), through_nbt.state(StateId(i)));
            prop_assert_eq!(
                direct.network_id(StateId(i), BlockIdMode::Hashes),
                through_nbt.network_id(StateId(i), BlockIdMode::Hashes)
            );
        }
    }

    #[test]
    fn catalogues_refuse_duplicates_and_a_missing_air(states in catalogue(), pick in any::<usize>()) {
        let mut doubled = states.clone();
        doubled.push(states[pick % states.len()].clone());
        prop_assert_eq!(
            BlockStates::from_states(doubled).map(drop),
            Err(BlockStatesError::DuplicateState)
        );
        let without_air: Vec<BlockState> =
            states.into_iter().filter(|s| &*s.name != "minecraft:air").collect();
        prop_assert_eq!(
            BlockStates::from_states(without_air).map(drop),
            Err(BlockStatesError::MissingAir)
        );
    }

    #[test]
    fn network_hash_ignores_property_order(state in block_state(), rotate in any::<usize>()) {
        let mut shuffled = state.clone();
        if !shuffled.properties.is_empty() {
            let len = shuffled.properties.len();
            shuffled.properties.rotate_left(rotate % len);
        }
        let mut scratch = Vec::new();
        let mut other = vec![1, 2, 3];
        prop_assert_eq!(network_hash(&state, &mut scratch), network_hash(&shuffled, &mut other));
    }
}

proptest! {
    #![proptest_config(config(64))]

    #[test]
    fn vanilla_data_prefixes_with_mutations_never_panic(
        len in 1usize..6000,
        flips in flips(),
    ) {
        let mut data = VANILLA_BLOCK_STATES[..len].to_vec();
        for (at, mask) in flips {
            let at = at % data.len();
            data[at] ^= mask;
        }
        if let Ok(states) = parse_block_states(&data) {
            prop_assert!(parsed_is_bounded(&states));
        }
    }
}

fn nbt_key() -> impl Strategy<Value = Box<str>> {
    "[a-z_:é]{0,12}".prop_map(Box::from)
}

fn nbt_scalar() -> impl Strategy<Value = Tag> {
    prop_oneof![
        any::<u8>().prop_map(Tag::Byte),
        any::<i16>().prop_map(Tag::Short),
        any::<i32>().prop_map(Tag::Int),
        any::<i64>().prop_map(Tag::Long),
        any::<u32>().prop_map(|b| Tag::Float(f32::from_bits(b))),
        any::<u64>().prop_map(|b| Tag::Double(f64::from_bits(b))),
        blob(24).prop_map(Tag::ByteArray),
        nbt_key().prop_map(Tag::String),
        prop::collection::vec(any::<i32>(), 0..6).prop_map(Tag::IntArray),
        prop::collection::vec(any::<i64>(), 0..6).prop_map(Tag::LongArray),
    ]
}

fn unique(entries: Vec<(Box<str>, Tag)>) -> Vec<(Box<str>, Tag)> {
    let mut seen = std::collections::HashSet::new();
    entries
        .into_iter()
        .filter(|(k, _)| seen.insert(k.clone()))
        .collect()
}

fn nbt_tree() -> impl Strategy<Value = Tag> {
    nbt_scalar().prop_recursive(5, 64, 6, |inner| {
        prop_oneof![
            prop::collection::vec((nbt_key(), inner.clone()), 0..6)
                .prop_map(|e| Tag::Compound(unique(e))),
            (inner, 0usize..5).prop_map(|(tag, n)| Tag::List(tag.id(), vec![tag; n])),
            Just(Tag::List(TAG_END, Vec::new())),
        ]
    })
}

fn nbt_root() -> impl Strategy<Value = Tag> {
    prop::collection::vec((nbt_key(), nbt_tree()), 0..6).prop_map(|e| Tag::Compound(unique(e)))
}

fn encoding() -> impl Strategy<Value = Encoding> {
    prop::sample::select(vec![
        Encoding::BigEndian,
        Encoding::LittleEndian,
        Encoding::NetworkLittleEndian,
    ])
}

fn same_bits(a: &Tag, b: &Tag) -> bool {
    match (a, b) {
        (Tag::Float(x), Tag::Float(y)) => x.to_bits() == y.to_bits(),
        (Tag::Double(x), Tag::Double(y)) => x.to_bits() == y.to_bits(),
        (Tag::List(t, xs), Tag::List(u, ys)) => {
            t == u && xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| same_bits(x, y))
        }
        (Tag::Compound(xs), Tag::Compound(ys)) => {
            xs.len() == ys.len()
                && xs
                    .iter()
                    .zip(ys)
                    .all(|((k, x), (l, y))| k == l && same_bits(x, y))
        }
        _ => a == b,
    }
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn nbt_trees_round_trip_in_every_encoding(root in nbt_root(), enc in encoding(), name in nbt_key()) {
        let bytes = nbt::write(&name, &root, enc).unwrap();
        let (back_name, back) = nbt::read(&bytes, enc).unwrap();
        prop_assert_eq!(&back_name, &name);
        prop_assert!(same_bits(&back, &root));
        prop_assert_eq!(nbt::write(&back_name, &back, enc).unwrap(), bytes);
    }

    #[test]
    fn mutated_nbt_never_panics_and_reencodes(
        root in nbt_root(),
        enc in encoding(),
        flips in flips(),
        cut in any::<usize>(),
    ) {
        let bytes = nbt::write("", &root, enc).unwrap();
        let data = mutate(&bytes, &flips, cut);
        if let Ok((name, tag)) = nbt::read(&data, enc) {
            let again = nbt::write(&name, &tag, enc).unwrap();
            let (_, reparsed) = nbt::read(&again, enc).unwrap();
            prop_assert!(same_bits(&reparsed, &tag));
        }
    }

    #[test]
    fn random_bytes_never_panic_the_nbt_reader(data in blob(256), enc in encoding()) {
        let _ = nbt::read(&data, enc);
    }
}

proptest! {
    #![proptest_config(config(64))]

    #[test]
    fn vanilla_files_with_mutations_never_panic(
        which in 0usize..5,
        flips in flips(),
        cut in any::<usize>(),
    ) {
        let source = [
            VANILLA_ITEMS,
            VOXEL_SHAPES,
            DATA_DRIVEN_BLOCKS,
            ENTITY_IDENTIFIERS,
            BIOME_DEFINITIONS,
        ][which];
        let data = mutate(source, &flips, cut);
        match which {
            0 => drop(vanilla::items(&data)),
            1 => drop(vanilla::voxel_shapes(&data)),
            2 => drop(vanilla::data_driven_blocks(&data)),
            3 => drop(vanilla::actor_identifiers(&data)),
            _ => drop(vanilla::biomes(&data)),
        }
    }
}
