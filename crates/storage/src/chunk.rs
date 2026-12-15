use std::collections::HashMap;
use std::fmt;

use lesslands_types::ChunkPos;
use lesslands_world::chunk::{SECTION_COUNT, section_from_index, section_index};
use lesslands_world::storage::StorageError;
use lesslands_world::{BiomeId, Bits, Chunk, PalettedStorage, StateId, SubChunk};
use miniz_oxide::inflate::{self, TINFLStatus};

use crate::block_entities;
use crate::blocks::{Blocks, read_key};
use crate::bytes::{Reader, put_i32, put_u8, put_u16, put_u32};
use crate::crc::Crc32;

pub const RECORD_MAGIC: [u8; 4] = *b"LSCK";
pub const RECORD_VERSION: u16 = 1;
pub const HEADER_LEN: usize = 32;
pub const MAX_PAYLOAD: usize = 8 * 1024 * 1024;
pub const MAX_RECORD: usize = HEADER_LEN + MAX_PAYLOAD;
pub const MAX_SECTIONS: usize = 64;
pub const MAX_TABLE: usize = 65_536;
pub const MAX_LAYERS: u8 = 2;
pub const DEFAULT_LEVEL: u8 = 1;

pub const COMPRESSION_NONE: u8 = 0;
pub const COMPRESSION_DEFLATE: u8 = 1;

pub const TAG_BLOCKS: u16 = 1;
pub const TAG_SUB_CHUNKS: u16 = 2;
pub const TAG_BIOMES: u16 = 3;
pub const TAG_BLOCK_ENTITIES: u16 = 4;
pub const TAG_ENTITIES: u16 = 5;
pub const TAG_PENDING_TICKS: u16 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkError {
    Truncated(&'static str),
    Magic,
    Version(u16),
    Compression(u8),
    Reserved,
    WrongPosition { expected: ChunkPos, found: ChunkPos },
    Length { stored: usize, available: usize },
    TooLarge(usize),
    Checksum,
    Inflate,
    InflatedLength { expected: usize, found: usize },
    TooManySections(usize),
    DuplicateSection(u16),
    MissingSection(u16),
    Trailing(&'static str),
    TableTooLarge(usize),
    BadKey(usize),
    TableIndex { index: u16, len: usize },
    TooManySubChunks(usize),
    SectionIndex(i8),
    DuplicateSubChunk(i8),
    Layers(u8),
    Bits(u8),
    PaletteLength(usize),
    Storage(StorageError),
    BiomeCount(usize),
    UnknownState(StateId),
    BlockEntity(&'static str),
}

impl fmt::Display for ChunkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated(what) => write!(f, "truncated {what}"),
            Self::Magic => f.write_str("not a chunk record"),
            Self::Version(v) => write!(f, "record version {v} is not supported"),
            Self::Compression(c) => write!(f, "unknown compression {c}"),
            Self::Reserved => f.write_str("reserved header byte is set"),
            Self::WrongPosition { expected, found } => write!(
                f,
                "record of chunk {} {} found where {} {} was expected",
                found.x, found.z, expected.x, expected.z
            ),
            Self::Length { stored, available } => {
                write!(f, "payload of {stored} bytes, record holds {available}")
            }
            Self::TooLarge(n) => write!(f, "payload of {n} bytes exceeds {MAX_PAYLOAD}"),
            Self::Checksum => f.write_str("checksum mismatch"),
            Self::Inflate => f.write_str("invalid deflate stream"),
            Self::InflatedLength { expected, found } => {
                write!(f, "inflated to {found} bytes instead of {expected}")
            }
            Self::TooManySections(n) => write!(f, "{n} sections exceed {MAX_SECTIONS}"),
            Self::DuplicateSection(tag) => write!(f, "section {tag} appears twice"),
            Self::MissingSection(tag) => write!(f, "section {tag} is missing"),
            Self::Trailing(what) => write!(f, "trailing bytes after {what}"),
            Self::TableTooLarge(n) => write!(f, "block table of {n} entries exceeds {MAX_TABLE}"),
            Self::BadKey(i) => write!(f, "block table entry {i} is malformed"),
            Self::TableIndex { index, len } => {
                write!(f, "block index {index} outside a table of {len}")
            }
            Self::TooManySubChunks(n) => {
                write!(f, "{n} sub-chunks exceed {SECTION_COUNT}")
            }
            Self::SectionIndex(i) => write!(f, "sub-chunk index {i} outside the world"),
            Self::DuplicateSubChunk(i) => write!(f, "sub-chunk {i} appears twice"),
            Self::Layers(n) => write!(f, "{n} block layers, expected 1 or {MAX_LAYERS}"),
            Self::Bits(b) => write!(f, "{b} bits per index is not a palette size"),
            Self::PaletteLength(n) => write!(f, "palette of {n} entries"),
            Self::Storage(e) => e.fmt(f),
            Self::BiomeCount(n) => write!(f, "{n} biome sections, expected {SECTION_COUNT}"),
            Self::UnknownState(id) => write!(f, "block state {} is not known", id.get()),
            Self::BlockEntity(what) => write!(f, "block entities: {what}"),
        }
    }
}

