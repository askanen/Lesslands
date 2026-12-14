#![no_main]

use std::sync::LazyLock;

use lesslands_world::{BlockStates, FlatGenerator};
use lesslands_worldgen::check;
use libfuzzer_sys::fuzz_target;

static STATES: LazyLock<BlockStates> =
    LazyLock::new(|| BlockStates::vanilla().expect("vanilla block states"));

static FLAT: LazyLock<FlatGenerator> =
    LazyLock::new(|| FlatGenerator::vanilla(&STATES).expect("flat generator"));

static SPILL: LazyLock<check::Spill> =
    LazyLock::new(|| check::Spill::new(&STATES).expect("staged test generator"));

fuzz_target!(|data: &[u8]| {
    let result = match data.split_first() {
        Some((mode, rest)) if mode & 1 == 1 => check::run_bytes(&*SPILL, rest),
        _ => check::run_bytes(&*FLAT, data),
    };
    if let Err(problem) = result {
        panic!("{problem}");
    }
});
