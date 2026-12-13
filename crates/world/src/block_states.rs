use std::collections::HashMap;
use std::fmt;

pub const VANILLA_BLOCK_STATES: &[u8] = include_bytes!("../../../data/block_states.nbt");

pub const MAX_DATA_LEN: usize = 32 * 1024 * 1024;
pub const MAX_STATES: usize = 65_536;
pub const MAX_PROPERTIES: usize = 32;
pub const MAX_STRING_LEN: usize = 256;

pub const UNKNOWN_BLOCK: &str = "minecraft:unknown";
pub const UNKNOWN_BLOCK_HASH: u32 = 0xffff_fffe;

pub const NON_SOLID_BLOCKS: &[&str] = &[
    "minecraft:air",
    "minecraft:structure_void",
    "minecraft:water",
    "minecraft:flowing_water",
    "minecraft:lava",
    "minecraft:flowing_lava",
    "minecraft:short_grass",
    "minecraft:tall_grass",
    "minecraft:fern",
    "minecraft:large_fern",
    "minecraft:deadbush",
    "minecraft:dandelion",
    "minecraft:poppy",
    "minecraft:torch",
    "minecraft:redstone_wire",
    "minecraft:rail",
    "minecraft:fire",
    "minecraft:portal",
    "minecraft:end_portal",
];

const TAG_END: u8 = 0;
const TAG_BYTE: u8 = 1;
const TAG_SHORT: u8 = 2;
const TAG_INT: u8 = 3;
const TAG_STRING: u8 = 8;
const TAG_COMPOUND: u8 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StateId(pub(crate) u32);