impl std::error::Error for ChunkError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub chunk: Chunk,
    pub generator_version: u32,
    pub substituted: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub compression: u8,
    pub pos: ChunkPos,
    pub generator_version: u32,
    pub stored_len: usize,
    pub raw_len: usize,
    pub crc: u32,
}

fn put_storage<T: Copy + Eq>(
    out: &mut Vec<u8>,
    storage: &PalettedStorage<T>,
    mut value: impl FnMut(T) -> Result<u16, ChunkError>,
) -> Result<(), ChunkError> {
    put_u8(out, storage.bits().get());
    let palette = storage.palette();
    let len = u16::try_from(palette.len()).map_err(|_| ChunkError::PaletteLength(palette.len()))?;
    put_u16(out, len);
    for &entry in palette {
        put_u16(out, value(entry)?);
    }
    for &word in storage.words() {
        put_u32(out, word);
    }
    Ok(())
}

fn put_section(out: &mut Vec<u8>, tag: u16, body: &[u8]) -> Result<(), ChunkError> {
    put_u16(out, tag);
    let len = u32::try_from(body.len()).map_err(|_| ChunkError::TooLarge(body.len()))?;
    put_u32(out, len);
    out.extend_from_slice(body);
    Ok(())
}

pub fn encode_payload(chunk: &Chunk, blocks: &Blocks) -> Result<Vec<u8>, ChunkError> {
    let air = chunk.air();
    let empty = SubChunk::empty(air);
    let mut table: Vec<StateId> = Vec::new();
    let mut index: HashMap<StateId, u16> = HashMap::new();
    let mut subs = Vec::new();
    let mut stored = Vec::new();
    for (i, section) in chunk.sections().iter().enumerate() {
        if *section == empty {
            continue;
        }
        let y = section_index(i).ok_or(ChunkError::TooManySubChunks(i))?;
        stored.push(y);
        put_u8(&mut subs, y.cast_unsigned());
        let layers = if section.liquid.is_some() { 2 } else { 1 };
        put_u8(&mut subs, layers);
        let mut map = |id: StateId| -> Result<u16, ChunkError> {
            if let Some(&i) = index.get(&id) {
                return Ok(i);
            }
            if blocks.key(id).is_none() {
                return Err(ChunkError::UnknownState(id));
            }
            let i = u16::try_from(table.len())
                .map_err(|_| ChunkError::TableTooLarge(table.len() + 1))?;
            table.push(id);
            index.insert(id, i);
            Ok(i)
        };
        put_storage(&mut subs, &section.blocks, &mut map)?;
        if let Some(liquid) = &section.liquid {
            put_storage(&mut subs, liquid, &mut map)?;
        }
    }
    let mut block_body = Vec::with_capacity(table.len() * 24 + 4);
    put_u32(
        &mut block_body,
        u32::try_from(table.len()).unwrap_or(u32::MAX),
    );
    for id in &table {
        block_body.extend_from_slice(blocks.key(*id).ok_or(ChunkError::UnknownState(*id))?);
    }
    let mut sub_body = Vec::with_capacity(subs.len() + 1);
    put_u8(&mut sub_body, u8::try_from(stored.len()).unwrap_or(u8::MAX));
    sub_body.extend_from_slice(&subs);
    let mut biome_body = Vec::new();
    let biomes = chunk.biomes();
    put_u8(
        &mut biome_body,
        u8::try_from(biomes.len()).unwrap_or(u8::MAX),
    );
    for storage in biomes {
        put_storage(&mut biome_body, storage, |b: BiomeId| Ok(b.0))?;
    }
    let entity_body = if chunk.block_entities().is_empty() {
        None
    } else {
        Some(block_entities::encode(chunk.block_entities())?)
    };
    let mut out = Vec::with_capacity(block_body.len() + sub_body.len() + biome_body.len() + 20);
    put_u16(&mut out, if entity_body.is_some() { 4 } else { 3 });
    put_section(&mut out, TAG_BLOCKS, &block_body)?;
    put_section(&mut out, TAG_SUB_CHUNKS, &sub_body)?;
    put_section(&mut out, TAG_BIOMES, &biome_body)?;
    if let Some(body) = &entity_body {
        put_section(&mut out, TAG_BLOCK_ENTITIES, body)?;
    }
    if out.len() > MAX_PAYLOAD {
        return Err(ChunkError::TooLarge(out.len()));
    }
    Ok(out)
}

