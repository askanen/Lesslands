#![forbid(unsafe_code)]

use std::sync::LazyLock;

use lesslands_proto::io::{Reader, Writer};
use lesslands_proto::packet::decode_body;
use lesslands_proto::packets::LevelChunk;
use lesslands_sim::chunk_encode::{
    ChunkEncoding, ChunkMode, decode_level_chunk, decode_sub_chunk, encode_sub_chunk, level_chunk,
};
use lesslands_types::ChunkPos;
use lesslands_world::block_states::{BlockIdMode, BlockStates, PropertyValue, StateId};
use lesslands_world::chunk::{BiomeId, Chunk, SECTION_COUNT, SubChunk};
use lesslands_world::storage::{LocalPos, PalettedStorage, VOLUME};
use serde_json::Value;

const DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/differential/chunks/"
);

const IDS: BlockIdMode = BlockIdMode::Sequential;

static STATES: LazyLock<BlockStates> =
    LazyLock::new(|| BlockStates::vanilla().expect("vanilla block states"));

fn load(name: &str) -> Value {
    let path = format!("{DIR}{name}.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn cases(v: &Value) -> &Vec<Value> {
    v["cases"].as_array().expect("cases")
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex digit"))
        .collect()
}

fn mix(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

struct Fill {
    seed: u64,
    sparse: bool,
    palette: Vec<u32>,
}

impl Fill {
    fn from(v: &Value) -> Self {
        Self {
            seed: v["seed"].as_u64().expect("seed"),
            sparse: v["mode"] == "sparse",
            palette: v["palette"]
                .as_array()
                .expect("palette")
                .iter()
                .map(|p| p.as_u64().expect("palette entry") as u32)
                .collect(),
        }
    }

    fn at(&self, i: usize) -> u32 {
        let h = mix(self.seed ^ i as u64);
        if self.sparse && !h.is_multiple_of(16) {
            return self.palette[0];
        }
        self.palette[((h >> 8) % self.palette.len() as u64) as usize]
    }
}

fn state(rid: u32) -> StateId {
    STATES
        .from_network_id(rid, IDS)
        .unwrap_or_else(|| panic!("runtime id {rid} unknown to us"))
}

fn rid(id: StateId) -> u32 {
    STATES.network_id(id, IDS).expect("network id")
}

fn layers(v: &Value) -> Vec<Fill> {
    v.as_array()
        .expect("layers")
        .iter()
        .map(Fill::from)
        .collect()
}

fn build_section(fills: &[Fill]) -> SubChunk {
    let air = STATES.air();
    let mut sub = SubChunk::empty(air);
    for (layer, fill) in fills.iter().enumerate() {
        for i in 0..VOLUME {
            let value = state(fill.at(i));
            let pos = LocalPos::from_index(i as u16);
            if layer == 0 {
                sub.blocks.set(pos, value);
            } else if let Some(liquid) = sub.liquid.as_mut() {
                liquid.set(pos, value);
            } else if value != air {
                let mut liquid = PalettedStorage::uniform(air);
                liquid.set(pos, value);
                sub.liquid = Some(liquid);
            }
        }
    }
    sub
}

#[track_caller]
fn assert_section(sub: &SubChunk, fills: &[Fill], what: &str) {
    let air = STATES.air();
    for i in 0..VOLUME {
        let pos = LocalPos::from_index(i as u16);
        let got = [
            sub.blocks.get(pos),
            sub.liquid.as_ref().map_or(air, |l| l.get(pos)),
        ];
        for (layer, fill) in fills.iter().enumerate() {
            assert_eq!(
                rid(got[layer]),
                fill.at(i),
                "{what}: layer {layer}, index {i}"
            );
        }
        for extra in got.iter().skip(fills.len()) {
            assert_eq!(*extra, air, "{what}: index {i}");
        }
    }
}

fn fnv1_64(data: &[u8], mut h: u64) -> u64 {
    for &b in data {
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        h ^= u64::from(b);
    }
    h
}

#[test]
fn runtime_ids_and_hashes_match_dragonfly() {
    let reg = load("registry");
    let count = reg["block_count"].as_u64().expect("count") as u32;
    assert_eq!(STATES.len(), count as usize);
    assert_eq!(rid(STATES.air()), reg["air"].as_u64().expect("air") as u32);
    let (mut hashes, mut names) = (0xcbf2_9ce4_8422_2325u64, 0xcbf2_9ce4_8422_2325u64);
    for r in 0..count {
        let id = state(r);
        let hash = STATES.network_id(id, BlockIdMode::Hashes).expect("hash");
        hashes = fnv1_64(&hash.to_le_bytes(), hashes);
        let mut name = STATES.state(id).expect("state").name.as_bytes().to_vec();
        name.push(0);
        names = fnv1_64(&name, names);
    }
    assert_eq!(hashes, reg["hash_digest"].as_u64().expect("digest"));
    assert_eq!(names, reg["name_digest"].as_u64().expect("digest"));
    let blocks = reg["blocks"].as_array().expect("blocks");
    assert!(blocks.len() > 100);
    for b in blocks {
        let r = b["runtime_id"].as_u64().expect("rid") as u32;
        let id = state(r);
        let ours = STATES.state(id).expect("state");
        assert_eq!(&*ours.name, b["name"].as_str().expect("name"), "rid {r}");
        assert_eq!(
            STATES.network_id(id, BlockIdMode::Hashes),
            Some(b["hash"].as_u64().expect("hash") as u32),
            "rid {r}"
        );
        let props = b["properties"].as_object().expect("properties");
        assert_eq!(ours.properties.len(), props.len(), "rid {r}");
        for (key, value) in &ours.properties {
            let theirs = &props[&**key];
            let same = match value {
                PropertyValue::Byte(v) => theirs["byte"].as_u64() == Some(u64::from(*v)),
                PropertyValue::Short(v) => theirs["short"].as_i64() == Some(i64::from(*v)),
                PropertyValue::Int(v) => theirs["int"].as_i64() == Some(i64::from(*v)),
                PropertyValue::String(v) => theirs["string"].as_str() == Some(&**v),
            };
            assert!(
                same,
                "rid {r} property {key}: ours {value:?}, theirs {theirs}"
            );
        }
    }
}

#[test]
fn sub_chunks_match_dragonfly() {
    let file = load("sub_chunks");
    let all = cases(&file);
    assert!(all.len() >= 40);
    let mut identical = 0;
    let mut shifted_layers = 0;
    for (n, c) in all.iter().enumerate() {
        let fills = layers(&c["layers"]);
        let index = c["index"].as_i64().expect("index") as i8;
        let mut payloads = vec![hex(c["payload"].as_str().expect("payload"))];
        if let Some(p) = c
            .get("compacted_payload")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
        {
            payloads.push(hex(p));
        }
        let air = rid(STATES.air());
        let kept: Vec<Fill> = fills
            .iter()
            .filter(|f| (0..VOLUME).any(|i| f.at(i) != air))
            .map(|f| Fill {
                seed: f.seed,
                sparse: f.sparse,
                palette: f.palette.clone(),
            })
            .collect();
        for (k, payload) in payloads.iter().enumerate() {
            let mut r = Reader::new(payload);
            let (got_index, sub) = decode_sub_chunk(&mut r, &STATES, IDS)
                .unwrap_or_else(|e| panic!("sub-chunk {n}: {e}"));
            assert_eq!(r.remaining(), 0, "sub-chunk {n}");
            assert_eq!(got_index, index, "sub-chunk {n}");
            let expected = if k == 0 { &fills } else { &kept };
            if k == 1 && kept.len() != fills.len() {
                shifted_layers += 1;
            }
            assert_section(&sub, expected, &format!("sub-chunk {n} payload {k}"));
        }
        let ours = build_section(&fills);
        let mut w = Writer::new();
        encode_sub_chunk(&mut w, &ours, index, &STATES, IDS).expect("encode");
        assert_eq!(
            w.into_inner(),
            payloads[0],
            "sub-chunk {n}: our encoding of the same contents"
        );
        identical += 1;
    }
    assert_eq!(identical, all.len());
    assert!(shifted_layers > 0);
}

struct Expected {
    pos: ChunkPos,
    sub_chunk_requests: bool,
    sections: Vec<(usize, Vec<Fill>)>,
    biomes: Vec<(usize, Fill)>,
    body: Vec<u8>,
    highest_filled: usize,
}

fn expected(c: &Value) -> Expected {
    Expected {
        pos: ChunkPos::new(
            c["x"].as_i64().expect("x") as i32,
            c["z"].as_i64().expect("z") as i32,
        ),
        sub_chunk_requests: c["mode"] == "sub_chunk_requests",
        sections: c["sections"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|s| {
                (
                    s["section"].as_u64().expect("section") as usize,
                    layers(&s["layers"]),
                )
            })
            .collect(),
        biomes: c["biomes"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|b| {
                (
                    b["section"].as_u64().expect("section") as usize,
                    Fill::from(&b["fill"]),
                )
            })
            .collect(),
        body: hex(c["level_chunk_body"].as_str().expect("body")),
        highest_filled: c["highest_filled"].as_u64().expect("highest") as usize,
    }
}

fn biome_at(e: &Expected, section: usize, i: usize) -> u16 {
    e.biomes
        .iter()
        .find(|(s, _)| *s == section)
        .map_or(0, |(_, f)| f.at(i) as u16)
}

fn build_chunk(e: &Expected) -> Chunk {
    let mut chunk = Chunk::new(e.pos, STATES.air(), BiomeId(0));
    for (section, fills) in &e.sections {
        *chunk.section_mut(*section).expect("section") = build_section(fills);
    }
    for (section, fill) in &e.biomes {
        for i in 0..VOLUME {
            let p = LocalPos::from_index(i as u16);
            let y = *section as i32 * 16 - 64 + i32::from(p.y());
            chunk
                .set_biome(p.x(), y, p.z(), BiomeId(fill.at(i) as u16))
                .expect("biome");
        }
    }
    chunk
}

#[test]
fn level_chunks_from_dragonfly_decode_to_the_same_contents() {
    let file = load("level_chunks");
    let all = cases(&file);
    assert!(all.len() >= 16);
    for (n, c) in all.iter().enumerate() {
        let e = expected(c);
        let packet =
            decode_body::<LevelChunk>(&e.body).unwrap_or_else(|err| panic!("{n}: {err:?}"));
        let (chunk, rest) = decode_level_chunk(&packet, &STATES, IDS)
            .unwrap_or_else(|err| panic!("level chunk {n}: {err}"));
        assert!(
            rest.is_empty(),
            "level chunk {n}: {} trailing bytes",
            rest.len()
        );
        assert_eq!(chunk.pos(), e.pos);
        for section in 0..SECTION_COUNT {
            let sub = chunk.section(section).expect("section");
            match e.sections.iter().find(|(s, _)| *s == section) {
                Some((_, fills)) if !e.sub_chunk_requests => {
                    assert_section(sub, fills, &format!("chunk {n} section {section}"))
                }
                _ => assert!(sub.is_empty(STATES.air()), "chunk {n} section {section}"),
            }
            let biomes = chunk.biomes().get(section).expect("biomes");
            for i in 0..VOLUME {
                assert_eq!(
                    biomes.get(LocalPos::from_index(i as u16)).0,
                    biome_at(&e, section, i),
                    "chunk {n} section {section} biome {i}"
                );
            }
        }
    }
}

#[test]
fn our_level_chunks_carry_the_same_contents_as_dragonfly() {
    let file = load("level_chunks");
    for (n, c) in cases(&file).iter().enumerate() {
        let e = expected(c);
        let theirs = decode_body::<LevelChunk>(&e.body).expect("their packet");
        let mode = if e.sub_chunk_requests {
            ChunkMode::SubChunkRequests
        } else {
            ChunkMode::Full
        };
        let built = build_chunk(&e);
        let ours = level_chunk(&built, &STATES, ChunkEncoding { ids: IDS, mode })
            .unwrap_or_else(|err| panic!("chunk {n}: {err}"));
        assert_eq!(ours.position, theirs.position, "chunk {n}");
        assert_eq!(ours.dimension, theirs.dimension, "chunk {n}");
        if e.sub_chunk_requests {
            assert_eq!(ours.sub_chunk_count, 0, "chunk {n}");
            assert_eq!(ours.sub_chunk_limit, theirs.sub_chunk_limit, "chunk {n}");
        } else {
            assert_eq!(theirs.sub_chunk_count as usize, SECTION_COUNT, "chunk {n}");
            assert_eq!(ours.sub_chunk_count as usize, e.highest_filled, "chunk {n}");
        }
        let (decoded, _) = decode_level_chunk(&ours, &STATES, IDS).expect("our chunk");
        let (reference, _) = decode_level_chunk(&theirs, &STATES, IDS).expect("their chunk");
        assert_eq!(
            decoded.sections().len(),
            reference.sections().len(),
            "chunk {n}"
        );
        for section in 0..SECTION_COUNT {
            let (a, b) = (
                decoded.section(section).expect("ours"),
                reference.section(section).expect("theirs"),
            );
            for i in 0..VOLUME {
                let p = LocalPos::from_index(i as u16);
                assert_eq!(
                    a.blocks.get(p),
                    b.blocks.get(p),
                    "chunk {n} section {section}"
                );
            }
            for i in 0..VOLUME {
                let p = LocalPos::from_index(i as u16);
                assert_eq!(
                    decoded.biomes()[section].get(p),
                    reference.biomes()[section].get(p),
                    "chunk {n} biome section {section}"
                );
            }
        }
    }
}
