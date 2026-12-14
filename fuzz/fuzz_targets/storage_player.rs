#![no_main]

use lesslands_storage::player::{decode, encode};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((head, rest)) = data.split_first_chunk::<8>() else {
        return;
    };
    let xuid = u64::from_le_bytes(*head);
    let Ok(file) = decode(rest, xuid) else {
        return;
    };
    let bytes = encode(xuid, file.saved_at, &file.data).expect("decoded player data encodes");
    let again = decode(&bytes, xuid).expect("re-encoded player data decodes");
    assert_eq!(
        encode(xuid, again.saved_at, &again.data).expect("stable"),
        bytes,
        "player encoding is not stable"
    );
    assert_eq!(again.data.items, file.data.items);
    assert!(decode(&bytes, xuid.wrapping_add(1)).is_err());
});
