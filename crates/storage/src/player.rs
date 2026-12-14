use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::bytes::{Reader, put_u8, put_u16, put_u32, put_u64};
use crate::crc::crc32;

pub const MAGIC: [u8; 8] = *b"LSPLAYER";
pub const VERSION: u16 = 1;
pub const EXTENSION: &str = "lsp";
pub const MAX_FILE_LEN: usize = 64 * 1024;
pub const MAX_SECTIONS: usize = 32;
pub const MAX_NAME_LEN: usize = 256;
pub const HOTBAR_SLOTS: u8 = 9;
pub const MAIN_SLOTS: u8 = 36;
pub const ARMOR_SLOTS: u8 = 4;
pub const SLOT_OFFHAND: u8 = MAIN_SLOTS + ARMOR_SLOTS;
pub const SLOT_CURSOR: u8 = SLOT_OFFHAND + 1;
pub const SLOTS: u8 = SLOT_CURSOR + 1;

pub const TAG_BODY: u16 = 1;
pub const TAG_VITALS: u16 = 2;
pub const TAG_MODE: u16 = 3;
pub const TAG_INVENTORY: u16 = 4;

const BODY_LEN: usize = 25;
const VITALS_LEN: usize = 18;
const MODE_LEN: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SavedBody {
    pub dimension: u8,
    pub position: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub head_yaw: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SavedVitals {
    pub health: f32,
    pub absorption: f32,
    pub food: u8,
    pub saturation: f32,
    pub exhaustion: f32,
    pub alive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedItem {
    pub slot: u8,
    pub name: String,
    pub count: u8,
    pub damage: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerData {
    pub body: SavedBody,
    pub vitals: SavedVitals,
    pub game_mode: u8,
    pub held: u8,
    pub items: Vec<SavedItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerFile {
    pub saved_at: u64,
    pub data: PlayerData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerError {
    TooLarge(usize),
    Truncated(&'static str),
    Magic,
    Version(u16),
    Reserved,
    Checksum,
    Xuid { expected: u64, found: u64 },
    TooManySections(usize),
    DuplicateSection(u16),
    MissingSection(u16),
    Trailing(&'static str),
    Life(u8),
    HeldSlot(u8),
    TooManyItems(usize),
    Slot(u8),
    Name,
    Count(u8),
}

impl fmt::Display for PlayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge(n) => write!(f, "{n} bytes exceed {MAX_FILE_LEN}"),
            Self::Truncated(what) => write!(f, "truncated {what}"),
            Self::Magic => f.write_str("not a Lesslands player file"),
            Self::Version(v) => write!(f, "player file version {v} is not supported"),
            Self::Reserved => f.write_str("reserved header field is set"),
            Self::Checksum => f.write_str("checksum mismatch"),
            Self::Xuid { expected, found } => {
                write!(
                    f,
                    "file of player {found} found where {expected} was expected"
                )
            }
            Self::TooManySections(n) => write!(f, "{n} sections exceed {MAX_SECTIONS}"),
            Self::DuplicateSection(tag) => write!(f, "section {tag} appears twice"),
            Self::MissingSection(tag) => write!(f, "section {tag} is missing"),
            Self::Trailing(what) => write!(f, "trailing bytes after {what}"),
            Self::Life(v) => write!(f, "life state {v} is neither dead nor alive"),
            Self::HeldSlot(s) => write!(f, "held slot {s} is not a hotbar slot"),
            Self::TooManyItems(n) => write!(f, "{n} items exceed {SLOTS} slots"),
            Self::Slot(s) => write!(f, "slot {s} is out of range or out of order"),
            Self::Name => f.write_str("invalid item name"),
            Self::Count(c) => write!(f, "item count {c}"),
        }
    }
}

impl std::error::Error for PlayerError {}

pub fn valid_item_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_:.-/".contains(&b))
}

fn put_f32(out: &mut Vec<u8>, v: f32) {
    put_u32(out, v.to_bits());
}

fn f32_at(r: &mut Reader<'_>) -> Option<f32> {
    r.u32().map(f32::from_bits)
}

fn section(out: &mut Vec<u8>, tag: u16, body: &[u8]) {
    put_u16(out, tag);
    put_u32(out, u32::try_from(body.len()).unwrap_or(u32::MAX));
    out.extend_from_slice(body);
}

fn encode_inventory(data: &PlayerData) -> Result<Vec<u8>, PlayerError> {
    if data.held >= HOTBAR_SLOTS {
        return Err(PlayerError::HeldSlot(data.held));
    }
    if data.items.len() > usize::from(SLOTS) {
        return Err(PlayerError::TooManyItems(data.items.len()));
    }
    let mut items: Vec<&SavedItem> = data.items.iter().collect();
    items.sort_by_key(|i| i.slot);
    let mut out = Vec::with_capacity(2 + items.len() * 24);
    put_u8(&mut out, data.held);
    put_u8(&mut out, u8::try_from(items.len()).unwrap_or(u8::MAX));
    let mut previous: Option<u8> = None;
    for item in items {
        if item.slot >= SLOTS || previous.is_some_and(|p| p >= item.slot) {
            return Err(PlayerError::Slot(item.slot));
        }
        previous = Some(item.slot);
        if !valid_item_name(&item.name) {
            return Err(PlayerError::Name);
        }
        if item.count == 0 {
            return Err(PlayerError::Count(item.count));
        }
        put_u8(&mut out, item.slot);
        put_u16(&mut out, u16::try_from(item.name.len()).unwrap_or(u16::MAX));
        out.extend_from_slice(item.name.as_bytes());
        put_u8(&mut out, item.count);
        put_u16(&mut out, item.damage);
    }
    Ok(out)
}

pub fn encode(xuid: u64, saved_at: u64, data: &PlayerData) -> Result<Vec<u8>, PlayerError> {
    let inventory = encode_inventory(data)?;
    let mut body = Vec::with_capacity(BODY_LEN);
    put_u8(&mut body, data.body.dimension);
    for v in data.body.position {
        put_f32(&mut body, v);
    }
    put_f32(&mut body, data.body.pitch);
    put_f32(&mut body, data.body.yaw);
    put_f32(&mut body, data.body.head_yaw);
    let v = &data.vitals;
    let mut vitals = Vec::with_capacity(VITALS_LEN);
    put_f32(&mut vitals, v.health);
    put_f32(&mut vitals, v.absorption);
    put_u8(&mut vitals, v.food);
    put_f32(&mut vitals, v.saturation);
    put_f32(&mut vitals, v.exhaustion);
    put_u8(&mut vitals, u8::from(v.alive));

    let mut out = Vec::with_capacity(64 + BODY_LEN + VITALS_LEN + inventory.len());
    out.extend_from_slice(&MAGIC);
    put_u16(&mut out, VERSION);
    put_u16(&mut out, 0);
    put_u64(&mut out, xuid);
    put_u64(&mut out, saved_at);
    put_u16(&mut out, 4);
    section(&mut out, TAG_BODY, &body);
    section(&mut out, TAG_VITALS, &vitals);
    section(&mut out, TAG_MODE, &[data.game_mode]);
    section(&mut out, TAG_INVENTORY, &inventory);
    let crc = crc32(&out);
    put_u32(&mut out, crc);
    if out.len() > MAX_FILE_LEN {
        return Err(PlayerError::TooLarge(out.len()));
    }
    Ok(out)
}

fn exact<'a>(body: &'a [u8], len: usize, what: &'static str) -> Result<Reader<'a>, PlayerError> {
    match body.len().cmp(&len) {
        std::cmp::Ordering::Less => Err(PlayerError::Truncated(what)),
        std::cmp::Ordering::Greater => Err(PlayerError::Trailing(what)),
        std::cmp::Ordering::Equal => Ok(Reader::new(body)),
    }
}

fn decode_body(body: &[u8]) -> Result<SavedBody, PlayerError> {
    let mut r = exact(body, BODY_LEN, "body")?;
    let t = PlayerError::Truncated("body");
    let dimension = r.u8().ok_or_else(|| t.clone())?;
    let mut position = [0.0f32; 3];
    for v in &mut position {
        *v = f32_at(&mut r).ok_or_else(|| t.clone())?;
    }
    Ok(SavedBody {
        dimension,
        position,
        pitch: f32_at(&mut r).ok_or_else(|| t.clone())?,
        yaw: f32_at(&mut r).ok_or_else(|| t.clone())?,
        head_yaw: f32_at(&mut r).ok_or(t)?,
    })
}

fn decode_vitals(body: &[u8]) -> Result<SavedVitals, PlayerError> {
    let mut r = exact(body, VITALS_LEN, "vitals")?;
    let t = PlayerError::Truncated("vitals");
    let health = f32_at(&mut r).ok_or_else(|| t.clone())?;
    let absorption = f32_at(&mut r).ok_or_else(|| t.clone())?;
    let food = r.u8().ok_or_else(|| t.clone())?;
    let saturation = f32_at(&mut r).ok_or_else(|| t.clone())?;
    let exhaustion = f32_at(&mut r).ok_or_else(|| t.clone())?;
    let alive = match r.u8().ok_or(t)? {
        0 => false,
        1 => true,
        other => return Err(PlayerError::Life(other)),
    };
    Ok(SavedVitals {
        health,
        absorption,
        food,
        saturation,
        exhaustion,
        alive,
    })
}

fn decode_inventory(body: &[u8]) -> Result<(u8, Vec<SavedItem>), PlayerError> {
    let t = PlayerError::Truncated("inventory");
    let mut r = Reader::new(body);
    let held = r.u8().ok_or_else(|| t.clone())?;
    if held >= HOTBAR_SLOTS {
        return Err(PlayerError::HeldSlot(held));
    }
    let count = usize::from(r.u8().ok_or_else(|| t.clone())?);
    if count > usize::from(SLOTS) {
        return Err(PlayerError::TooManyItems(count));
    }
    let mut items = Vec::with_capacity(count);
    let mut previous: Option<u8> = None;
    for _ in 0..count {
        let slot = r.u8().ok_or_else(|| t.clone())?;
        if slot >= SLOTS || previous.is_some_and(|p| p >= slot) {
            return Err(PlayerError::Slot(slot));
        }
        previous = Some(slot);
        let len = usize::from(r.u16().ok_or_else(|| t.clone())?);
        if len == 0 || len > MAX_NAME_LEN {
            return Err(PlayerError::Name);
        }
        let name = std::str::from_utf8(r.take(len).ok_or_else(|| t.clone())?)
            .ok()
            .filter(|n| valid_item_name(n))
            .ok_or(PlayerError::Name)?
            .to_owned();
        let count = r.u8().ok_or_else(|| t.clone())?;
        if count == 0 {
            return Err(PlayerError::Count(count));
        }
        let damage = r.u16().ok_or_else(|| t.clone())?;
        items.push(SavedItem {
            slot,
            name,
            count,
            damage,
        });
    }
    if !r.is_empty() {
        return Err(PlayerError::Trailing("inventory"));
    }
    Ok((held, items))
}

pub fn decode(bytes: &[u8], xuid: u64) -> Result<PlayerFile, PlayerError> {
    if bytes.len() > MAX_FILE_LEN {
        return Err(PlayerError::TooLarge(bytes.len()));
    }
    let split = bytes
        .len()
        .checked_sub(4)
        .ok_or(PlayerError::Truncated("header"))?;
    let (body, tail) = bytes
        .split_at_checked(split)
        .ok_or(PlayerError::Truncated("header"))?;
    let mut r = Reader::new(body);
    if r.take(MAGIC.len()) != Some(&MAGIC[..]) {
        return Err(PlayerError::Magic);
    }
    let stored = <[u8; 4]>::try_from(tail).map_err(|_| PlayerError::Truncated("checksum"))?;
    if crc32(body) != u32::from_le_bytes(stored) {
        return Err(PlayerError::Checksum);
    }
    let t = PlayerError::Truncated("header");
    let version = r.u16().ok_or_else(|| t.clone())?;
    if version != VERSION {
        return Err(PlayerError::Version(version));
    }
    if r.u16().ok_or_else(|| t.clone())? != 0 {
        return Err(PlayerError::Reserved);
    }
    let found = r.u64().ok_or_else(|| t.clone())?;
    if found != xuid {
        return Err(PlayerError::Xuid {
            expected: xuid,
            found,
        });
    }
    let saved_at = r.u64().ok_or_else(|| t.clone())?;
    let count = usize::from(r.u16().ok_or(t)?);
    if count > MAX_SECTIONS {
        return Err(PlayerError::TooManySections(count));
    }
    let (mut body, mut vitals, mut mode, mut inventory) = (None, None, None, None);
    for _ in 0..count {
        let tag = r.u16().ok_or(PlayerError::Truncated("section"))?;
        let len = usize::try_from(r.u32().ok_or(PlayerError::Truncated("section"))?)
            .unwrap_or(usize::MAX);
        let content = r.take(len).ok_or(PlayerError::Truncated("section"))?;
        let slot = match tag {
            TAG_BODY => &mut body,
            TAG_VITALS => &mut vitals,
            TAG_MODE => &mut mode,
            TAG_INVENTORY => &mut inventory,
            _ => continue,
        };
        if slot.replace(content).is_some() {
            return Err(PlayerError::DuplicateSection(tag));
        }
    }
    if !r.is_empty() {
        return Err(PlayerError::Trailing("sections"));
    }
    let body = decode_body(body.ok_or(PlayerError::MissingSection(TAG_BODY))?)?;
    let vitals = decode_vitals(vitals.ok_or(PlayerError::MissingSection(TAG_VITALS))?)?;
    let mut mode = exact(
        mode.ok_or(PlayerError::MissingSection(TAG_MODE))?,
        MODE_LEN,
        "game mode",
    )?;
    let game_mode = mode.u8().ok_or(PlayerError::Truncated("game mode"))?;
    let (held, items) =
        decode_inventory(inventory.ok_or(PlayerError::MissingSection(TAG_INVENTORY))?)?;
    Ok(PlayerFile {
        saved_at,
        data: PlayerData {
            body,
            vitals,
            game_mode,
            held,
            items,
        },
    })
}

pub fn file_name(xuid: u64) -> String {
    format!("{xuid}.{EXTENSION}")
}

pub fn path(dir: &Path, xuid: u64) -> PathBuf {
    dir.join(file_name(xuid))
}

pub fn read(dir: &Path, xuid: u64) -> io::Result<Option<Vec<u8>>> {
    let file = match File::open(path(dir, xuid)) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE_LEN as u64 + 1).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

pub fn write(dir: &Path, xuid: u64, bytes: &[u8]) -> io::Result<()> {
    let target = path(dir, xuid);
    let temp = dir.join(format!("{}.tmp", file_name(xuid)));
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, &target)
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn set_aside(dir: &Path, xuid: u64, unix: u64) -> io::Result<PathBuf> {
    let from = path(dir, xuid);
    let base = format!("{}.broken-{unix}", file_name(xuid));
    let mut aside = dir.join(&base);
    for n in 1..16 {
        if !aside.exists() {
            break;
        }
        aside = dir.join(format!("{base}-{n}"));
    }
    fs::rename(&from, &aside)?;
    Ok(aside)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use proptest::test_runner::Config;

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn sample() -> PlayerData {
        PlayerData {
            body: SavedBody {
                dimension: 0,
                position: [12.5, -59.0, -3.25],
                pitch: 10.0,
                yaw: -45.0,
                head_yaw: -40.0,
            },
            vitals: SavedVitals {
                health: 15.0,
                absorption: 2.0,
                food: 17,
                saturation: 3.5,
                exhaustion: 1.25,
                alive: true,
            },
            game_mode: 0,
            held: 3,
            items: vec![
                SavedItem {
                    slot: 0,
                    name: "minecraft:diamond_pickaxe".into(),
                    count: 1,
                    damage: 12,
                },
                SavedItem {
                    slot: 7,
                    name: "minecraft:dirt".into(),
                    count: 40,
                    damage: 0,
                },
                SavedItem {
                    slot: 36,
                    name: "minecraft:iron_helmet".into(),
                    count: 1,
                    damage: 0,
                },
                SavedItem {
                    slot: SLOT_OFFHAND,
                    name: "minecraft:shield".into(),
                    count: 1,
                    damage: 0,
                },
            ],
        }
    }

    #[test]
    fn round_trip_and_every_flip_or_cut_is_caught() -> TestResult {
        let data = sample();
        let bytes = encode(42, 1_765_600_000, &data)?;
        let file = decode(&bytes, 42)?;
        assert_eq!(file.data, data);
        assert_eq!(file.saved_at, 1_765_600_000);
        for i in 0..bytes.len() {
            let mut bad = bytes.clone();
            if let Some(b) = bad.get_mut(i) {
                *b ^= 0x04;
            }
            assert!(decode(&bad, 42).is_err(), "flip at {i}");
            assert!(decode(bytes.get(..i).unwrap_or_default(), 42).is_err());
        }
        Ok(())
    }

    #[test]
    fn a_file_belongs_to_one_player() -> TestResult {
        let bytes = encode(42, 0, &sample())?;
        assert_eq!(
            decode(&bytes, 43),
            Err(PlayerError::Xuid {
                expected: 43,
                found: 42
            })
        );
        Ok(())
    }

    fn rewrap(sections: &[(u16, Vec<u8>)], count: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC);
        put_u16(&mut out, VERSION);
        put_u16(&mut out, 0);
        put_u64(&mut out, 9);
        put_u64(&mut out, 0);
        put_u16(&mut out, count);
        for (tag, body) in sections {
            section(&mut out, *tag, body);
        }
        let crc = crc32(&out);
        put_u32(&mut out, crc);
        out
    }

    fn sections_of(bytes: &[u8]) -> Vec<(u16, Vec<u8>)> {
        let mut r = Reader::new(
            bytes
                .get(30..bytes.len().saturating_sub(4))
                .unwrap_or_default(),
        );
        let mut out = Vec::new();
        while let (Some(tag), Some(len)) = (r.u16(), r.u32()) {
            let body = r.take(len as usize).unwrap_or_default().to_vec();
            out.push((tag, body));
        }
        out
    }

    #[test]
    fn unknown_sections_are_skipped_and_known_ones_are_checked() -> TestResult {
        let bytes = encode(9, 0, &sample())?;
        let mut sections = sections_of(&bytes);
        assert_eq!(sections.len(), 4);
        sections.push((77, vec![1, 2, 3]));
        assert_eq!(decode(&rewrap(&sections, 5), 9)?.data, sample());
        let mut twice = sections.clone();
        twice.push((TAG_MODE, vec![0]));
        assert_eq!(
            decode(&rewrap(&twice, 6), 9),
            Err(PlayerError::DuplicateSection(TAG_MODE))
        );
        let missing: Vec<_> = sections
            .iter()
            .filter(|(t, _)| *t != TAG_VITALS)
            .cloned()
            .collect();
        assert_eq!(
            decode(&rewrap(&missing, 4), 9),
            Err(PlayerError::MissingSection(TAG_VITALS))
        );
        assert_eq!(
            decode(&rewrap(&sections, 4), 9),
            Err(PlayerError::Trailing("sections"))
        );
        assert_eq!(
            decode(&rewrap(&sections, 40), 9),
            Err(PlayerError::TooManySections(40))
        );
        let mut long_mode = sections.clone();
        if let Some((_, body)) = long_mode.iter_mut().find(|(t, _)| *t == TAG_MODE) {
            body.push(0);
        }
        assert_eq!(
            decode(&rewrap(&long_mode, 5), 9),
            Err(PlayerError::Trailing("game mode"))
        );
        Ok(())
    }

    #[test]
    fn inventories_are_canonical_and_bounded() -> TestResult {
        let mut data = sample();
        data.items.reverse();
        let sorted = decode(&encode(1, 0, &data)?, 1)?.data;
        assert_eq!(sorted, sample());
        let mut twice = sample();
        twice.items.push(SavedItem {
            slot: 7,
            name: "minecraft:stone".into(),
            count: 1,
            damage: 0,
        });
        assert_eq!(encode(1, 0, &twice), Err(PlayerError::Slot(7)));
        let mut bad = sample();
        bad.held = 9;
        assert_eq!(encode(1, 0, &bad), Err(PlayerError::HeldSlot(9)));
        let mut bad = sample();
        if let Some(item) = bad.items.first_mut() {
            item.name = "Minecraft:Dirt".into();
        }
        assert_eq!(encode(1, 0, &bad), Err(PlayerError::Name));
        let mut bad = sample();
        if let Some(item) = bad.items.first_mut() {
            item.slot = SLOTS;
        }
        assert!(encode(1, 0, &bad).is_err());
        let mut full = sample();
        full.items = (0..SLOTS)
            .map(|slot| SavedItem {
                slot,
                name: format!("minecraft:{}", "x".repeat(MAX_NAME_LEN - 10)),
                count: 64,
                damage: u16::MAX,
            })
            .collect();
        let bytes = encode(1, 0, &full)?;
        assert!(bytes.len() <= MAX_FILE_LEN);
        assert_eq!(decode(&bytes, 1)?.data, full);
        Ok(())
    }

    #[test]
    fn files_are_replaced_atomically_and_set_aside() -> TestResult {
        let dir = std::env::temp_dir().join(format!("lesslands-player-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        assert_eq!(read(&dir, 5)?, None);
        let first = encode(5, 1, &sample())?;
        write(&dir, 5, &first)?;
        let mut changed = sample();
        changed.held = 8;
        let second = encode(5, 2, &changed)?;
        write(&dir, 5, &second)?;
        assert_eq!(read(&dir, 5)?, Some(second));
        assert!(!dir.join("5.lsp.tmp").exists());
        fs::write(path(&dir, 5), vec![0u8; MAX_FILE_LEN + 100])?;
        let big = read(&dir, 5)?.unwrap_or_default();
        assert_eq!(big.len(), MAX_FILE_LEN + 1);
        assert_eq!(
            decode(&big, 5),
            Err(PlayerError::TooLarge(MAX_FILE_LEN + 1))
        );
        let aside = set_aside(&dir, 5, 77)?;
        assert_eq!(aside, dir.join("5.lsp.broken-77"));
        fs::write(path(&dir, 5), b"junk")?;
        assert_eq!(set_aside(&dir, 5, 77)?, dir.join("5.lsp.broken-77-1"));
        assert_eq!(read(&dir, 5)?, None);
        fs::remove_dir_all(&dir)?;
        Ok(())
    }

    fn config(cases: u32) -> Config {
        Config {
            cases,
            failure_persistence: None,
            ..Config::default()
        }
    }

    fn name() -> impl Strategy<Value = String> {
        "[a-z0-9_:./-]{1,40}"
    }

    fn data() -> impl Strategy<Value = PlayerData> {
        let finite = -3.0e7f32..3.0e7f32;
        (
            (
                any::<u8>(),
                [finite.clone(), finite.clone(), finite.clone()],
                (finite.clone(), finite.clone(), finite),
            ),
            (
                any::<f32>(),
                any::<f32>(),
                any::<u8>(),
                any::<f32>(),
                any::<f32>(),
                any::<bool>(),
            ),
            any::<u8>(),
            0u8..HOTBAR_SLOTS,
            prop::collection::btree_map(0u8..SLOTS, (name(), 1u8..=255, any::<u16>()), 0..=42),
        )
            .prop_map(|(body, vitals, game_mode, held, items)| PlayerData {
                body: SavedBody {
                    dimension: body.0,
                    position: body.1,
                    pitch: body.2.0,
                    yaw: body.2.1,
                    head_yaw: body.2.2,
                },
                vitals: SavedVitals {
                    health: vitals.0,
                    absorption: vitals.1,
                    food: vitals.2,
                    saturation: vitals.3,
                    exhaustion: vitals.4,
                    alive: vitals.5,
                },
                game_mode,
                held,
                items: items
                    .into_iter()
                    .map(|(slot, (name, count, damage))| SavedItem {
                        slot,
                        name,
                        count,
                        damage,
                    })
                    .collect(),
            })
    }

    proptest! {
        #![proptest_config(config(512))]

        #[test]
        fn storage_player_round_trips(d in data(), xuid in any::<u64>(), at in any::<u64>()) {
            let bytes = encode(xuid, at, &d).map_err(|e| TestCaseError::fail(e.to_string()))?;
            prop_assert!(bytes.len() <= MAX_FILE_LEN);
            let file = decode(&bytes, xuid).map_err(|e| TestCaseError::fail(e.to_string()))?;
            prop_assert_eq!(file.saved_at, at);
            let again = encode(xuid, at, &file.data).map_err(|e| TestCaseError::fail(e.to_string()))?;
            prop_assert_eq!(&again, &bytes);
            prop_assert_eq!(file.data.items, d.items);
            prop_assert_eq!(file.data.body.position.map(f32::to_bits), d.body.position.map(f32::to_bits));
            prop_assert_eq!(file.data.vitals.health.to_bits(), d.vitals.health.to_bits());
        }

        #[test]
        fn storage_player_arbitrary_bytes_never_panic(
            data in prop::collection::vec(any::<u8>(), 0..2048),
            xuid in any::<u64>(),
        ) {
            if let Ok(file) = decode(&data, xuid) {
                let again = encode(xuid, file.saved_at, &file.data)
                    .map_err(|e| TestCaseError::fail(e.to_string()))?;
                prop_assert!(decode(&again, xuid).is_ok());
            }
        }

        #[test]
        fn storage_player_damaged_files_never_decode_to_other_data(
            d in data(),
            flips in prop::collection::vec((any::<usize>(), 1u8..=255), 1..4),
            cut in prop::option::of(any::<usize>()),
        ) {
            let bytes = encode(7, 0, &d).map_err(|e| TestCaseError::fail(e.to_string()))?;
            let mut bad = bytes.clone();
            for (at, mask) in flips {
                let i = at % bad.len();
                if let Some(b) = bad.get_mut(i) {
                    *b ^= mask;
                }
            }
            if let Some(c) = cut {
                bad.truncate(c % bad.len());
            }
            if bad != bytes {
                prop_assert!(decode(&bad, 7).is_err());
            }
        }
    }
}
