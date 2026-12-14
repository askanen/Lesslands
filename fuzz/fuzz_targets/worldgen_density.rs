#![no_main]

use lesslands_worldgen::density::fuzz;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Err(problem) = fuzz::run_bytes(data) {
        panic!("{problem}");
    }
});