fn header_bytes(header: &Header) -> Result<[u8; HEADER_LEN - 4], ChunkError> {
    let mut out = Vec::with_capacity(HEADER_LEN);
    out.extend_from_slice(&RECORD_MAGIC);
    put_u16(&mut out, RECORD_VERSION);
    put_u8(&mut out, header.compression);
    put_u8(&mut out, 0);
    put_i32(&mut out, header.pos.x);
    put_i32(&mut out, header.pos.z);
    put_u32(&mut out, header.generator_version);
    put_u32(
        &mut out,
        u32::try_from(header.stored_len).map_err(|_| ChunkError::TooLarge(header.stored_len))?,
    );
    put_u32(
        &mut out,
        u32::try_from(header.raw_len).map_err(|_| ChunkError::TooLarge(header.raw_len))?,
    );
    out.try_into().map_err(|_| ChunkError::Truncated("header"))
}

pub fn wrap_payload(
    pos: ChunkPos,
    generator_version: u32,
    payload: &[u8],
    level: u8,
) -> Result<Vec<u8>, ChunkError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(ChunkError::TooLarge(payload.len()));
    }
    let deflated =
        (level > 0).then(|| miniz_oxide::deflate::compress_to_vec(payload, level.min(10)));
    let (compression, stored) = match &deflated {
        Some(d) if d.len() < payload.len() => (COMPRESSION_DEFLATE, d.as_slice()),
        _ => (COMPRESSION_NONE, payload),
    };
    let mut header = Header {
        compression,
        pos,
        generator_version,
        stored_len: stored.len(),
        raw_len: payload.len(),
        crc: 0,
    };
    let head = header_bytes(&header)?;
    let mut crc = Crc32::new();
    crc.update(&head);
    crc.update(stored);
    header.crc = crc.finish();
    let mut out = Vec::with_capacity(HEADER_LEN + stored.len());
    out.extend_from_slice(&head);
    put_u32(&mut out, header.crc);
    out.extend_from_slice(stored);
    Ok(out)
}

pub fn encode_record(
    chunk: &Chunk,
    blocks: &Blocks,
    generator_version: u32,
    level: u8,
) -> Result<Vec<u8>, ChunkError> {
    let payload = encode_payload(chunk, blocks)?;
    wrap_payload(chunk.pos(), generator_version, &payload, level)
}

pub fn read_header(record: &[u8]) -> Result<Header, ChunkError> {
    let mut r = Reader::new(record);
    let magic = r.take(4).ok_or(ChunkError::Truncated("header"))?;
    if magic != RECORD_MAGIC {
        return Err(ChunkError::Magic);
    }
    let field = |v: Option<u32>| v.ok_or(ChunkError::Truncated("header"));
    let version = r.u16().ok_or(ChunkError::Truncated("header"))?;
    if version != RECORD_VERSION {
        return Err(ChunkError::Version(version));
    }
    let compression = r.u8().ok_or(ChunkError::Truncated("header"))?;
    if compression != COMPRESSION_NONE && compression != COMPRESSION_DEFLATE {
        return Err(ChunkError::Compression(compression));
    }
    if r.u8().ok_or(ChunkError::Truncated("header"))? != 0 {
        return Err(ChunkError::Reserved);
    }
    let x = r.i32().ok_or(ChunkError::Truncated("header"))?;
    let z = r.i32().ok_or(ChunkError::Truncated("header"))?;
    let generator_version = field(r.u32())?;
    let stored_len = usize::try_from(field(r.u32())?).unwrap_or(usize::MAX);
    let raw_len = usize::try_from(field(r.u32())?).unwrap_or(usize::MAX);
    let crc = field(r.u32())?;
    if raw_len > MAX_PAYLOAD {
        return Err(ChunkError::TooLarge(raw_len));
    }
    if stored_len != r.remaining() {
        return Err(ChunkError::Length {
            stored: stored_len,
            available: r.remaining(),
        });
    }
    Ok(Header {
        compression,
        pos: ChunkPos::new(x, z),
        generator_version,
        stored_len,
        raw_len,
        crc,
    })
}

