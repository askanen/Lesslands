#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::fmt;

use lesslands_proto::io::{DecodeError, EncodeError, Reader, Writer};
use lesslands_proto::packets::LevelChunk;
use lesslands_proto::packets::common::ChunkPos as WireChunkPos;
use lesslands_types::ChunkPos;
use lesslands_world::block_states::{BlockIdMode, BlockStates, StateId};
use lesslands_world::chunk::{
    BiomeId, Chunk, MIN_Y, SECTION_COUNT, SubChunk, section_from_index, section_index,
};
use lesslands_world::storage::{Bits, PalettedStorage, StorageError};

pub const SUB_CHUNK_VERSION: u8 = 9;
pub const MAX_STORAGES: u8 = 2;
const SAME_AS_PREVIOUS: u8 = 0x7F;
const OVERWORLD: i32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChunkMode {
    #[default]
    Full,
    SubChunkRequests,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChunkEncoding {
    pub ids: BlockIdMode,
    pub mode: ChunkMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkCodecError {
    Decode(DecodeError),
    Encode(EncodeError),
    Storage(StorageError),
    UnknownState(StateId),
    UnknownNetworkId(i32),
    UnsupportedVersion(u8),
    PersistentStorage,
    InvalidBits(u8),
    TooManyStorages(u8),
    PaletteLength(i32),
    SectionIndex { expected: i8, got: i8 },
    SectionOutOfRange(i8),
    TooManySections(u32),
    InvalidBiome(i32),
    FirstBiomeIsPrevious,
    UnsupportedDimension(i32),
    CacheNotSupported,
}

impl fmt::Display for ChunkCodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(e) => write!(f, "{e}"),
            Self::Encode(e) => write!(f, "{e}"),
            Self::Storage(e) => write!(f, "{e}"),
            Self::UnknownState(id) => write!(f, "block state {} has no network id", id.get()),
            Self::UnknownNetworkId(id) => write!(f, "unknown block network id {id}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported sub-chunk version {v}"),
            Self::PersistentStorage => f.write_str("persistent storage in a network chunk"),
            Self::InvalidBits(b) => write!(f, "invalid bits per block {b}"),
            Self::TooManyStorages(n) => write!(f, "{n} storages exceed {MAX_STORAGES}"),
            Self::PaletteLength(n) => write!(f, "invalid palette length {n}"),
            Self::SectionIndex { expected, got } => {
                write!(f, "sub-chunk index {got}, expected {expected}")
            }
            Self::SectionOutOfRange(i) => write!(f, "sub-chunk index {i} out of range"),
            Self::TooManySections(n) => write!(f, "{n} sub-chunks exceed {SECTION_COUNT}"),
            Self::InvalidBiome(b) => write!(f, "invalid biome id {b}"),
            Self::FirstBiomeIsPrevious => {
                f.write_str("first biome storage refers to a previous one")
            }
            Self::UnsupportedDimension(d) => write!(f, "unsupported dimension {d}"),
            Self::CacheNotSupported => f.write_str("cached chunks are not supported"),
        }
    }
}

impl std::error::Error for ChunkCodecError {}

impl From<DecodeError> for ChunkCodecError {
    fn from(e: DecodeError) -> Self {
        Self::Decode(e)
    }
}

impl From<EncodeError> for ChunkCodecError {
    fn from(e: EncodeError) -> Self {
        Self::Encode(e)
    }
}

impl From<StorageError> for ChunkCodecError {
    fn from(e: StorageError) -> Self {
        Self::Storage(e)
    }
}

