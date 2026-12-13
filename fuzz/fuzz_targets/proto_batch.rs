#![no_main]

use lesslands_proto::Reader;
use lesslands_proto::batch::{self, BatchLimits};
use lesslands_proto::packet::Header;
use libfuzzer_sys::fuzz_target;

const LIMITS: BatchLimits = BatchLimits {
    max_packets: 512,
    max_packet_len: 1 << 20,
};

fuzz_target!(|data: &[u8]| {
    if let Ok(packets) = batch::split(data, LIMITS) {
        for p in packets {
            let mut r = Reader::new(p);
            if Header::decode(&mut r).is_ok() {
                let _ = r.string(1024);
                let _ = r.list_len(1024, 1);
                let _ = r.var_i64();
            }
        }
    }
});
