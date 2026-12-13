#![no_main]

use lesslands_world::block_states::{BlockIdMode, BlockStates};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(states) = BlockStates::from_nbt(data) {
        assert!(!states.is_empty());
        let air = states.air();
        let hash = states
            .network_id(air, BlockIdMode::Hashes)
            .expect("air hash");
        assert_eq!(states.from_network_id(hash, BlockIdMode::Hashes), Some(air));
    }
});
