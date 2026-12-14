use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use lesslands_types::{BlockPos, ChunkPos};

use crate::blocks::Blocks;
use crate::chunk::{Decoded, decode_record};
use crate::meta::{MetaError, WorldMeta, sync_dir, valid_generator, valid_settings};
use crate::region::{RegionError, RegionFile, RegionPos, Write};

pub const REGION_DIR: &str = "region";
pub const PLAYERS_DIR: &str = "players";
pub const LOCK_FILE: &str = "session.lock";
pub const DEFAULT_MAX_OPEN: usize = 64;
pub const MAX_OPEN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warn,
    Error,
}

pub type Log = Arc<dyn Fn(Severity, &str) + Send + Sync>;

pub fn silent() -> Log {
    Arc::new(|_, _| {})
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub seed: i64,
    pub generator: String,
    pub generator_settings: String,
    pub generator_version: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub max_open: usize,
    pub level: u8,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_open: DEFAULT_MAX_OPEN,
            level: crate::chunk::DEFAULT_LEVEL,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    Created,
    Existing { previous_version: u32 },
}

#[derive(Debug)]
pub enum StoreError {
    Io(PathBuf, io::Error),
    Locked(PathBuf),
    Meta(MetaError),
    Identity(&'static str),
    Mismatch {
        field: &'static str,
        world: String,
        config: String,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Locked(path) => write!(
                f,
                "{} is in use by another server; stop it or choose another world folder",
                path.display()
            ),
            Self::Meta(e) => e.fmt(f),
            Self::Identity(what) => write!(f, "invalid {what}"),
            Self::Mismatch {
                field,
                world,
                config,
            } => write!(
                f,
                "the world was created with {field} {world} but the configuration asks for {config}"
            ),
        }
    }
}

impl std::error::Error for StoreError {}

#[derive(Debug)]
pub enum DiskError {
    Corrupt(String),
    Io(io::Error),
}

impl fmt::Display for DiskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt(why) => write!(f, "corrupt: {why}"),
            Self::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for DiskError {}

impl From<RegionError> for DiskError {
    fn from(e: RegionError) -> Self {
        match e {
            RegionError::Io(io) if io.kind() != io::ErrorKind::UnexpectedEof => Self::Io(io),
            other => Self::Corrupt(other.to_string()),
        }
    }
}

struct Open {
    stamp: u64,
    file: RegionFile<File>,
}

pub struct WorldStore {
    root: PathBuf,
    regions: PathBuf,
    _lock: File,
    meta: WorldMeta,
    blocks: Arc<Blocks>,
    options: Options,
    open: HashMap<RegionPos, Open>,
    clock: u64,
    log: Log,
}

