use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use lesslands_types::BlockPos;

use crate::bytes::{Reader, put_i32, put_i64, put_u8, put_u16, put_u32};
use crate::crc::crc32;

pub const META_FILE: &str = "level.lsw";
pub const MAGIC: [u8; 8] = *b"LSWORLD\0";
pub const VERSION: u16 = 1;
pub const MAX_GENERATOR_LEN: usize = 64;
pub const MAX_SETTINGS_LEN: usize = 4096;
pub const MAX_FILE_LEN: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldMeta {
    pub seed: i64,
    pub generator: String,
    pub generator_settings: String,
    pub generator_version: u32,
    pub spawn: BlockPos,
}

#[derive(Debug)]
pub enum MetaError {
    Io(PathBuf, io::Error),
    TooLarge(usize),
    Truncated,
    Magic,
    Version(u16),
    Checksum,
    Generator,
    Settings,
    Trailing,
}

impl fmt::Display for MetaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::TooLarge(n) => write!(f, "{n} bytes exceed {MAX_FILE_LEN}"),
            Self::Truncated => f.write_str("truncated world metadata"),
            Self::Magic => f.write_str("not a Lesslands world metadata file"),
            Self::Version(v) => write!(f, "world metadata version {v} is not supported"),
            Self::Checksum => f.write_str("world metadata checksum mismatch"),
            Self::Generator => f.write_str("invalid generator name"),
            Self::Settings => f.write_str("invalid generator settings"),
            Self::Trailing => f.write_str("trailing bytes after the world metadata"),
        }
    }
}

impl std::error::Error for MetaError {}

pub fn valid_generator(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_GENERATOR_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_:.-/".contains(&b))
}

pub fn valid_settings(settings: &str) -> bool {
    settings.len() <= MAX_SETTINGS_LEN && !settings.chars().any(char::is_control)
}

impl WorldMeta {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.generator_settings.len());
        out.extend_from_slice(&MAGIC);
        put_u16(&mut out, VERSION);
        put_u16(&mut out, 0);
        put_i64(&mut out, self.seed);
        put_u32(&mut out, self.generator_version);
        put_i32(&mut out, self.spawn.x);
        put_i32(&mut out, self.spawn.y);
        put_i32(&mut out, self.spawn.z);
        let generator = self.generator.as_bytes();
        put_u8(&mut out, u8::try_from(generator.len()).unwrap_or(u8::MAX));
        out.extend_from_slice(generator.get(..usize::from(u8::MAX)).unwrap_or(generator));
        let settings = self.generator_settings.as_bytes();
        put_u16(&mut out, u16::try_from(settings.len()).unwrap_or(u16::MAX));
        out.extend_from_slice(settings.get(..usize::from(u16::MAX)).unwrap_or(settings));
        let crc = crc32(&out);
        put_u32(&mut out, crc);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, MetaError> {
        if bytes.len() > MAX_FILE_LEN {
            return Err(MetaError::TooLarge(bytes.len()));
        }
        let split = bytes.len().checked_sub(4).ok_or(MetaError::Truncated)?;
        let (body, tail) = bytes.split_at_checked(split).ok_or(MetaError::Truncated)?;
        let mut r = Reader::new(body);
        if r.take(MAGIC.len()) != Some(&MAGIC[..]) {
            return Err(MetaError::Magic);
        }
        let stored = <[u8; 4]>::try_from(tail).map_err(|_| MetaError::Truncated)?;
        if crc32(body) != u32::from_le_bytes(stored) {
            return Err(MetaError::Checksum);
        }
        let version = r.u16().ok_or(MetaError::Truncated)?;
        if version != VERSION {
            return Err(MetaError::Version(version));
        }
        r.u16().ok_or(MetaError::Truncated)?;
        let seed = r.i64().ok_or(MetaError::Truncated)?;
        let generator_version = r.u32().ok_or(MetaError::Truncated)?;
        let spawn = BlockPos::new(
            r.i32().ok_or(MetaError::Truncated)?,
            r.i32().ok_or(MetaError::Truncated)?,
            r.i32().ok_or(MetaError::Truncated)?,
        );
        let len = usize::from(r.u8().ok_or(MetaError::Truncated)?);
        let generator = std::str::from_utf8(r.take(len).ok_or(MetaError::Truncated)?)
            .ok()
            .filter(|g| valid_generator(g))
            .ok_or(MetaError::Generator)?
            .to_owned();
        let len = usize::from(r.u16().ok_or(MetaError::Truncated)?);
        let generator_settings = std::str::from_utf8(r.take(len).ok_or(MetaError::Truncated)?)
            .ok()
            .filter(|s| valid_settings(s))
            .ok_or(MetaError::Settings)?
            .to_owned();
        if !r.is_empty() {
            return Err(MetaError::Trailing);
        }
        Ok(Self {
            seed,
            generator,
            generator_settings,
            generator_version,
            spawn,
        })
    }

    pub fn read(dir: &Path) -> Result<Option<Self>, MetaError> {
        let path = dir.join(META_FILE);
        let file = match File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(MetaError::Io(path, e)),
        };
        let mut bytes = Vec::new();
        file.take(MAX_FILE_LEN as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| MetaError::Io(path, e))?;
        Self::decode(&bytes).map(Some)
    }

    pub fn write(&self, dir: &Path) -> io::Result<()> {
        let path = dir.join(META_FILE);
        let temp = dir.join(format!("{META_FILE}.tmp"));
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temp)?;
        file.write_all(&self.encode())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &path)?;
        sync_dir(dir)
    }
}

pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> WorldMeta {
        WorldMeta {
            seed: -42,
            generator: "flat".into(),
            generator_settings: "minecraft:bedrock,2*minecraft:dirt".into(),
            generator_version: 1,
            spawn: BlockPos::new(0, -60, 0),
        }
    }

    #[test]
    fn round_trip_and_every_flip_is_caught() -> Result<(), MetaError> {
        let meta = sample();
        let bytes = meta.encode();
        assert_eq!(WorldMeta::decode(&bytes)?, meta);
        for i in 0..bytes.len() {
            let mut bad = bytes.clone();
            if let Some(b) = bad.get_mut(i) {
                *b ^= 0x10;
            }
            assert!(WorldMeta::decode(&bad).is_err(), "flip at {i}");
            assert!(WorldMeta::decode(bytes.get(..i).unwrap_or_default()).is_err());
        }
        Ok(())
    }

    #[test]
    fn writes_replace_the_file_atomically() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("lesslands-meta-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        assert!(WorldMeta::read(&dir)?.is_none());
        let mut meta = sample();
        meta.write(&dir)?;
        meta.generator_version = 2;
        meta.write(&dir)?;
        assert_eq!(WorldMeta::read(&dir)?, Some(meta));
        assert!(!dir.join(format!("{META_FILE}.tmp")).exists());
        fs::write(dir.join(META_FILE), b"LSWORLD\0junk")?;
        assert!(WorldMeta::read(&dir).is_err());
        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
