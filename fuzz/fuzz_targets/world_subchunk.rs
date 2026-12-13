#![no_main]

use std::sync::LazyLock;

use lesslands_proto::{Reader, Writer};
use lesslands_sim::chunk_encode::{decode_sub_chunk, encode_sub_chunk};
use lesslands_world::block_states::{BlockIdMode, BlockStates};
use lesslands_world::storage::LocalPos;
use libfuzzer_sys::fuzz_target;

static STATES: LazyLock<BlockStates> =
    LazyLock::new(|| BlockStates::vanilla().expect("vanilla block states load"));

fuzz_target!(|data: &[u8]| {
    let states = &*STATES;
    for ids in [BlockIdMode::Hashes, BlockIdMode::Sequential] {
        let Ok((index, sub)) = decode_sub_chunk(&mut Reader::new(data), states, ids) else {
            continue;
        };
        let mut w = Writer::new();
        encode_sub_chunk(&mut w, &sub, index, states, ids).expect("decoded sub-chunk encodes");
        let first = w.into_inner();
        let (again_index, again) =
            decode_sub_chunk(&mut Reader::new(&first), states, ids).expect("re-decode");
        assert_eq!(again_index, index);
        for pos in LocalPos::all() {
            assert_eq!(again.blocks.get(pos), sub.blocks.get(pos));
        }
        let mut w = Writer::new();
        encode_sub_chunk(&mut w, &again, again_index, states, ids).expect("re-encode");
        assert_eq!(w.as_slice(), &first[..], "sub-chunk encoding is not stable");
    }
});