impl fmt::Debug for WorldStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorldStore")
            .field("root", &self.root)
            .field("meta", &self.meta)
            .field("open", &self.open.len())
            .finish()
    }
}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |e| StoreError::Io(path.to_owned(), e)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl WorldStore {
    pub fn open(
        root: &Path,
        identity: &Identity,
        spawn: BlockPos,
        blocks: Arc<Blocks>,
        options: Options,
        log: Log,
    ) -> Result<(Self, Opened), StoreError> {
        if !valid_generator(&identity.generator) {
            return Err(StoreError::Identity("generator name"));
        }
        if !valid_settings(&identity.generator_settings) {
            return Err(StoreError::Identity("generator settings"));
        }
        let regions = root.join(REGION_DIR);
        fs::create_dir_all(&regions).map_err(io_at(&regions))?;
        let players = root.join(PLAYERS_DIR);
        fs::create_dir_all(&players).map_err(io_at(&players))?;
        let lock_path = root.join(LOCK_FILE);
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(io_at(&lock_path))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(StoreError::Locked(root.to_owned())),
            Err(TryLockError::Error(e)) => return Err(StoreError::Io(lock_path, e)),
        }
        let (meta, opened) = match WorldMeta::read(root).map_err(StoreError::Meta)? {
            None => {
                let meta = WorldMeta {
                    seed: identity.seed,
                    generator: identity.generator.clone(),
                    generator_settings: identity.generator_settings.clone(),
                    generator_version: identity.generator_version,
                    spawn,
                };
                meta.write(root).map_err(io_at(root))?;
                (meta, Opened::Created)
            }
            Some(mut meta) => {
                if meta.generator != identity.generator {
                    return Err(StoreError::Mismatch {
                        field: "generator",
                        world: format!("\"{}\"", meta.generator),
                        config: format!("\"{}\"", identity.generator),
                    });
                }
                if meta.seed != identity.seed {
                    return Err(StoreError::Mismatch {
                        field: "seed",
                        world: meta.seed.to_string(),
                        config: identity.seed.to_string(),
                    });
                }
                if meta.generator_settings != identity.generator_settings {
                    return Err(StoreError::Mismatch {
                        field: "generator settings",
                        world: format!("\"{}\"", meta.generator_settings),
                        config: format!("\"{}\"", identity.generator_settings),
                    });
                }
                let previous_version = meta.generator_version;
                if previous_version != identity.generator_version {
                    meta.generator_version = identity.generator_version;
                    meta.write(root).map_err(io_at(root))?;
                }
                (meta, Opened::Existing { previous_version })
            }
        };
        Ok((
            Self {
                root: root.to_owned(),
                regions,
                _lock: lock,
                meta,
                blocks,
                options: Options {
                    max_open: options.max_open.clamp(1, MAX_OPEN),
                    level: options.level.min(10),
                },
                open: HashMap::new(),
                clock: 0,
                log,
            },
            opened,
        ))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn meta(&self) -> &WorldMeta {
        &self.meta
    }

    pub fn blocks(&self) -> &Arc<Blocks> {
        &self.blocks
    }

    pub fn options(&self) -> Options {
        self.options
    }

    pub fn open_regions(&self) -> usize {
        self.open.len()
    }

    fn path(&self, pos: RegionPos) -> PathBuf {
        self.regions.join(pos.file_name())
    }

    fn quarantine(&self, path: &Path, why: &RegionError) -> Result<(), DiskError> {
        let mut aside = path.as_os_str().to_owned();
        aside.push(format!(".broken-{}", unix_now()));
        fs::rename(path, &aside).map_err(DiskError::Io)?;
        (self.log)(
            Severity::Error,
            &format!(
                "{}: {why}; moved to {} and starting the region again",
                path.display(),
                PathBuf::from(&aside).display()
            ),
        );
        Ok(())
    }

    fn create(&self, pos: RegionPos) -> Result<RegionFile<File>, DiskError> {
        let path = self.path(pos);
        let mut temp = path.as_os_str().to_owned();
        temp.push(".tmp");
        let temp = PathBuf::from(temp);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temp)
            .map_err(DiskError::Io)?;
        drop(RegionFile::create(file, pos)?);
        fs::rename(&temp, &path).map_err(DiskError::Io)?;
        sync_dir(&self.regions).map_err(DiskError::Io)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .map_err(DiskError::Io)?;
        Ok(RegionFile::open(file, pos)?)
    }

    fn region(
        &mut self,
        pos: RegionPos,
        create: bool,
    ) -> Result<Option<&mut RegionFile<File>>, DiskError> {
        self.clock = self.clock.wrapping_add(1);
        if !self.open.contains_key(&pos) {
            let path = self.path(pos);
            let found = match OpenOptions::new().read(true).write(true).open(&path) {
                Ok(file) => match RegionFile::open(file, pos) {
                    Ok(region) => {
                        if region.damaged() {
                            (self.log)(
                                Severity::Warn,
                                &format!(
                                    "{}: one of its two tables is damaged (interrupted save or disk corruption); using table generation {}",
                                    path.display(),
                                    region.table().generation
                                ),
                            );
                        }
                        if region.lost() > 0 {
                            (self.log)(
                                Severity::Error,
                                &format!(
                                    "{}: {} record(s) lie past the end of the file and are lost",
                                    path.display(),
                                    region.lost()
                                ),
                            );
                        }
                        Some(region)
                    }
                    Err(e) if e.is_corruption() => {
                        self.quarantine(&path, &e)?;
                        None
                    }
                    Err(e) => return Err(e.into()),
                },
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(DiskError::Io(e)),
            };
            let region = match found {
                Some(region) => region,
                None if create => self.create(pos)?,
                None => return Ok(None),
            };
            while self.open.len() >= self.options.max_open {
                let Some(oldest) = self
                    .open
                    .iter()
                    .min_by_key(|(_, o)| o.stamp)
                    .map(|(p, _)| *p)
                else {
                    break;
                };
                self.open.remove(&oldest);
            }
            self.open.insert(
                pos,
                Open {
                    stamp: self.clock,
                    file: region,
                },
            );
        }
        let clock = self.clock;
        Ok(self.open.get_mut(&pos).map(|o| {
            o.stamp = clock;
            &mut o.file
        }))
    }

    pub fn load(&mut self, pos: ChunkPos) -> Result<Option<Decoded>, DiskError> {
        let Some(region) = self.region(RegionPos::of(pos), false)? else {
            return Ok(None);
        };
        let Some(record) = region.read(pos)? else {
            return Ok(None);
        };
        decode_record(&record, pos, &self.blocks)
            .map(Some)
            .map_err(|e| DiskError::Corrupt(e.to_string()))
    }

    pub fn stored_version(&mut self, pos: ChunkPos) -> Result<Option<u32>, DiskError> {
        Ok(self
            .region(RegionPos::of(pos), false)?
            .and_then(|r| r.entry(pos))
            .map(|e| e.version))
    }

    pub fn commit(&mut self, region: RegionPos, records: &[Write<'_>]) -> Result<(), DiskError> {
        if records.is_empty() {
            return Ok(());
        }
        let file = self
            .region(region, true)?
            .ok_or_else(|| DiskError::Io(io::Error::other("region file missing")))?;
        let result = file.commit(records);
        if result.is_err() {
            self.open.remove(&region);
        }
        Ok(result?)
    }
}