fn write_storage<T: Copy + Eq>(
    w: &mut Writer,
    storage: &PalettedStorage<T>,
    to_wire: impl Fn(T) -> Result<i32, ChunkCodecError>,
) -> Result<(), ChunkCodecError> {
    let bits = storage.bits();
    w.u8((bits.get() << 1) | 1);
    for &word in storage.words() {
        w.u32_le(word);
    }
    let palette = storage.palette();
    if bits != Bits::B0 {
        let len =
            i32::try_from(palette.len()).map_err(|_| EncodeError::LengthTooLarge(palette.len()))?;
        w.var_i32(len);
    }
    for &value in palette {
        w.var_i32(to_wire(value)?);
    }
    Ok(())
}

fn state_to_wire(
    states: &BlockStates,
    ids: BlockIdMode,
    id: StateId,
) -> Result<i32, ChunkCodecError> {
    states
        .network_id(id, ids)
        .map(|n| n as i32)
        .ok_or(ChunkCodecError::UnknownState(id))
}

pub fn encode_sub_chunk(
    w: &mut Writer,
    sub: &SubChunk,
    index: i8,
    states: &BlockStates,
    ids: BlockIdMode,
) -> Result<(), ChunkCodecError> {
    let mut layers: Vec<&PalettedStorage<StateId>> = Vec::with_capacity(2);
    if !sub.is_empty(states.air()) {
        layers.push(&sub.blocks);
        layers.extend(sub.liquid.as_ref());
    }
    w.u8(SUB_CHUNK_VERSION);
    w.u8(layers.len() as u8);
    w.i8(index);
    for layer in layers {
        write_storage(w, layer, |id| state_to_wire(states, ids, id))?;
    }
    Ok(())
}

pub fn encode_biomes(w: &mut Writer, chunk: &Chunk) -> Result<(), ChunkCodecError> {
    for storage in chunk.biomes() {
        write_storage(w, storage, |b| Ok(i32::from(b.0)))?;
    }
    Ok(())
}

fn wire_pos(pos: ChunkPos) -> WireChunkPos {
    WireChunkPos { x: pos.x, z: pos.z }
}