impl StateId {
    pub const fn get(self) -> u32 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlockIdMode {
    #[default]
    Hashes,
    Sequential,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PropertyValue {
    Byte(u8),
    Short(i16),
    Int(i32),
    String(Box<str>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockState {
    pub name: Box<str>,
    pub properties: Vec<(Box<str>, PropertyValue)>,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockStatesError {
    TooLarge(usize),
    UnexpectedEnd,
    VarIntTooLong,
    StringTooLong(u32),
    InvalidUtf8,
    UnexpectedTag(u8),
    UnknownField,
    DuplicateField,
    MissingField(&'static str),
    TooManyProperties,
    TooManyStates,
    DuplicateState,
    HashCollision(u32),
    MissingAir,
}

impl fmt::Display for BlockStatesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge(n) => write!(f, "block state data of {n} bytes exceeds {MAX_DATA_LEN}"),
            Self::UnexpectedEnd => f.write_str("block state data ends early"),
            Self::VarIntTooLong => f.write_str("varint too long"),
            Self::StringTooLong(n) => write!(f, "string of {n} bytes exceeds {MAX_STRING_LEN}"),
            Self::InvalidUtf8 => f.write_str("invalid utf-8"),
            Self::UnexpectedTag(t) => write!(f, "unexpected nbt tag {t}"),
            Self::UnknownField => f.write_str("unknown field in block state"),
            Self::DuplicateField => f.write_str("duplicate field in block state"),
            Self::MissingField(name) => write!(f, "block state lacks {name}"),
            Self::TooManyProperties => {
                write!(f, "block state has more than {MAX_PROPERTIES} properties")
            }
            Self::TooManyStates => write!(f, "more than {MAX_STATES} block states"),
            Self::DuplicateState => f.write_str("duplicate block state"),
            Self::HashCollision(h) => write!(f, "block hash collision on {h:#010x}"),
            Self::MissingAir => f.write_str("no minecraft:air state"),
        }
    }
}

impl std::error::Error for BlockStatesError {}

struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn u8(&mut self) -> Result<u8, BlockStatesError> {
        let (&b, tail) = self
            .rest
            .split_first()
            .ok_or(BlockStatesError::UnexpectedEnd)?;
        self.rest = tail;
        Ok(b)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], BlockStatesError> {
        let head = self.rest.get(..n).ok_or(BlockStatesError::UnexpectedEnd)?;
        self.rest = self.rest.get(n..).unwrap_or_default();
        Ok(head)
    }

    fn var_u32(&mut self) -> Result<u32, BlockStatesError> {
        let mut value = 0u32;
        for i in 0..5u32 {
            let b = self.u8()?;
            if i == 4 && b & 0xF0 != 0 {
                return Err(BlockStatesError::VarIntTooLong);
            }
            value |= u32::from(b & 0x7F) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(BlockStatesError::VarIntTooLong)
    }

    fn var_i32(&mut self) -> Result<i32, BlockStatesError> {
        let v = self.var_u32()?;
        Ok(((v >> 1) as i32) ^ -((v & 1) as i32))
    }

    fn i16_le(&mut self) -> Result<i16, BlockStatesError> {
        let b = self.take(2)?;
        let mut out = [0u8; 2];
        out.copy_from_slice(b);
        Ok(i16::from_le_bytes(out))
    }

    fn string(&mut self) -> Result<&'a str, BlockStatesError> {
        let len = self.var_u32()?;
        let n = usize::try_from(len)
            .ok()
            .filter(|&n| n <= MAX_STRING_LEN)
            .ok_or(BlockStatesError::StringTooLong(len))?;
        std::str::from_utf8(self.take(n)?).map_err(|_| BlockStatesError::InvalidUtf8)
    }
}

fn read_properties(c: &mut Cursor<'_>) -> Result<Vec<(Box<str>, PropertyValue)>, BlockStatesError> {
    let mut props: Vec<(Box<str>, PropertyValue)> = Vec::new();
    loop {
        let tag = c.u8()?;
        if tag == TAG_END {
            break;
        }
        if props.len() >= MAX_PROPERTIES {
            return Err(BlockStatesError::TooManyProperties);
        }
        let key = c.string()?;
        let value = match tag {
            TAG_BYTE => PropertyValue::Byte(c.u8()?),
            TAG_SHORT => PropertyValue::Short(c.i16_le()?),
            TAG_INT => PropertyValue::Int(c.var_i32()?),
            TAG_STRING => PropertyValue::String(c.string()?.into()),
            other => return Err(BlockStatesError::UnexpectedTag(other)),
        };
        if props.iter().any(|(k, _)| &**k == key) {
            return Err(BlockStatesError::DuplicateField);
        }
        props.push((key.into(), value));
    }
    props.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    Ok(props)
}

fn read_state(c: &mut Cursor<'_>) -> Result<BlockState, BlockStatesError> {
    match c.u8()? {
        TAG_COMPOUND => {}
        other => return Err(BlockStatesError::UnexpectedTag(other)),
    }
    c.string()?;
    let mut name = None;
    let mut properties = None;
    let mut version = None;
    loop {
        let tag = c.u8()?;
        if tag == TAG_END {
            break;
        }
        let field = c.string()?;
        let duplicate = match (field, tag) {
            ("name", TAG_STRING) => name.replace(Box::<str>::from(c.string()?)).is_some(),
            ("states", TAG_COMPOUND) => properties.replace(read_properties(c)?).is_some(),
            ("version", TAG_INT) => version.replace(c.var_i32()?).is_some(),
            ("name" | "states" | "version", other) => {
                return Err(BlockStatesError::UnexpectedTag(other));
            }
            _ => return Err(BlockStatesError::UnknownField),
        };
        if duplicate {
            return Err(BlockStatesError::DuplicateField);
        }
    }
    Ok(BlockState {
        name: name.ok_or(BlockStatesError::MissingField("name"))?,
        properties: properties.ok_or(BlockStatesError::MissingField("states"))?,
        version: version.ok_or(BlockStatesError::MissingField("version"))?,
    })
}

pub fn parse_block_states(data: &[u8]) -> Result<Vec<BlockState>, BlockStatesError> {
    if data.len() > MAX_DATA_LEN {
        return Err(BlockStatesError::TooLarge(data.len()));
    }
    let mut c = Cursor { rest: data };
    let mut states = Vec::new();
    while !c.rest.is_empty() {
        if states.len() >= MAX_STATES {
            return Err(BlockStatesError::TooManyStates);
        }
        states.push(read_state(&mut c)?);
    }
    Ok(states)
}

pub fn fnv1_64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h: u64, &b| {
        h.wrapping_mul(0x0000_0100_0000_01b3) ^ u64::from(b)
    })
}

pub fn fnv1a_32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5, |h: u32, &b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

