#![no_main]

use lesslands_net::nethernet::framing::{self, FramingLimits, MAX_FRAGMENTS, Reassembler};
use libfuzzer_sys::fuzz_target;

const MAX_MESSAGE: usize = 4096;

fuzz_target!(|data: &[u8]| {
    let Some((&config, mut input)) = data.split_first() else {
        return;
    };
    let Ok(limits) = FramingLimits::new(usize::from(config % 64) + 2, MAX_MESSAGE) else {
        return;
    };
    let mut reassembler = Reassembler::new(limits);
    while let Some((&len, rest)) = input.split_first() {
        let (frame, rest) = rest.split_at(usize::from(len).min(rest.len()));
        input = rest;
        let _ = framing::unreliable_payload(frame, &limits);
        match reassembler.push(frame) {
            Ok(Some(message)) => {
                assert!(!message.is_empty() && message.len() <= MAX_MESSAGE);
                assert!(reassembler.is_idle());
                round_trip(&message, &limits);
            }
            Ok(None) => {
                assert!(!reassembler.is_idle());
                assert!(reassembler.buffered() <= MAX_MESSAGE);
            }
            Err(_) => assert!(reassembler.is_idle()),
        }
    }
});

fn round_trip(message: &[u8], limits: &FramingLimits) {
    let Ok(fragments) = framing::fragments(message, limits) else {
        return;
    };
    assert!(fragments.len() <= MAX_FRAGMENTS);
    let mut reassembler = Reassembler::new(*limits);
    let mut out = None;
    for fragment in fragments {
        assert!(out.is_none());
        let frame = fragment.to_frame();
        assert!(frame.len() <= limits.max_frame());
        match reassembler.push(&frame) {
            Ok(done) => out = done.map(|m| m.into_owned()),
            Err(e) => panic!("own fragments rejected: {e}"),
        }
    }
    assert_eq!(out.as_deref(), Some(message));
}
