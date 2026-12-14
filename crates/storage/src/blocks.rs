use std::collections::HashMap;

use lesslands_world::block_states::{
    BlockState, BlockStates, MAX_PROPERTIES, MAX_STRING_LEN, PropertyValue, UNKNOWN_BLOCK,
};
use lesslands_world::{BlockIdMode, StateId};

use crate::bytes::{Reader, put_u8, put_u16};

const TAG_BYTE: u8 = 1;
const TAG_SHORT: u8 = 2;
const TAG_INT: u8 = 3;
const TAG_STRING: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolved {
    Exact(StateId),
    ByName(StateId),
    Unknown(StateId),
}

impl Resolved {
    pub const fn id(self) -> StateId {
        match self {
            Self::Exact(id) | Self::ByName(id) | Self::Unknown(id) => id,
        }
    }

    pub const fn is_exact(self) -> bool {
        matches!(self, Self::Exact(_))
    }
}

#[derive(Debug)]
pub struct Blocks {
    air: StateId,
    unknown: StateId,
    keys: Vec<Box<[u8]>>,
    by_key: HashMap<Box<[u8]>, StateId>,
    by_name: HashMap<Box<str>, StateId>,
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    let len = u16::try_from(s.len()).unwrap_or(u16::MAX);
    put_u16(out, len);
    out.extend_from_slice(s.as_bytes().get(..usize::from(len)).unwrap_or_default());
}

pub fn encode_key(state: &BlockState) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    put_str(&mut out, &state.name);
    let mut props: Vec<&(Box<str>, PropertyValue)> = state.properties.iter().collect();
    props.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    put_u8(&mut out, u8::try_from(props.len()).unwrap_or(u8::MAX));
    for (key, value) in props {
        put_str(&mut out, key);
        match value {
            PropertyValue::Byte(v) => {
                put_u8(&mut out, TAG_BYTE);
                put_u8(&mut out, *v);
            }
            PropertyValue::Short(v) => {
                put_u8(&mut out, TAG_SHORT);
                out.extend_from_slice(&v.to_le_bytes());
            }
            PropertyValue::Int(v) => {
                put_u8(&mut out, TAG_INT);
                out.extend_from_slice(&v.to_le_bytes());
            }
            PropertyValue::String(v) => {
                put_u8(&mut out, TAG_STRING);
                put_str(&mut out, v);
            }
        }
    }
    out
}

fn string<'a>(r: &mut Reader<'a>, min: usize) -> Option<&'a [u8]> {
    let len = usize::from(r.u16()?);
    if len < min || len > MAX_STRING_LEN {
        return None;
    }
    r.take(len)
}

pub fn read_key<'a>(r: &mut Reader<'a>) -> Option<(&'a [u8], &'a [u8])> {
    let mut whole = r.clone();
    let name = string(r, 1)?;
    let count = usize::from(r.u8()?);
    if count > MAX_PROPERTIES {
        return None;
    }
    for _ in 0..count {
        string(r, 1)?;
        match r.u8()? {
            TAG_BYTE => {
                r.take(1)?;
            }
            TAG_SHORT => {
                r.take(2)?;
            }
            TAG_INT => {
                r.take(4)?;
            }
            TAG_STRING => {
                string(r, 0)?;
            }
            _ => return None,
        }
    }
    let used = whole.remaining().checked_sub(r.remaining())?;
    Some((whole.take(used)?, name))
}

impl Blocks {
    pub fn new(states: &BlockStates) -> Self {
        let count = u32::try_from(states.len()).unwrap_or(u32::MAX);
        let mut keys = Vec::with_capacity(states.len());
        let mut by_key = HashMap::with_capacity(states.len());
        let mut by_name: HashMap<Box<str>, StateId> = HashMap::new();
        for n in 0..count {
            let Some(id) = states.from_network_id(n, BlockIdMode::Sequential) else {
                break;
            };
            let Some(state) = states.state(id) else {
                break;
            };
            let key: Box<[u8]> = encode_key(state).into();
            by_key.entry(key.clone()).or_insert(id);
            keys.push(key);
            if let Some(default) = states.default_state(&state.name) {
                by_name.entry(state.name.clone()).or_insert(default);
            }
        }
        let air = states.air();
        let unknown = states.default_state(UNKNOWN_BLOCK).unwrap_or(air);
        Self {
            air,
            unknown,
            keys,
            by_key,
            by_name,
        }
    }

    pub const fn air(&self) -> StateId {
        self.air
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn key(&self, id: StateId) -> Option<&[u8]> {
        self.keys
            .get(usize::try_from(id.get()).ok()?)
            .map(AsRef::as_ref)
    }

    pub fn resolve(&self, key: &[u8], name: &[u8]) -> Resolved {
        if let Some(&id) = self.by_key.get(key) {
            return Resolved::Exact(id);
        }
        std::str::from_utf8(name)
            .ok()
            .and_then(|n| self.by_name.get(n))
            .map_or(Resolved::Unknown(self.unknown), |&id| Resolved::ByName(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn every_vanilla_state_resolves_to_itself() -> TestResult {
        let states = BlockStates::vanilla()?;
        let blocks = Blocks::new(&states);
        assert_eq!(blocks.len(), states.len());
        for n in 0..u32::try_from(states.len())? {
            let id = states
                .from_network_id(n, BlockIdMode::Sequential)
                .ok_or("id")?;
            let key = blocks.key(id).ok_or("key")?;
            let mut r = Reader::new(key);
            let (read, name) = read_key(&mut r).ok_or("read")?;
            assert!(r.is_empty());
            assert_eq!(read, key);
            assert_eq!(blocks.resolve(read, name), Resolved::Exact(id));
        }
        Ok(())
    }

    #[test]
    fn unknown_states_fall_back_by_name_then_to_unknown() -> TestResult {
        let states = BlockStates::vanilla()?;
        let blocks = Blocks::new(&states);
        let odd = BlockState {
            name: "minecraft:stone".into(),
            properties: vec![("made_up".into(), PropertyValue::Int(3))],
            version: 0,
        };
        let key = encode_key(&odd);
        let (read, name) = read_key(&mut Reader::new(&key)).ok_or("read")?;
        assert_eq!(
            blocks.resolve(read, name),
            Resolved::ByName(states.default_state("minecraft:stone").ok_or("stone")?)
        );
        let gone = BlockState {
            name: "lesslands:gone".into(),
            properties: Vec::new(),
            version: 0,
        };
        let key = encode_key(&gone);
        let (read, name) = read_key(&mut Reader::new(&key)).ok_or("read")?;
        let unknown = blocks.resolve(read, name);
        assert!(matches!(unknown, Resolved::Unknown(_)));
        assert_eq!(
            states.state(unknown.id()).map(|s| &*s.name),
            Some(UNKNOWN_BLOCK)
        );
        Ok(())
    }

    #[test]
    fn malformed_keys_are_refused() {
        for bad in [
            &[][..],
            &[0, 0, 0][..],
            &[1, 0, b'a'][..],
            &[1, 0, b'a', 1, 1, 0, b'k', 9][..],
            &[1, 0, b'a', 33][..],
            &[1, 1][..],
        ] {
            assert_eq!(read_key(&mut Reader::new(bad)), None, "{bad:?}");
        }
        let ok = [1, 0, b'a', 1, 1, 0, b'k', 8, 0, 0];
        assert!(read_key(&mut Reader::new(&ok)).is_some());
    }
}
