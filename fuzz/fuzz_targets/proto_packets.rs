#![no_main]

use lesslands_proto::Writer;
use lesslands_proto::packets::{ClientPacket, ServerPacket};
use libfuzzer_sys::fuzz_target;

fn reencode(encode: impl Fn(&mut Writer) -> bool) -> Vec<u8> {
    let mut w = Writer::new();
    assert!(encode(&mut w), "decoded packet failed to encode");
    w.into_inner()
}

fuzz_target!(|data: &[u8]| {
    if let Ok((_, packet)) = ClientPacket::decode(data) {
        let first = reencode(|w| packet.encode(w).is_ok());
        let again = ClientPacket::decode(&first).map(|(_, p)| reencode(|w| p.encode(w).is_ok()));
        assert_eq!(again.as_ref(), Ok(&first), "client packet is not stable");
    }
    if let Ok((_, packet)) = ServerPacket::decode(data) {
        let first = reencode(|w| packet.encode(w).is_ok());
        let again = ServerPacket::decode(&first).map(|(_, p)| reencode(|w| p.encode(w).is_ok()));
        assert_eq!(again.as_ref(), Ok(&first), "server packet is not stable");
    }
});
