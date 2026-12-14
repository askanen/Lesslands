#![no_main]

use std::sync::LazyLock;

use lesslands_storage::blocks::Blocks;
use lesslands_storage::chunk::decode_record;
use lesslands_storage::meta::WorldMeta;
use lesslands_storage::region::{
    DATA_START, ENTRIES, Entry, MemDisk, RegionFile, RegionPos, SECTOR, SLOT_BYTES, Table, Write,
    encode_slot,
};
use lesslands_world::block_states::BlockStates;
use libfuzzer_sys::fuzz_target;

static BLOCKS: LazyLock<Blocks> = LazyLock::new(|| {
    Blocks::new(&BlockStates::vanilla().expect("vanilla block states load"))
});

const REGION: RegionPos = RegionPos::new(-1, 2);

fn structured(data: &[u8]) -> Vec<u8> {
    let (head, body) = data.split_at(data.len().min(240));
    let mut table = Table::empty(u64::from(head.first().copied().unwrap_or(0)));
    for chunk in head.get(1..).unwrap_or_default().chunks_exact(7) {
        let &[slot_lo, slot_hi, sector, span, len_lo, len_hi, version] = chunk else {
            continue;
        };
        let slot = usize::from(u16::from_le_bytes([slot_lo, slot_hi])) % ENTRIES;
        let sector = DATA_START + u32::from(sector) % 64;
        let len = u32::from(u16::from_le_bytes([len_lo, len_hi])) + u32::from(span) * SECTOR as u32;
        if let Some(e) = table.entries.get_mut(slot) {
            *e = Entry {
                sector,
                len,
                version: u32::from(version),
            };
        }
    }
    let mut file = vec![0u8; usize::try_from(SLOT_BYTES).unwrap_or(0) * 2];
    let slot = encode_slot(REGION, &table);
    file[..slot.len()].copy_from_slice(&slot);
    file.extend_from_slice(body);
    file
}

fn exercise(bytes: Vec<u8>) {
    let Ok(mut file) = RegionFile::open(MemDisk::new(bytes), REGION) else {
        return;
    };
    let mut kept = Vec::new();
    for index in 0..ENTRIES {
        let pos = REGION.chunk(index).expect("index in range");
        if let Ok(Some(record)) = file.read(pos) {
            if let Ok(decoded) = decode_record(&record, pos, &BLOCKS) {
                assert_eq!(decoded.chunk.pos(), pos);
            }
            kept.push((pos, record));
        }
    }
    let target = REGION.chunk(5).expect("index in range");
    let fresh = vec![0x5Au8; 700];
    if file
        .commit(&[Write {
            pos: target,
            record: &fresh,
            version: 9,
        }])
        .is_err()
    {
        return;
    }
    let mut reopened =
        RegionFile::open(file.into_disk(), REGION).expect("a committed region opens");
    assert_eq!(
        reopened.read(target).expect("readable").as_deref(),
        Some(&fresh[..])
    );
    for (pos, record) in kept {
        if pos != target {
            assert_eq!(
                reopened.read(pos).expect("readable").as_deref(),
                Some(&record[..]),
                "a commit changed another record"
            );
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    match mode % 3 {
        0 => exercise(rest.to_vec()),
        1 => exercise(structured(rest)),
        _ => {
            if let Ok(meta) = WorldMeta::decode(rest) {
                assert_eq!(WorldMeta::decode(&meta.encode()).expect("re-decode"), meta);
            }
        }
    }
});
