#![no_main]

use lesslands_proto::compression::{self, DEFAULT_LEVEL};
use libfuzzer_sys::fuzz_target;

const CAP: usize = 1 << 20;

fuzz_target!(|data: &[u8]| {
    let Some((&selector, input)) = data.split_first() else {
        return;
    };
    let cap = if selector & 1 == 0 { CAP } else { usize::from(selector) * 16 };
    if let Ok(body) = compression::decompress(input, cap) {
        assert!(body.len() <= cap);
        let again = compression::compress(&body, 1, DEFAULT_LEVEL);
        let round = compression::decompress(&again, cap).expect("round trip");
        assert_eq!(round.as_ref(), body.as_ref());
    }
});
