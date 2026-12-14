#![no_main]

use std::sync::LazyLock;

use lesslands_storage::blocks::Blocks;
use lesslands_storage::chunk::{decode_payload, decode_record, encode_payload, encode_record};
use lesslands_types::ChunkPos;
use lesslands_world::block_states::BlockStates;
use libfuzzer_sys::fuzz_target;

static BLOCKS: LazyLock<Blocks> = LazyLock::new(|| {
    Blocks::new(&BlockStates::vanilla().expect("vanilla block states load"))
});

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let pos = ChunkPos::new(i32::from(mode >> 1) - 64, 3);
    let chunk = if mode & 1 == 0 {
        let Ok((chunk, _)) = decode_payload(rest, pos, &BLOCKS) else {
            return;
        };
        chunk
    } else {
        let Ok(decoded) = decode_record(rest, pos, &BLOCKS) else {
            return;
        };
        decoded.chunk
    };
    assert_eq!(chunk.pos(), pos);
    let payload = encode_payload(&chunk, &BLOCKS).expect("decoded chunk encodes");
    let (again, substituted) = decode_payload(&payload, pos, &BLOCKS).expect("re-decode");
    assert_eq!(substituted, 0);
    assert_eq!(again, chunk);
    let record = encode_record(&chunk, &BLOCKS, 4, 1).expect("record encodes");
    let decoded = decode_record(&record, pos, &BLOCKS).expect("record decodes");
    assert_eq!(decoded.chunk, chunk);
    assert_eq!(
        encode_payload(&again, &BLOCKS).expect("stable"),
        payload,
        "chunk encoding is not stable"
    );
});