pub fn unwrap_record(record: &[u8], expected: ChunkPos) -> Result<(Header, Vec<u8>), ChunkError> {
    let header = read_header(record)?;
    if header.pos != expected {
        return Err(ChunkError::WrongPosition {
            expected,
            found: header.pos,
        });
    }
    let (head, rest) = record
        .split_at_checked(HEADER_LEN)
        .ok_or(ChunkError::Truncated("header"))?;
    let covered = head
        .get(..HEADER_LEN - 4)
        .ok_or(ChunkError::Truncated("header"))?;
    let mut crc = Crc32::new();
    crc.update(covered);
    crc.update(rest);
    if crc.finish() != header.crc {
        return Err(ChunkError::Checksum);
    }
    let payload = match header.compression {
        COMPRESSION_NONE => {
            if rest.len() != header.raw_len {
                return Err(ChunkError::InflatedLength {
                    expected: header.raw_len,
                    found: rest.len(),
                });
            }
            rest.to_vec()
        }
        _ => {
            let out =
                inflate::decompress_to_vec_with_limit(rest, header.raw_len).map_err(|e| match e
                    .status
                {
                    TINFLStatus::HasMoreOutput => ChunkError::InflatedLength {
                        expected: header.raw_len,
                        found: header.raw_len.saturating_add(1),
                    },
                    _ => ChunkError::Inflate,
                })?;
            if out.len() != header.raw_len {
                return Err(ChunkError::InflatedLength {
                    expected: header.raw_len,
                    found: out.len(),
                });
            }
            out
        }
    };
    Ok((header, payload))
}

pub fn decode_record(
    record: &[u8],
    expected: ChunkPos,
    blocks: &Blocks,
) -> Result<Decoded, ChunkError> {
    let (header, payload) = unwrap_record(record, expected)?;
    let (chunk, substituted) = decode_payload(&payload, expected, blocks)?;
    Ok(Decoded {
        chunk,
        generator_version: header.generator_version,
        substituted,
    })
}

fn read_storage<T: Copy + Eq>(
    r: &mut Reader<'_>,
    mut value: impl FnMut(u16) -> Result<T, ChunkError>,
) -> Result<PalettedStorage<T>, ChunkError> {
    let raw = r.u8().ok_or(ChunkError::Truncated("palette"))?;
    let bits = Bits::from_u8(raw).ok_or(ChunkError::Bits(raw))?;
    let len = usize::from(r.u16().ok_or(ChunkError::Truncated("palette"))?);
    if len == 0 || len > bits.capacity() {
        return Err(ChunkError::PaletteLength(len));
    }
    let mut palette = Vec::with_capacity(len);
    for _ in 0..len {
        palette.push(value(r.u16().ok_or(ChunkError::Truncated("palette"))?)?);
    }
    let raw_words = r
        .take(bits.word_count() * 4)
        .ok_or(ChunkError::Truncated("indices"))?;
    let words = raw_words
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect();
    PalettedStorage::from_parts(bits, words, palette).map_err(ChunkError::Storage)
}

