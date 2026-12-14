#![forbid(unsafe_code)]

use lesslands_proto::Writer;
use lesslands_proto::packet::Packet;
use lesslands_proto::packets::ServerPacket;
use lesslands_server::game::packets::{self, SpawnData};
use lesslands_world::Vanilla;
use lesslands_world::nbt::{self, Encoding, Tag};
use serde_json::Value;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/differential/vanilla/vanilla.json"
);

fn oracle() -> Result<Value, Box<dyn std::error::Error>> {
    Ok(serde_json::from_str(&std::fs::read_to_string(PATH)?)?)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn canon(tag: &Tag) -> String {
    match tag {
        Tag::Byte(v) => format!("b{v}"),
        Tag::Short(v) => format!("s{v}"),
        Tag::Int(v) => format!("i{v}"),
        Tag::Long(v) => format!("l{v}"),
        Tag::Float(v) => format!("f{:08x}", v.to_bits()),
        Tag::Double(v) => format!("d{:016x}", v.to_bits()),
        Tag::ByteArray(v) => format!("B{}", hex(v)),
        Tag::String(v) => format!("t{}", hex(v.as_bytes())),
        Tag::List(_, items) => {
            let parts: Vec<String> = items.iter().map(canon).collect();
            format!("[{}]", parts.join(","))
        }
        Tag::Compound(entries) => {
            let mut sorted: Vec<&(Box<str>, Tag)> = entries.iter().collect();
            sorted.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
            let parts: Vec<String> = sorted
                .iter()
                .map(|(k, v)| format!("{}:{}", hex(k.as_bytes()), canon(v)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Tag::IntArray(v) => {
            let parts: Vec<String> = v.iter().map(i32::to_string).collect();
            format!("I[{}]", parts.join(","))
        }
        Tag::LongArray(v) => {
            let parts: Vec<String> = v.iter().map(i64::to_string).collect();
            format!("L[{}]", parts.join(","))
        }
    }
}

fn network_canon(bytes: &[u8]) -> Result<String, Box<dyn std::error::Error>> {
    let (name, tag) = nbt::read(bytes, Encoding::NetworkLittleEndian)?;
    assert!(name.is_empty());
    Ok(canon(&tag))
}

fn body<P: Packet>(packet: &P) -> Result<String, Box<dyn std::error::Error>> {
    let mut w = Writer::new();
    packet.encode(&mut w)?;
    Ok(hex(w.as_slice()))
}

fn spawn_data() -> Result<SpawnData, Box<dyn std::error::Error>> {
    Ok(SpawnData::new(&Vanilla::load()?)?)
}

#[test]
fn items_match_dragonfly() -> TestResult {
    let oracle = oracle()?;
    let expected = oracle["items"].as_array().ok_or("items")?;
    let data = spawn_data()?;
    let Some(ServerPacket::ItemRegistry(registry)) = data.after_start.first() else {
        return Err("ItemRegistry is not first after StartGame".into());
    };
    assert_eq!(registry.items.len(), expected.len());
    for (ours, theirs) in registry.items.iter().zip(expected) {
        assert_eq!(ours.name, theirs["name"].as_str().ok_or("name")?);
        assert_eq!(
            i64::from(ours.runtime_id),
            theirs["runtime_id"].as_i64().ok_or("runtime_id")?
        );
        assert_eq!(
            ours.component_based,
            theirs["component_based"]
                .as_bool()
                .ok_or("component_based")?
        );
        assert_eq!(
            i64::from(ours.version.to_raw()),
            theirs["version"].as_i64().ok_or("version")?
        );
        assert_eq!(
            network_canon(&ours.data)?,
            theirs["data"].as_str().ok_or("data")?,
            "{}",
            ours.name
        );
    }
    Ok(())
}

#[test]
fn data_driven_blocks_match_dragonfly() -> TestResult {
    let oracle = oracle()?;
    let expected = oracle["data_driven_blocks"]
        .as_array()
        .ok_or("data_driven_blocks")?;
    let data = spawn_data()?;
    assert_eq!(data.blocks.len(), expected.len());
    for (ours, theirs) in data.blocks.iter().zip(expected) {
        assert_eq!(ours.name, theirs["name"].as_str().ok_or("name")?);
        assert_eq!(
            network_canon(&ours.properties)?,
            theirs["components"].as_str().ok_or("components")?,
            "{}",
            ours.name
        );
    }
    Ok(())
}

#[test]
fn actor_identifiers_match_gophertunnel() -> TestResult {
    let oracle = oracle()?;
    let data = spawn_data()?;
    let Some(ServerPacket::AvailableActorIdentifiers(actors)) = data.after_start.get(1) else {
        return Err("AvailableActorIdentifiers is not second after StartGame".into());
    };
    assert_eq!(
        network_canon(&actors.serialised_identifiers)?,
        oracle["actor_identifiers"]
            .as_str()
            .ok_or("actor_identifiers")?
    );
    Ok(())
}

#[test]
fn voxel_shapes_body_matches_gophertunnel() -> TestResult {
    let oracle = oracle()?;
    let data = spawn_data()?;
    let Some(ServerPacket::VoxelShapes(shapes)) = data.before_start.get(1) else {
        return Err("VoxelShapes is not right before StartGame".into());
    };
    assert_eq!(
        body(shapes)?,
        oracle["voxel_shapes_body"]
            .as_str()
            .ok_or("voxel_shapes_body")?
    );
    Ok(())
}

#[test]
fn biome_list_body_matches_dragonfly() -> TestResult {
    let oracle = oracle()?;
    let data = spawn_data()?;
    let Some(ServerPacket::BiomeDefinitionList(list)) = data.after_start.get(2) else {
        return Err("BiomeDefinitionList is not third after StartGame".into());
    };
    assert_eq!(
        body(list)?,
        oracle["biome_list_body"]
            .as_str()
            .ok_or("biome_list_body")?
    );
    Ok(())
}

#[test]
fn jigsaw_data_is_four_empty_lists() -> TestResult {
    let data = packets::jigsaw_structure_data()?;
    let (_, root) = nbt::read(&data.structure_data, Encoding::NetworkLittleEndian)?;
    let names: Vec<&str> = root
        .entries()
        .ok_or("compound")?
        .iter()
        .map(|(k, v)| {
            assert_eq!(v, &Tag::List(nbt::TAG_COMPOUND, Vec::new()));
            &**k
        })
        .collect();
    assert_eq!(names, packets::JIGSAW_LISTS);
    Ok(())
}