pub fn level_chunk(
    chunk: &Chunk,
    states: &BlockStates,
    encoding: ChunkEncoding,
) -> Result<LevelChunk, ChunkCodecError> {
    let filled = chunk.filled_sections();
    let mut w = Writer::new();
    if encoding.mode == ChunkMode::Full {
        for (i, sub) in chunk.sections().iter().take(filled).enumerate() {
            let index = section_index(i).ok_or(ChunkCodecError::TooManySections(i as u32))?;
            encode_sub_chunk(&mut w, sub, index, states, encoding.ids)?;
        }
    }
    encode_biomes(&mut w, chunk)?;
    w.u8(0);
    let (sub_chunk_count, sub_chunk_limit) = match encoding.mode {
        ChunkMode::Full => (filled as u32, None),
        ChunkMode::SubChunkRequests => (0, Some(filled as i32)),
    };
    Ok(LevelChunk {
        position: wire_pos(chunk.pos()),
        dimension: OVERWORLD,
        sub_chunk_count,
        sub_chunk_limit,
        cache_enabled: false,
        blob_hashes: Vec::new(),
        raw_payload: w.into_inner(),
        client_biome_update: false,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubChunkResult {
    Success = 1,
    IndexOutOfBounds = 5,
    SuccessAllAir = 6,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeightMap {
    Data(Box<[i8; 256]>),
    TooHigh,
    TooLow,
}

impl HeightMap {
    pub fn kind(&self) -> u8 {
        match self {
            Self::Data(_) => 1,
            Self::TooHigh => 2,
            Self::TooLow => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubChunkEntryData {
    pub result: SubChunkResult,
    pub payload: Option<Vec<u8>>,
    pub height_map: Option<HeightMap>,
}

fn height_map(chunk: &Chunk, section: usize) -> HeightMap {
    let section_min = MIN_Y + (section as i32) * 16;
    let mut data = Box::new([0i8; 256]);
    let (mut higher, mut lower) = (true, true);
    for (i, cell) in data.iter_mut().enumerate() {
        let (x, z) = ((i & 15) as u8, (i >> 4) as u8);
        let height = chunk.highest_block(x, z).map_or(MIN_Y, |y| y + 1);
        let offset = height - section_min;
        *cell = if offset >= 16 {
            lower = false;
            16
        } else if offset < 0 {
            higher = false;
            -1
        } else {
            higher = false;
            lower = false;
            offset as i8
        };
    }
    match (higher, lower) {
        (true, _) => HeightMap::TooHigh,
        (_, true) => HeightMap::TooLow,
        _ => HeightMap::Data(data),
    }
}

pub fn sub_chunk_entry(
    chunk: &Chunk,
    index: i8,
    states: &BlockStates,
    ids: BlockIdMode,
) -> Result<SubChunkEntryData, ChunkCodecError> {
    let Some((section, sub)) = section_from_index(index).and_then(|s| Some((s, chunk.section(s)?)))
    else {
        return Ok(SubChunkEntryData {
            result: SubChunkResult::IndexOutOfBounds,
            payload: None,
            height_map: None,
        });
    };
    let height_map = Some(height_map(chunk, section));
    if sub.is_empty(chunk.air()) {
        return Ok(SubChunkEntryData {
            result: SubChunkResult::SuccessAllAir,
            payload: None,
            height_map,
        });
    }
    let mut w = Writer::new();
    encode_sub_chunk(&mut w, sub, index, states, ids)?;
    Ok(SubChunkEntryData {
        result: SubChunkResult::Success,
        payload: Some(w.into_inner()),
        height_map,
    })
}

fn read_storage<T: Copy + Eq>(
    r: &mut Reader<'_>,
    from_wire: impl Fn(i32) -> Result<T, ChunkCodecError>,
) -> Result<Option<PalettedStorage<T>>, ChunkCodecError> {
    let header = r.u8()?;
    if header & 1 == 0 {
        return Err(ChunkCodecError::PersistentStorage);
    }
    let raw_bits = header >> 1;
    if raw_bits == SAME_AS_PREVIOUS {
        return Ok(None);
    }
    let bits = Bits::from_u8(raw_bits).ok_or(ChunkCodecError::InvalidBits(raw_bits))?;
    let word_bytes = r.bytes(bits.word_count() * 4)?;
    let words: Vec<u32> = word_bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    let len = if bits == Bits::B0 { 1 } else { r.var_i32()? };
    let palette_len = usize::try_from(len)
        .ok()
        .filter(|&n| n >= 1 && n <= bits.capacity() && n <= r.remaining())
        .ok_or(ChunkCodecError::PaletteLength(len))?;
    let mut palette = Vec::with_capacity(palette_len);
    for _ in 0..palette_len {
        palette.push(from_wire(r.var_i32()?)?);
    }
    Ok(Some(PalettedStorage::from_parts(bits, words, palette)?))
}

pub fn decode_sub_chunk(
    r: &mut Reader<'_>,
    states: &BlockStates,
    ids: BlockIdMode,
) -> Result<(i8, SubChunk), ChunkCodecError> {
    let version = r.u8()?;
    if version != SUB_CHUNK_VERSION {
        return Err(ChunkCodecError::UnsupportedVersion(version));
    }
    let count = r.u8()?;
    if count > MAX_STORAGES {
        return Err(ChunkCodecError::TooManyStorages(count));
    }
    let index = r.i8()?;
    if section_from_index(index).is_none() {
        return Err(ChunkCodecError::SectionOutOfRange(index));
    }
    let from_wire = |n: i32| {
        states
            .from_network_id(n as u32, ids)
            .ok_or(ChunkCodecError::UnknownNetworkId(n))
    };
    let mut sub = SubChunk::empty(states.air());
    for layer in 0..count {
        let storage =
            read_storage(r, from_wire)?.ok_or(ChunkCodecError::InvalidBits(SAME_AS_PREVIOUS))?;
        if layer == 0 {
            sub.blocks = storage;
        } else {
            sub.liquid = Some(storage);
        }
    }
    Ok((index, sub))
}

pub fn decode_biomes(r: &mut Reader<'_>) -> Result<Vec<PalettedStorage<BiomeId>>, ChunkCodecError> {
    let mut out: Vec<PalettedStorage<BiomeId>> = Vec::with_capacity(SECTION_COUNT);
    for _ in 0..SECTION_COUNT {
        let storage = read_storage(r, |n| {
            u16::try_from(n)
                .map(BiomeId)
                .map_err(|_| ChunkCodecError::InvalidBiome(n))
        })?;
        let storage = match storage {
            Some(s) => s,
            None => out
                .last()
                .cloned()
                .ok_or(ChunkCodecError::FirstBiomeIsPrevious)?,
        };
        out.push(storage);
    }
    Ok(out)
}

pub fn decode_level_chunk<'a>(
    packet: &'a LevelChunk,
    states: &BlockStates,
    ids: BlockIdMode,
) -> Result<(Chunk, &'a [u8]), ChunkCodecError> {
    if packet.dimension != OVERWORLD {
        return Err(ChunkCodecError::UnsupportedDimension(packet.dimension));
    }
    if packet.cache_enabled {
        return Err(ChunkCodecError::CacheNotSupported);
    }
    let count = if packet.sub_chunk_limit.is_some() {
        0
    } else {
        packet.sub_chunk_count
    };
    if count as usize > SECTION_COUNT {
        return Err(ChunkCodecError::TooManySections(count));
    }
    let pos = ChunkPos::new(packet.position.x, packet.position.z);
    let mut r = Reader::new(&packet.raw_payload);
    let mut chunk = Chunk::new(pos, states.air(), BiomeId(0));
    for section in 0..count as usize {
        let expected = section_index(section).ok_or(ChunkCodecError::TooManySections(count))?;
        let (got, sub) = decode_sub_chunk(&mut r, states, ids)?;
        if got != expected {
            return Err(ChunkCodecError::SectionIndex { expected, got });
        }
        if let Some(slot) = chunk.section_mut(section) {
            *slot = sub;
        }
    }
    let biomes = decode_biomes(&mut r)?;
    let border = r.u8()?;
    r.bytes(usize::from(border))?;
    let rest = r.bytes(r.remaining())?;
    let sections: Vec<SubChunk> = chunk.sections().to_vec();
    let sections: [SubChunk; SECTION_COUNT] = sections
        .try_into()
        .map_err(|_| ChunkCodecError::TooManySections(count))?;
    let biomes: [PalettedStorage<BiomeId>; SECTION_COUNT] = biomes
        .try_into()
        .map_err(|_| ChunkCodecError::TooManySections(count))?;
    Ok((
        Chunk::from_sections(pos, states.air(), sections, biomes),
        rest,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_proto::Packet;
    use lesslands_world::block_states::PropertyValue;
    use lesslands_world::flat::FlatGenerator;
    use lesslands_world::storage::LocalPos;
    use std::sync::LazyLock;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    static STATES: LazyLock<Option<BlockStates>> = LazyLock::new(|| BlockStates::vanilla().ok());

    fn states() -> Result<&'static BlockStates, &'static str> {
        STATES.as_ref().ok_or("block states")
    }

    fn flat(pos: ChunkPos) -> Result<Chunk, Box<dyn std::error::Error>> {
        Ok(FlatGenerator::vanilla(states()?)?.generate(pos))
    }

    const BOTH: [BlockIdMode; 2] = [BlockIdMode::Hashes, BlockIdMode::Sequential];

    #[test]
    fn flat_chunk_full_mode_layout() -> TestResult {
        let states = states()?;
        let chunk = flat(ChunkPos::new(2, -5))?;
        let packet = level_chunk(&chunk, states, ChunkEncoding::default())?;
        assert_eq!(packet.position, WireChunkPos { x: 2, z: -5 });
        assert_eq!(packet.sub_chunk_count, 1);
        assert_eq!(packet.sub_chunk_limit, None);
        let p = &packet.raw_payload;
        assert_eq!(p.get(..4), Some(&[9, 1, 0xFC, (2 << 1) | 1][..]));
        let section_len = 4 + 256 * 4 + 1 + 4 * 5;
        assert!(p.len() > section_len);
        assert_eq!(p.len(), 4 + 256 * 4 + 1 + 4 * 5 + 24 * 2 + 1);
        let biome_byte = p.get(section_len..).ok_or("short")?;
        assert_eq!(biome_byte.get(..2), Some(&[1, 2][..]));
        assert_eq!(biome_byte.last(), Some(&0));
        let air_hash = 0xdbf4_4120u32 as i32;
        let mut w = Writer::new();
        w.var_i32(air_hash);
        let air_bytes = w.into_inner();
        let palette = p
            .get(4 + 1024..4 + 1024 + 1 + air_bytes.len())
            .ok_or("short")?;
        assert_eq!(palette.first(), Some(&8));
        assert_eq!(palette.get(1..), Some(&air_bytes[..]));
        Ok(())
    }

    #[test]
    fn level_chunk_round_trip_both_modes() -> TestResult {
        let states = states()?;
        let stone = states.find("minecraft:stone", &[]).ok_or("stone")?;
        let water = states
            .find(
                "minecraft:water",
                &[("liquid_depth", PropertyValue::Int(0))],
            )
            .ok_or("water")?;
        let mut chunk = flat(ChunkPos::new(-7, 3))?;
        for y in [-64, -1, 0, 100, 319] {
            chunk.set_block(1, y, 2, stone)?;
        }
        if let Some(sub) = chunk.section_mut(5) {
            let mut liquid = PalettedStorage::uniform(states.air());
            liquid.set(LocalPos::new(3, 3, 3), water);
            sub.liquid = Some(liquid);
        }
        chunk.set_biome(4, 4, 4, BiomeId(300))?;
        for ids in BOTH {
            let packet = level_chunk(
                &chunk,
                states,
                ChunkEncoding {
                    ids,
                    mode: ChunkMode::Full,
                },
            )?;
            assert_eq!(packet.sub_chunk_count, 24);
            let mut w = Writer::new();
            packet.encode(&mut w)?;
            let bytes = w.into_inner();
            let mut r = Reader::new(&bytes);
            let again = LevelChunk::decode(&mut r)?;
            let (decoded, rest) = decode_level_chunk(&again, states, ids)?;
            assert!(rest.is_empty());
            assert_eq!(decoded, chunk);

            let request = level_chunk(
                &chunk,
                states,
                ChunkEncoding {
                    ids,
                    mode: ChunkMode::SubChunkRequests,
                },
            )?;
            assert_eq!(
                (request.sub_chunk_count, request.sub_chunk_limit),
                (0, Some(24))
            );
            let (only_biomes, _) = decode_level_chunk(&request, states, ids)?;
            assert_eq!(only_biomes.biomes(), chunk.biomes());
            assert_eq!(only_biomes.filled_sections(), 0);
        }
        Ok(())
    }

    #[test]
    fn sub_chunk_entries() -> TestResult {
        let states = states()?;
        let chunk = flat(ChunkPos::new(0, 0))?;
        let bottom = sub_chunk_entry(&chunk, -4, states, BlockIdMode::Hashes)?;
        assert_eq!(bottom.result, SubChunkResult::Success);
        let Some(HeightMap::Data(map)) = &bottom.height_map else {
            return Err("height map".into());
        };
        assert!(map.iter().all(|&h| h == 4));
        let payload = bottom.payload.ok_or("payload")?;
        let (index, sub) =
            decode_sub_chunk(&mut Reader::new(&payload), states, BlockIdMode::Hashes)?;
        assert_eq!(index, -4);
        assert_eq!(Some(&sub), chunk.section(0));
        let above = sub_chunk_entry(&chunk, 0, states, BlockIdMode::Hashes)?;
        assert_eq!(above.result, SubChunkResult::SuccessAllAir);
        assert_eq!(above.height_map, Some(HeightMap::TooLow));
        assert_eq!(above.payload, None);
        let out = sub_chunk_entry(&chunk, 20, states, BlockIdMode::Hashes)?;
        assert_eq!(out.result, SubChunkResult::IndexOutOfBounds);
        let mut tall = chunk.clone();
        let stone = states.find("minecraft:stone", &[]).ok_or("stone")?;
        for x in 0..16 {
            for z in 0..16 {
                tall.set_block(x, 0, z, stone)?;
            }
        }
        let below = sub_chunk_entry(&tall, -4, states, BlockIdMode::Hashes)?;
        assert_eq!(below.height_map.as_ref().map(HeightMap::kind), Some(2));
        Ok(())
    }

    #[test]
    fn empty_sub_chunk_is_three_bytes() -> TestResult {
        let states = states()?;
        let mut w = Writer::new();
        encode_sub_chunk(
            &mut w,
            &SubChunk::empty(states.air()),
            7,
            states,
            BlockIdMode::Hashes,
        )?;
        assert_eq!(w.as_slice(), &[9, 0, 7]);
        let (i, sub) =
            decode_sub_chunk(&mut Reader::new(w.as_slice()), states, BlockIdMode::Hashes)?;
        assert_eq!((i, sub), (7, SubChunk::empty(states.air())));
        Ok(())
    }

    fn decode_err(bytes: &[u8]) -> Result<ChunkCodecError, &'static str> {
        let states = states()?;
        match decode_sub_chunk(&mut Reader::new(bytes), states, BlockIdMode::Sequential) {
            Ok(_) => Err("decoded"),
            Err(e) => Ok(e),
        }
    }

    #[test]
    fn decoder_bounds() -> TestResult {
        assert_eq!(
            decode_err(&[8, 0, 0])?,
            ChunkCodecError::UnsupportedVersion(8)
        );
        assert_eq!(decode_err(&[9, 3, 0])?, ChunkCodecError::TooManyStorages(3));
        assert_eq!(
            decode_err(&[9, 0, 20])?,
            ChunkCodecError::SectionOutOfRange(20)
        );
        assert_eq!(
            decode_err(&[9, 0, -5i8 as u8])?,
            ChunkCodecError::SectionOutOfRange(-5)
        );
        assert_eq!(
            decode_err(&[9, 1, 0, 0])?,
            ChunkCodecError::PersistentStorage
        );
        assert_eq!(
            decode_err(&[9, 1, 0, (7 << 1) | 1])?,
            ChunkCodecError::InvalidBits(7)
        );
        assert_eq!(
            decode_err(&[9, 1, 0, 0xFF])?,
            ChunkCodecError::InvalidBits(0x7F)
        );
        assert!(matches!(
            decode_err(&[9, 1, 0, (16 << 1) | 1, 0, 0])?,
            ChunkCodecError::Decode(DecodeError::UnexpectedEnd { .. })
        ));
        let mut w = Writer::new();
        w.bytes(&[9, 1, 0, (1 << 1) | 1]);
        w.bytes(&[0; 512]);
        w.var_i32(3);
        w.bytes(&[0, 0, 0]);
        assert_eq!(decode_err(w.as_slice())?, ChunkCodecError::PaletteLength(3));
        let mut w = Writer::new();
        w.bytes(&[9, 1, 0, (1 << 1) | 1]);
        w.bytes(&[0; 512]);
        w.var_i32(i32::MAX);
        assert_eq!(
            decode_err(w.as_slice())?,
            ChunkCodecError::PaletteLength(i32::MAX)
        );
        let mut w = Writer::new();
        w.bytes(&[9, 1, 0, (1 << 1) | 1]);
        w.bytes(&[0xFF; 512]);
        w.var_i32(1);
        w.var_i32(0);
        assert!(matches!(
            decode_err(w.as_slice())?,
            ChunkCodecError::Storage(StorageError::IndexOutOfPalette { .. })
        ));
        let mut w = Writer::new();
        w.bytes(&[9, 1, 0, 1]);
        w.var_i32(-1);
        assert_eq!(
            decode_err(w.as_slice())?,
            ChunkCodecError::UnknownNetworkId(-1)
        );
        Ok(())
    }

    #[test]
    fn level_chunk_decoder_bounds() -> TestResult {
        let states = states()?;
        let chunk = flat(ChunkPos::new(0, 0))?;
        let good = level_chunk(&chunk, states, ChunkEncoding::default())?;
        let too_many = LevelChunk {
            sub_chunk_count: 25,
            ..good.clone()
        };
        assert_eq!(
            decode_level_chunk(&too_many, states, BlockIdMode::Hashes).map(|_| ()),
            Err(ChunkCodecError::TooManySections(25))
        );
        let nether = LevelChunk {
            dimension: 1,
            ..good.clone()
        };
        assert!(decode_level_chunk(&nether, states, BlockIdMode::Hashes).is_err());
        let mut previous_first = good.clone();
        previous_first.sub_chunk_count = 0;
        previous_first.raw_payload = vec![0xFF];
        assert_eq!(
            decode_level_chunk(&previous_first, states, BlockIdMode::Hashes).map(|_| ()),
            Err(ChunkCodecError::FirstBiomeIsPrevious)
        );
        let mut shifted = good.clone();
        if let Some(b) = shifted.raw_payload.get_mut(2) {
            *b = 0xFD;
        }
        assert!(matches!(
            decode_level_chunk(&shifted, states, BlockIdMode::Hashes),
            Err(ChunkCodecError::SectionIndex { .. })
        ));
        let mut same_as_previous = vec![1, 2];
        same_as_previous.extend(std::iter::repeat_n(0xFF, 23));
        same_as_previous.extend_from_slice(&[3, 0xAA, 0xBB, 0xCC, 0x0A, 0x00]);
        let packet = LevelChunk {
            sub_chunk_count: 0,
            raw_payload: same_as_previous,
            ..good
        };
        let (decoded, rest) = decode_level_chunk(&packet, states, BlockIdMode::Hashes)?;
        assert_eq!(rest, &[0x0A, 0x00]);
        assert!(
            decoded
                .biomes()
                .iter()
                .all(|b| b == &PalettedStorage::uniform(BiomeId(1)))
        );
        Ok(())
    }

    #[test]
    #[ignore = "benchmark: cargo test --release -p lesslands-sim -- --ignored --nocapture"]
    fn bench_encode_flat_chunk() -> TestResult {
        let start = std::time::Instant::now();
        let loaded = BlockStates::vanilla()?;
        println!("load {} block states: {:?}", loaded.len(), start.elapsed());
        let states = states()?;
        let chunk = flat(ChunkPos::new(0, 0))?;
        let n = 100_000u32;
        for ids in BOTH {
            let encoding = ChunkEncoding {
                ids,
                mode: ChunkMode::Full,
            };
            let start = std::time::Instant::now();
            let mut bytes = 0usize;
            for _ in 0..n {
                bytes += level_chunk(std::hint::black_box(&chunk), states, encoding)?
                    .raw_payload
                    .len();
            }
            let elapsed = start.elapsed();
            println!(
                "{ids:?}: {:.0} ns per flat chunk, {} payload bytes",
                elapsed.as_nanos() as f64 / f64::from(n),
                bytes / n as usize
            );
        }
        Ok(())
    }
}
