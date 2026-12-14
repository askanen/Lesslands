#![no_main]

use lesslands_world::nbt::{self, Encoding};
use lesslands_world::vanilla;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&selector, body)) = data.split_first() else {
        return;
    };
    let encoding = match selector % 3 {
        0 => Encoding::BigEndian,
        1 => Encoding::LittleEndian,
        _ => Encoding::NetworkLittleEndian,
    };
    if let Ok((name, tag)) = nbt::read(body, encoding) {
        let again = nbt::write(&name, &tag, encoding).expect("a parsed tree encodes");
        let (_, reparsed) = nbt::read(&again, encoding).expect("an encoded tree parses");
        assert_eq!(
            nbt::write(&name, &reparsed, encoding).expect("encodes twice"),
            again
        );
    }
    match selector / 3 % 5 {
        0 => drop(vanilla::items(body)),
        1 => drop(vanilla::voxel_shapes(body)),
        2 => drop(vanilla::data_driven_blocks(body)),
        3 => {
            if let Ok(bytes) = vanilla::actor_identifiers(body) {
                nbt::read(&bytes, Encoding::NetworkLittleEndian).expect("network nbt");
            }
        }
        _ => drop(vanilla::biomes(body)),
    }
});
