#![no_main]

use std::sync::LazyLock;

use lesslands_world::{BlockStates, FlatGenerator};
use lesslands_worldgen::check;
use libfuzzer_sys::fuzz_target;

static FLAT: LazyLock<FlatGenerator> = LazyLock::new(|| {
    let states = BlockStates::vanilla().expect("vanilla block states");
    FlatGenerator::vanilla(&states).expect("flat generator")
});

fuzz_target!(|data: &[u8]| {
    if let Err(problem) = check::run_bytes(&*FLAT, data) {
        panic!("{problem}");
    }
});