pub fn decode_payload(
    payload: &[u8],
    pos: ChunkPos,
    blocks: &Blocks,
) -> Result<(Chunk, usize), ChunkError> {
    let mut r = Reader::new(payload);
    let count = usize::from(r.u16().ok_or(ChunkError::Truncated("payload"))?);
    if count > MAX_SECTIONS {
        return Err(ChunkError::TooManySections(count));
    }
    let (mut table_body, mut sub_body, mut biome_body, mut entity_body) = (None, None, None, None);
    for _ in 0..count {
        let tag = r.u16().ok_or(ChunkError::Truncated("section"))?;
        let len =
            usize::try_from(r.u32().ok_or(ChunkError::Truncated("section"))?).unwrap_or(usize::MAX);
        let body = r.take(len).ok_or(ChunkError::Truncated("section"))?;
        let slot = match tag {
            TAG_BLOCKS => &mut table_body,
            TAG_SUB_CHUNKS => &mut sub_body,
            TAG_BIOMES => &mut biome_body,
            TAG_BLOCK_ENTITIES => &mut entity_body,
            _ => continue,
        };
        if slot.replace(body).is_some() {
            return Err(ChunkError::DuplicateSection(tag));
        }
    }
    if !r.is_empty() {
        return Err(ChunkError::Trailing("sections"));
    }
    let table_body = table_body.ok_or(ChunkError::MissingSection(TAG_BLOCKS))?;
    let sub_body = sub_body.ok_or(ChunkError::MissingSection(TAG_SUB_CHUNKS))?;
    let biome_body = biome_body.ok_or(ChunkError::MissingSection(TAG_BIOMES))?;

    let mut r = Reader::new(table_body);
    let entries =
        usize::try_from(r.u32().ok_or(ChunkError::Truncated("block table"))?).unwrap_or(usize::MAX);
    if entries > MAX_TABLE {
        return Err(ChunkError::TableTooLarge(entries));
    }
    let mut table = Vec::with_capacity(entries.min(r.remaining() / 3));
    let mut substituted = 0;
    for i in 0..entries {
        let (key, name) = read_key(&mut r).ok_or(ChunkError::BadKey(i))?;
        let resolved = blocks.resolve(key, name);
        if !resolved.is_exact() {
            substituted += 1;
        }
        table.push(resolved.id());
    }
    if !r.is_empty() {
        return Err(ChunkError::Trailing("block table"));
    }

    let air = blocks.air();
    let mut sections: [SubChunk; SECTION_COUNT] = std::array::from_fn(|_| SubChunk::empty(air));
    let mut seen = [false; SECTION_COUNT];
    let mut r = Reader::new(sub_body);
    let subs = usize::from(r.u8().ok_or(ChunkError::Truncated("sub-chunks"))?);
    if subs > SECTION_COUNT {
        return Err(ChunkError::TooManySubChunks(subs));
    }
    let lookup = |index: u16| -> Result<StateId, ChunkError> {
        table
            .get(usize::from(index))
            .copied()
            .ok_or(ChunkError::TableIndex {
                index,
                len: table.len(),
            })
    };
    for _ in 0..subs {
        let y = r.i8().ok_or(ChunkError::Truncated("sub-chunk"))?;
        let slot = section_from_index(y).ok_or(ChunkError::SectionIndex(y))?;
        let flag = seen.get_mut(slot).ok_or(ChunkError::SectionIndex(y))?;
        if std::mem::replace(flag, true) {
            return Err(ChunkError::DuplicateSubChunk(y));
        }
        let layers = r.u8().ok_or(ChunkError::Truncated("sub-chunk"))?;
        if layers == 0 || layers > MAX_LAYERS {
            return Err(ChunkError::Layers(layers));
        }
        let blocks_layer = read_storage(&mut r, lookup)?;
        let liquid = if layers == 2 {
            Some(read_storage(&mut r, lookup)?)
        } else {
            None
        };
        if let Some(section) = sections.get_mut(slot) {
            *section = SubChunk {
                blocks: blocks_layer,
                liquid,
            };
        }
    }
    if !r.is_empty() {
        return Err(ChunkError::Trailing("sub-chunks"));
    }

    let mut r = Reader::new(biome_body);
    let count = usize::from(r.u8().ok_or(ChunkError::Truncated("biomes"))?);
    if count != SECTION_COUNT {
        return Err(ChunkError::BiomeCount(count));
    }
    let mut biomes = Vec::with_capacity(SECTION_COUNT);
    for _ in 0..SECTION_COUNT {
        biomes.push(read_storage(&mut r, |b| Ok(BiomeId(b)))?);
    }
    if !r.is_empty() {
        return Err(ChunkError::Trailing("biomes"));
    }
    let biomes: [PalettedStorage<BiomeId>; SECTION_COUNT] = biomes
        .try_into()
        .map_err(|_| ChunkError::BiomeCount(SECTION_COUNT))?;
    let mut chunk = Chunk::from_sections(pos, air, sections, biomes);
    if let Some(body) = entity_body {
        for entity in block_entities::decode(body, pos)? {
            chunk
                .set_block_entity(entity)
                .map_err(|_| ChunkError::BlockEntity("invalid block entity"))?;
        }
    }
    Ok((chunk, substituted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_world::{BlockStates, FlatGenerator};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn flat_chunks_round_trip_and_stay_small() -> TestResult {
        let states = BlockStates::vanilla()?;
        let blocks = Blocks::new(&states);
        let flat = FlatGenerator::vanilla(&states)?;
        let pos = ChunkPos::new(-5, 1_000_000);
        let chunk = flat.generate(pos);
        let record = encode_record(&chunk, &blocks, 3, DEFAULT_LEVEL)?;
        assert!(record.len() < 400, "{} bytes", record.len());
        let decoded = decode_record(&record, pos, &blocks)?;
        assert_eq!(decoded.chunk, chunk);
        assert_eq!(decoded.generator_version, 3);
        assert_eq!(decoded.substituted, 0);
        assert_eq!(
            decode_record(&record, ChunkPos::new(-5, 0), &blocks),
            Err(ChunkError::WrongPosition {
                expected: ChunkPos::new(-5, 0),
                found: pos
            })
        );
        let plain = encode_record(&chunk, &blocks, 3, 0)?;
        assert_eq!(read_header(&plain)?.compression, COMPRESSION_NONE);
        assert_eq!(decode_record(&plain, pos, &blocks)?.chunk, chunk);
        Ok(())
    }

    #[test]
    fn every_flipped_bit_is_caught() -> TestResult {
        let states = BlockStates::vanilla()?;
        let blocks = Blocks::new(&states);
        let flat = FlatGenerator::vanilla(&states)?;
        let pos = ChunkPos::new(2, 3);
        let mut chunk = flat.generate(pos);
        let stone = states.default_state("minecraft:stone").ok_or("stone")?;
        chunk.set_block(1, 10, 1, stone)?;
        let record = encode_record(&chunk, &blocks, 1, DEFAULT_LEVEL)?;
        for byte in 0..record.len() {
            for bit in 0..8 {
                let mut bad = record.clone();
                if let Some(b) = bad.get_mut(byte) {
                    *b ^= 1 << bit;
                }
                assert!(
                    decode_record(&bad, pos, &blocks).is_err(),
                    "flip at byte {byte} bit {bit} accepted"
                );
            }
        }
        for len in 0..record.len() {
            assert!(decode_record(record.get(..len).ok_or("cut")?, pos, &blocks).is_err());
        }
        Ok(())
    }

    #[test]
    fn unknown_sections_are_skipped_and_known_ones_are_required() -> TestResult {
        let states = BlockStates::vanilla()?;
        let blocks = Blocks::new(&states);
        let flat = FlatGenerator::vanilla(&states)?;
        let pos = ChunkPos::new(0, 0);
        let chunk = flat.generate(pos);
        let payload = encode_payload(&chunk, &blocks)?;
        let mut extended = Vec::new();
        put_u16(&mut extended, 4);
        extended.extend_from_slice(payload.get(2..).ok_or("short")?);
        put_section(&mut extended, TAG_ENTITIES, b"future data")?;
        assert_eq!(decode_payload(&extended, pos, &blocks)?.0, chunk);

        let mut missing = Vec::new();
        put_u16(&mut missing, 1);
        put_section(&mut missing, 99, b"")?;
        assert_eq!(
            decode_payload(&missing, pos, &blocks),
            Err(ChunkError::MissingSection(TAG_BLOCKS))
        );
        let mut doubled = payload.clone();
        doubled.extend_from_slice(payload.get(2..).ok_or("short")?);
        if let Some(count) = doubled.get_mut(0) {
            *count = 6;
        }
        assert_eq!(
            decode_payload(&doubled, pos, &blocks),
            Err(ChunkError::DuplicateSection(TAG_BLOCKS))
        );
        Ok(())
    }

    #[test]
    fn hostile_headers_are_refused_before_inflating() -> TestResult {
        let states = BlockStates::vanilla()?;
        let blocks = Blocks::new(&states);
        let flat = FlatGenerator::vanilla(&states)?;
        let pos = ChunkPos::new(0, 0);
        let mut record = encode_record(&flat.generate(pos), &blocks, 0, DEFAULT_LEVEL)?;
        if let Some(raw) = record.get_mut(24..28) {
            raw.copy_from_slice(&u32::MAX.to_le_bytes());
        }
        assert!(matches!(
            decode_record(&record, pos, &blocks),
            Err(ChunkError::TooLarge(_))
        ));
        assert_eq!(
            decode_record(b"LSCK\x02\x00", pos, &blocks),
            Err(ChunkError::Version(2))
        );
        Ok(())
    }
}