fn push_le_string(out: &mut Vec<u8>, s: &str) {
    let len = u16::try_from(s.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(s.as_bytes().get(..usize::from(len)).unwrap_or_default());
}

pub fn network_hash(state: &BlockState, scratch: &mut Vec<u8>) -> u32 {
    if &*state.name == UNKNOWN_BLOCK {
        return UNKNOWN_BLOCK_HASH;
    }
    scratch.clear();
    scratch.extend_from_slice(&[TAG_COMPOUND, 0, 0, TAG_STRING]);
    push_le_string(scratch, "name");
    push_le_string(scratch, &state.name);
    scratch.push(TAG_COMPOUND);
    push_le_string(scratch, "states");
    let mut props: Vec<&(Box<str>, PropertyValue)> = state.properties.iter().collect();
    props.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    for (key, value) in props {
        let tag = match value {
            PropertyValue::Byte(_) => TAG_BYTE,
            PropertyValue::Short(_) => TAG_SHORT,
            PropertyValue::Int(_) => TAG_INT,
            PropertyValue::String(_) => TAG_STRING,
        };
        scratch.push(tag);
        push_le_string(scratch, key);
        match value {
            PropertyValue::Byte(v) => scratch.push(*v),
            PropertyValue::Short(v) => scratch.extend_from_slice(&v.to_le_bytes()),
            PropertyValue::Int(v) => scratch.extend_from_slice(&v.to_le_bytes()),
            PropertyValue::String(v) => push_le_string(scratch, v),
        }
    }
    scratch.extend_from_slice(&[TAG_END, TAG_END]);
    fnv1a_32(scratch)
}

#[derive(Debug)]
pub struct BlockStates {
    states: Vec<BlockState>,
    hashes: Vec<u32>,
    by_hash: HashMap<u32, StateId>,
    by_name: HashMap<Box<str>, Vec<StateId>>,
    air: StateId,
}

impl BlockStates {
    pub fn vanilla() -> Result<Self, BlockStatesError> {
        Self::from_nbt(VANILLA_BLOCK_STATES)
    }

    pub fn from_nbt(data: &[u8]) -> Result<Self, BlockStatesError> {
        Self::from_states(parse_block_states(data)?)
    }

    pub fn from_states(mut states: Vec<BlockState>) -> Result<Self, BlockStatesError> {
        if states.len() > MAX_STATES {
            return Err(BlockStatesError::TooManyStates);
        }
        states.sort_by_cached_key(|s| fnv1_64(s.name.as_bytes()));
        let mut hashes = Vec::with_capacity(states.len());
        let mut by_hash = HashMap::with_capacity(states.len());
        let mut by_name: HashMap<Box<str>, Vec<StateId>> = HashMap::new();
        let mut scratch = Vec::with_capacity(256);
        for (i, state) in states.iter().enumerate() {
            let id = StateId(u32::try_from(i).map_err(|_| BlockStatesError::TooManyStates)?);
            let hash = network_hash(state, &mut scratch);
            if by_hash.insert(hash, id).is_some() {
                let same = by_name.get(&state.name).is_some_and(|ids| {
                    ids.iter().any(|&o| states.get(o.0 as usize) == Some(state))
                });
                return Err(if same {
                    BlockStatesError::DuplicateState
                } else {
                    BlockStatesError::HashCollision(hash)
                });
            }
            hashes.push(hash);
            by_name.entry(state.name.clone()).or_default().push(id);
        }
        let air = by_name
            .get("minecraft:air")
            .and_then(|ids| ids.first().copied())
            .ok_or(BlockStatesError::MissingAir)?;
        Ok(Self {
            states,
            hashes,
            by_hash,
            by_name,
            air,
        })
    }

    pub fn len(&self) -> usize {
        self.states.len()
    }

    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    pub fn air(&self) -> StateId {
        self.air
    }

    pub fn state(&self, id: StateId) -> Option<&BlockState> {
        self.states.get(id.0 as usize)
    }

    pub fn network_id(&self, id: StateId, mode: BlockIdMode) -> Option<u32> {
        match mode {
            BlockIdMode::Sequential => (self.states.len() > id.0 as usize).then_some(id.0),
            BlockIdMode::Hashes => self.hashes.get(id.0 as usize).copied(),
        }
    }

    pub fn from_network_id(&self, network_id: u32, mode: BlockIdMode) -> Option<StateId> {
        match mode {
            BlockIdMode::Sequential => {
                (self.states.len() > network_id as usize).then_some(StateId(network_id))
            }
            BlockIdMode::Hashes => self.by_hash.get(&network_id).copied(),
        }
    }

    pub fn find(&self, name: &str, properties: &[(&str, PropertyValue)]) -> Option<StateId> {
        self.by_name.get(name)?.iter().copied().find(|&id| {
            self.state(id).is_some_and(|s| {
                s.properties.len() == properties.len()
                    && properties
                        .iter()
                        .all(|(k, v)| s.properties.iter().any(|(sk, sv)| &**sk == *k && sv == v))
            })
        })
    }

    pub fn default_state(&self, name: &str) -> Option<StateId> {
        self.by_name.get(name)?.first().copied()
    }

    pub fn is_solid(&self, id: StateId) -> bool {
        self.state(id)
            .is_some_and(|s| !NON_SOLID_BLOCKS.contains(&&*s.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    static VANILLA: LazyLock<Result<BlockStates, BlockStatesError>> =
        LazyLock::new(BlockStates::vanilla);

    fn vanilla() -> Result<&'static BlockStates, BlockStatesError> {
        VANILLA.as_ref().map_err(Clone::clone)
    }

    fn b(v: u8) -> PropertyValue {
        PropertyValue::Byte(v)
    }

    fn i(v: i32) -> PropertyValue {
        PropertyValue::Int(v)
    }

    fn s(v: &str) -> PropertyValue {
        PropertyValue::String(v.into())
    }

    #[test]
    fn fnv_reference_values() {
        assert_eq!(fnv1a_32(b""), 0x811c_9dc5);
        assert_eq!(fnv1a_32(b"a"), 0xe40c_292c);
        assert_eq!(fnv1_64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1_64(b"a"), 0xaf63_bd4c_8601_b7be);
    }

    #[test]
    fn vanilla_data_loads() -> TestResult {
        let states = vanilla()?;
        assert_eq!(states.len(), 25_047);
        assert!(
            states
                .state(states.air())
                .is_some_and(|s| &*s.name == "minecraft:air")
        );
        Ok(())
    }

    #[test]
    fn solidity_comes_from_the_block_name() -> TestResult {
        let states = vanilla()?;
        assert!(!states.is_solid(states.air()));
        for name in [
            "minecraft:bedrock",
            "minecraft:dirt",
            "minecraft:grass_block",
        ] {
            let id = states.default_state(name).ok_or(name)?;
            assert!(states.is_solid(id), "{name}");
        }
        for name in [
            "minecraft:water",
            "minecraft:short_grass",
            "minecraft:torch",
        ] {
            let id = states.default_state(name).ok_or(name)?;
            assert!(!states.is_solid(id), "{name}");
        }
        assert!(!states.is_solid(StateId(u32::MAX)));
        Ok(())
    }

    #[test]
    fn known_ids_from_cloudburst_data() -> TestResult {
        let states = vanilla()?;
        type Case = (&'static str, Vec<(&'static str, PropertyValue)>, u32, u32);
        let cases: [Case; 12] = [
            ("minecraft:air", vec![], 19_888, 0xdbf4_4120),
            (
                "minecraft:bedrock",
                vec![("infiniburn_bit", b(0))],
                20_764,
                0xf5ac_7cfb,
            ),
            (
                "minecraft:bedrock",
                vec![("infiniburn_bit", b(1))],
                20_765,
                0xb6c5_c9b0,
            ),
            ("minecraft:dirt", vec![], 15_657, 0x824e_ef86),
            ("minecraft:grass_block", vec![], 17_307, 0xde31_28b4),
            ("minecraft:stone", vec![], 3_524, 0x8031_0e21),
            (
                "minecraft:blue_candle",
                vec![("candles", i(0)), ("lit", b(0))],
                2,
                0x40e3_1aaf,
            ),
            (
                "minecraft:blue_candle",
                vec![("lit", b(0)), ("candles", i(2))],
                4,
                0xfb88_9bf1,
            ),
            (
                "minecraft:oak_log",
                vec![("pillar_axis", s("x"))],
                2_103,
                0xf253_cad8,
            ),
            (
                "minecraft:oak_stairs",
                vec![
                    ("weirdo_direction", i(2)),
                    ("upside_down_bit", b(0)),
                    ("minecraft:corner", s("none")),
                ],
                2_063,
                0x0007_1a01,
            ),
            ("minecraft:unknown", vec![], 11_977, UNKNOWN_BLOCK_HASH),
            ("minecraft:cyan_terracotta", vec![], 0, 0x3a0b_8f85),
        ];
        for (name, props, seq, hash) in cases {
            let id = states.find(name, &props).ok_or(name)?;
            assert_eq!(
                states.network_id(id, BlockIdMode::Sequential),
                Some(seq),
                "{name}"
            );
            assert_eq!(
                states.network_id(id, BlockIdMode::Hashes),
                Some(hash),
                "{name}"
            );
            assert_eq!(states.from_network_id(hash, BlockIdMode::Hashes), Some(id));
            assert_eq!(
                states.from_network_id(seq, BlockIdMode::Sequential),
                Some(id)
            );
        }
        Ok(())
    }

    #[test]
    fn unknown_network_ids_are_rejected() -> TestResult {
        let states = vanilla()?;
        assert_eq!(
            states.from_network_id(25_047, BlockIdMode::Sequential),
            None
        );
        assert_eq!(states.from_network_id(0, BlockIdMode::Hashes), None);
        assert_eq!(states.find("minecraft:bedrock", &[]), None);
        assert_eq!(states.find("minecraft:nope", &[]), None);
        Ok(())
    }

    fn state_bytes(fields: &[(u8, &str, &[u8])]) -> Vec<u8> {
        let mut out = vec![TAG_COMPOUND, 0];
        for (tag, name, payload) in fields {
            out.push(*tag);
            out.push(name.len() as u8);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(payload);
        }
        out.push(TAG_END);
        out
    }

    fn air_bytes() -> Vec<u8> {
        state_bytes(&[
            (TAG_STRING, "name", b"\x0dminecraft:air"),
            (TAG_COMPOUND, "states", &[TAG_END]),
            (TAG_INT, "version", &[2]),
        ])
    }

    #[test]
    fn parser_rejects_malformed_input() {
        let ok = air_bytes();
        assert_eq!(parse_block_states(&ok).map(|v| v.len()), Ok(1));
        for n in 1..ok.len() {
            assert!(parse_block_states(ok.get(..n).unwrap_or_default()).is_err());
        }
        let missing = state_bytes(&[(TAG_STRING, "name", b"\x01a")]);
        assert_eq!(
            parse_block_states(&missing),
            Err(BlockStatesError::MissingField("states"))
        );
        let extra = state_bytes(&[(TAG_INT, "other", &[0])]);
        assert_eq!(
            parse_block_states(&extra),
            Err(BlockStatesError::UnknownField)
        );
        let wrong_tag = state_bytes(&[(TAG_INT, "name", &[0])]);
        assert_eq!(
            parse_block_states(&wrong_tag),
            Err(BlockStatesError::UnexpectedTag(TAG_INT))
        );
        let long = state_bytes(&[(TAG_STRING, "name", &[0xFF, 0xFF, 0xFF, 0xFF, 0x0F])]);
        assert_eq!(
            parse_block_states(&long),
            Err(BlockStatesError::StringTooLong(u32::MAX))
        );
        let nested = state_bytes(&[(TAG_COMPOUND, "states", &[TAG_COMPOUND, 1, b'k', TAG_END])]);
        assert_eq!(
            parse_block_states(&nested),
            Err(BlockStatesError::UnexpectedTag(TAG_COMPOUND))
        );
        let mut many = vec![];
        for n in 0..=MAX_PROPERTIES {
            many.extend_from_slice(&[
                TAG_BYTE,
                3,
                b'k',
                b'0' + (n / 10) as u8,
                b'0' + (n % 10) as u8,
                0,
            ]);
        }
        many.push(TAG_END);
        let too_many = state_bytes(&[(TAG_COMPOUND, "states", &many)]);
        assert_eq!(
            parse_block_states(&too_many),
            Err(BlockStatesError::TooManyProperties)
        );
    }

    #[test]
    fn registry_rejects_duplicates_and_missing_air() {
        let mut twice = air_bytes();
        twice.extend_from_slice(&air_bytes());
        assert_eq!(
            BlockStates::from_nbt(&twice).map(|s| s.len()),
            Err(BlockStatesError::DuplicateState)
        );
        let no_air = state_bytes(&[
            (TAG_STRING, "name", b"\x01a"),
            (TAG_COMPOUND, "states", &[TAG_END]),
            (TAG_INT, "version", &[2]),
        ]);
        assert_eq!(
            BlockStates::from_nbt(&no_air).map(|s| s.len()),
            Err(BlockStatesError::MissingAir)
        );
    }
}
