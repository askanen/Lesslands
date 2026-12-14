use std::fmt;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use lesslands_entity::{Caps, ClassCaps};
use lesslands_guard::GuardConfig;
use lesslands_sim::survival::Difficulty;
use lesslands_world::BlockIdMode;
use lesslands_worldgen::settings::{
    self as worldgen, MAX_CACHE_MIB, MAX_IN_FLIGHT, MAX_QUEUE, MAX_RADIUS_LIMIT, MAX_RATE,
    MAX_THREADS,
};

use crate::game::Mode;
use crate::game::logins::{self, LoginLimits};
use crate::toml::{self, Entry, ParseError, Value};

pub const FILE_NAME: &str = "lesslands.toml";
pub const MAX_PLAYERS: u32 = 1024;
pub const MIN_VIEW_DISTANCE: u32 = 2;
pub const MAX_VIEW_DISTANCE: u32 = 32;
pub const MAX_NAME_CHARS: usize = 64;
pub const MAX_ADVERTISED: usize = 16;
pub const MAX_FLAT_LAYERS: usize = 64;
pub const MAX_WORLD_HEIGHT: u32 = 384;
pub const MAX_PATH_LEN: usize = 512;
pub const MAX_ENTITIES: u32 = 1 << 20;
pub const DEFAULT_MAX_ENTITIES: u32 = 32_768;
pub const MAX_LEVEL_NAME: usize = 64;
pub const WORLDS_DIR: &str = "worlds";
pub const DEFAULT_AUTOSAVE_SECONDS: u32 = 60;
pub const MAX_AUTOSAVE_SECONDS: u32 = 86_400;
pub const MAX_REGION_FILES_OPEN: u32 = 4096;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub server: ServerSection,
    pub network: NetworkSection,
    pub world: WorldSection,
    pub worldgen: WorldgenSection,
    pub storage: StorageSection,
    pub paths: PathsSection,
    pub login: LoginSection,
    pub entities: EntitiesSection,
    pub guard: GuardConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntitiesSection {
    pub caps: Caps,
    pub max_entities: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSection {
    pub name: String,
    pub max_players: u32,
    pub view_distance: u32,
    pub game_mode: Mode,
    pub difficulty: Difficulty,
    pub keep_inventory: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkSection {
    pub bind: IpAddr,
    pub udp_port: u16,
    pub signaling_port: u16,
    pub advertise: Vec<SocketAddr>,
    pub allow_loopback: bool,
    pub compression_threshold: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatLayer {
    pub block: String,
    pub thickness: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GeneratorKind {
    #[default]
    Flat,
    Vanilla,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldSection {
    pub level_name: String,
    pub generator: GeneratorKind,
    pub seed: i64,
    pub radius_limit: u32,
    pub flat_layers: Vec<FlatLayer>,
    pub block_network_ids: BlockIdMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorldgenSection {
    pub threads: u32,
    pub cache_mib: u32,
    pub per_player_rate: u32,
    pub per_player_burst: u32,
    pub per_player_in_flight: u32,
    pub queue: u32,
}

impl Default for WorldgenSection {
    fn default() -> Self {
        Self {
            threads: 0,
            cache_mib: worldgen::DEFAULT_CACHE_MIB,
            per_player_rate: worldgen::DEFAULT_RATE,
            per_player_burst: worldgen::DEFAULT_BURST,
            per_player_in_flight: worldgen::DEFAULT_IN_FLIGHT,
            queue: bound(worldgen::DEFAULT_QUEUE),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageSection {
    pub path: Option<PathBuf>,
    pub autosave_seconds: u32,
    pub max_region_files_open: u32,
}

impl Default for StorageSection {
    fn default() -> Self {
        Self {
            path: None,
            autosave_seconds: DEFAULT_AUTOSAVE_SECONDS,
            max_region_files_open: 64,
        }
    }
}

impl Config {
    pub fn world_dir(&self, base: &Path) -> PathBuf {
        match &self.storage.path {
            Some(path) => self.resolve(base, path),
            None => base.join(WORLDS_DIR).join(&self.world.level_name),
        }
    }

    pub fn generator_settings(&self) -> String {
        match self.world.generator {
            GeneratorKind::Flat => join_layers(&self.world.flat_layers),
            GeneratorKind::Vanilla => String::new(),
        }
    }

    pub fn autosave(&self) -> Option<Duration> {
        (self.storage.autosave_seconds > 0)
            .then(|| Duration::from_secs(u64::from(self.storage.autosave_seconds)))
    }

    pub fn worldgen_settings(&self) -> worldgen::Settings {
        let g = &self.worldgen;
        let size = |n: u32| usize::try_from(n).unwrap_or(usize::MAX);
        worldgen::Settings {
            threads: size(g.threads),
            cache_bytes: size(g.cache_mib).saturating_mul(worldgen::MIB),
            per_player_rate: g.per_player_rate,
            per_player_burst: g.per_player_burst,
            per_player_in_flight: g.per_player_in_flight,
            queue: size(g.queue),
            radius_limit: self.world.radius_limit,
            ..worldgen::Settings::default()
        }
        .sanitized()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginSection {
    pub workers: u32,
    pub queue: u32,
    pub per_ip: u32,
    pub pending_per_address: u32,
    pub pending_per_account: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathsSection {
    pub identity_key: PathBuf,
    pub jwks: PathBuf,
    pub block_states: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server: ServerSection {
                name: "Lesslands".into(),
                max_players: 20,
                view_distance: 8,
                game_mode: Mode::Survival,
                difficulty: Difficulty::Normal,
                keep_inventory: false,
            },
            network: NetworkSection {
                bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                udp_port: 19132,
                signaling_port: 19132,
                advertise: Vec::new(),
                allow_loopback: false,
                compression_threshold: 256,
            },
            world: WorldSection {
                level_name: "world".into(),
                generator: GeneratorKind::Flat,
                seed: 0,
                radius_limit: worldgen::DEFAULT_RADIUS_LIMIT,
                flat_layers: vec![
                    FlatLayer {
                        block: "minecraft:bedrock".into(),
                        thickness: 1,
                    },
                    FlatLayer {
                        block: "minecraft:dirt".into(),
                        thickness: 2,
                    },
                    FlatLayer {
                        block: "minecraft:grass_block".into(),
                        thickness: 1,
                    },
                ],
                block_network_ids: BlockIdMode::Hashes,
            },
            worldgen: WorldgenSection::default(),
            storage: StorageSection::default(),
            paths: PathsSection {
                identity_key: "identity.key".into(),
                jwks: "jwks.json".into(),
                block_states: "data/block_states.nbt".into(),
            },
            login: {
                let l = LoginLimits::default();
                LoginSection {
                    workers: u32::try_from(l.workers).unwrap_or(0),
                    queue: u32::try_from(l.queue).unwrap_or(1),
                    per_ip: u32::try_from(l.per_ip).unwrap_or(1),
                    pending_per_address: u32::try_from(l.pending_per_address).unwrap_or(1),
                    pending_per_account: u32::try_from(l.pending_per_account).unwrap_or(1),
                }
            },
            entities: EntitiesSection {
                caps: Caps::default(),
                max_entities: DEFAULT_MAX_ENTITIES,
            },
            guard: GuardConfig::default(),
        }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Io(PathBuf, io::Error),
    Parse(PathBuf, ParseError),
    Value {
        path: PathBuf,
        line: usize,
        table: String,
        key: String,
        problem: String,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Parse(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Value {
                path,
                line,
                table,
                key,
                problem,
            } => write!(
                f,
                "{}: line {line}: [{table}] {key}: {problem}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for ConfigError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueError {
    pub line: usize,
    pub table: String,
    pub key: String,
    pub problem: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    Parse(ParseError),
    Value(ValueError),
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "{e}"),
            Self::Value(v) => write!(f, "line {}: [{}] {}: {}", v.line, v.table, v.key, v.problem),
        }
    }
}

impl Config {
    pub fn parse(input: &[u8]) -> Result<Self, Invalid> {
        let entries = toml::parse(input).map_err(Invalid::Parse)?;
        let mut config = Self::default();
        for entry in &entries {
            apply(&mut config, entry).map_err(|problem| {
                Invalid::Value(ValueError {
                    line: entry.line,
                    table: entry.table.clone(),
                    key: entry.key.clone(),
                    problem,
                })
            })?;
        }
        config.guard = config.guard.sanitized();
        if let Err(problem) = config.entities.caps.validate() {
            let last = entries.iter().rev().find(|e| e.table == "entities");
            return Err(Invalid::Value(ValueError {
                line: last.map_or(0, |e| e.line),
                table: "entities".into(),
                key: last.map_or_else(String::new, |e| e.key.clone()),
                problem: problem.into(),
            }));
        }
        Ok(config)
    }

    pub fn load_or_create(path: &Path) -> Result<(Self, bool), ConfigError> {
        match File::open(path) {
            Ok(file) => {
                let limit = u64::try_from(toml::MAX_FILE_LEN).unwrap_or(u64::MAX);
                let mut bytes = Vec::new();
                file.take(limit.saturating_add(1))
                    .read_to_end(&mut bytes)
                    .map_err(|e| ConfigError::Io(path.to_owned(), e))?;
                let config = Self::parse(&bytes).map_err(|e| match e {
                    Invalid::Parse(p) => ConfigError::Parse(path.to_owned(), p),
                    Invalid::Value(v) => ConfigError::Value {
                        path: path.to_owned(),
                        line: v.line,
                        table: v.table,
                        key: v.key,
                        problem: v.problem,
                    },
                })?;
                Ok((config, false))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let config = Self::default();
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .map_err(|e| ConfigError::Io(path.to_owned(), e))?;
                file.write_all(config.render().as_bytes())
                    .and_then(|()| file.sync_all())
                    .map_err(|e| ConfigError::Io(path.to_owned(), e))?;
                Ok((config, true))
            }
            Err(e) => Err(ConfigError::Io(path.to_owned(), e)),
        }
    }

    pub fn resolve(&self, base: &Path, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_owned()
        } else {
            base.join(path)
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let s = &self.server;
        let n = &self.network;
        let w = &self.world;
        let p = &self.paths;
        let g = &self.guard;
        let _ = write!(
            out,
            "# Lesslands configuration. Durations are in milliseconds.\n\
             \n\
             [server]\n\
             name = {}\n\
             max_players = {}\n\
             # Chunks, {MIN_VIEW_DISTANCE} to {MAX_VIEW_DISTANCE}.\n\
             view_distance = {}\n\
             # \"survival\" or \"creative\".\n\
             game_mode = {}\n\
             # \"peaceful\", \"easy\", \"normal\" or \"hard\".\n\
             difficulty = {}\n\
             # true: players keep their items when they die; false: the items drop where they died.\n\
             keep_inventory = {}\n\
             \n\
             [network]\n\
             bind = {}\n\
             udp_port = {}\n\
             signaling_port = {}\n\
             # Comma separated public addresses given to clients (ip or ip:port). Empty: detect.\n\
             advertise = {}\n\
             allow_loopback = {}\n\
             # Smallest batch in bytes that gets compressed. 0 disables compression.\n\
             compression_threshold = {}\n\
             \n\
             [world]\n\
             # Folder name of the world under {WORLDS_DIR}/, unless [storage] path is set.\n\
             level_name = {}\n\
             # \"flat\" or \"vanilla\" (terrain shape, water and biomes; no surface, caves fill with water).\n\
             # A saved world keeps its generator, seed and flat layers.\n\
             generator = {}\n\
             seed = {}\n\
             # Chunks from 0,0 along x or z past which nothing is generated, 1 to {MAX_RADIUS_LIMIT}.\n\
             radius_limit = {}\n\
             # Bottom to top, `count*block` repeats a layer.\n\
             flat_layers = {}\n\
             # \"hashes\" or \"sequential\".\n\
             block_network_ids = {}\n\
             \n\
             [paths]\n\
             # Relative paths start from the folder of this file.\n\
             identity_key = {}\n\
             jwks = {}\n\
             block_states = {}\n",
            quote(&s.name),
            s.max_players,
            s.view_distance,
            quote(match s.game_mode {
                Mode::Survival => "survival",
                Mode::Creative => "creative",
            }),
            quote(s.difficulty.name()),
            s.keep_inventory,
            quote(&n.bind.to_string()),
            n.udp_port,
            n.signaling_port,
            quote(&join_addresses(&n.advertise)),
            n.allow_loopback,
            n.compression_threshold,
            quote(&w.level_name),
            quote(match w.generator {
                GeneratorKind::Flat => "flat",
                GeneratorKind::Vanilla => "vanilla",
            }),
            w.seed,
            w.radius_limit,
            quote(&join_layers(&w.flat_layers)),
            quote(match w.block_network_ids {
                BlockIdMode::Hashes => "hashes",
                BlockIdMode::Sequential => "sequential",
            }),
            quote(&p.identity_key.to_string_lossy()),
            quote(&p.jwks.to_string_lossy()),
            quote(&p.block_states.to_string_lossy()),
        );
        let wg = &self.worldgen;
        let _ = write!(
            out,
            "\n[worldgen]\n\
             # Generation threads, 0 to {MAX_THREADS}. 0: a quarter of the cores, at least 1.\n\
             threads = {}\n\
             # Memory for recently generated chunks, in MiB, 0 to {MAX_CACHE_MIB}.\n\
             cache_mib = {}\n\
             # Chunks one player may have generated per second, and at once, 1 to {MAX_RATE}.\n\
             per_player_rate = {}\n\
             per_player_burst = {}\n\
             # Chunks one player may wait for at the same time, 1 to {MAX_IN_FLIGHT}.\n\
             per_player_in_flight = {}\n\
             # Chunks waiting for generation on the whole server, 1 to {MAX_QUEUE}. Past it, requests wait.\n\
             queue = {}\n",
            wg.threads,
            wg.cache_mib,
            wg.per_player_rate,
            wg.per_player_burst,
            wg.per_player_in_flight,
            wg.queue,
        );
        let st = &self.storage;
        let _ = write!(
            out,
            "\n[storage]\n\
             # World folder. Empty: {WORLDS_DIR}/<level_name> next to this file.\n\
             path = {}\n\
             # Seconds between saves of edited chunks, 0 to {MAX_AUTOSAVE_SECONDS}. 0: only on unload,\n\
             # save-all and stop.\n\
             autosave_seconds = {}\n\
             # Region files kept open at once, 1 to {MAX_REGION_FILES_OPEN}.\n\
             max_region_files_open = {}\n",
            quote(
                &st.path
                    .as_deref()
                    .map(Path::to_string_lossy)
                    .unwrap_or_default()
            ),
            st.autosave_seconds,
            st.max_region_files_open,
        );
        let l = &self.login;
        let _ = write!(
            out,
            "\n[login]\n\
             # Threads that verify logins, 0 to {}. 0: half the cores, at most {}.\n\
             workers = {}\n\
             # Logins waiting for or under verification, 1 to {}. Past it, logins are refused.\n\
             queue = {}\n\
             # Logins under verification from one address (IPv4, or IPv6 /64), 1 to {}.\n\
             per_ip = {}\n\
             # Connections not yet in game from one address (IPv4, or IPv6 /64), 1 to {}.\n\
             pending_per_address = {}\n\
             # Connections not yet in game for one Xbox account, 1 to {}.\n\
             pending_per_account = {}\n",
            logins::MAX_WORKERS,
            logins::AUTO_WORKERS_CAP,
            l.workers,
            logins::MAX_QUEUE,
            l.queue,
            logins::MAX_PER_IP,
            l.per_ip,
            logins::MAX_PENDING,
            l.pending_per_address,
            logins::MAX_PENDING,
            l.pending_per_account,
        );
        let _ = write!(
            out,
            "\n[guard]\n\
             # \"log\" or \"enforce\". \"log\": movement checks correct positions and log\n\
             # what would have been a kick; \"enforce\": they kick, and repeated kicks block the account.\n\
             movement = {}\n",
            quote(if g.movement.enforce { "enforce" } else { "log" }),
        );
        let b = &g.budgets;
        let _ = write!(
            out,
            "\n[guard.budgets]\n\
             packets_per_second = {}\n\
             packet_burst = {}\n\
             chunk_requests_per_second = {}\n\
             chunk_request_burst = {}\n\
             actions_per_tick = {}\n\
             # Bytes a connection may inflate per second, and at once. The burst must hold\n\
             # one Login (2 MiB); smaller values are raised to it.\n\
             inflate_bytes_per_second = {}\n\
             inflate_burst_bytes = {}\n\
             strike_interval_ms = {}\n\
             strike_window_ms = {}\n\
             strikes_to_kick = {}\n",
            b.packets_per_second,
            b.packet_burst,
            b.chunk_requests_per_second,
            b.chunk_request_burst,
            b.actions_per_tick,
            b.inflate_bytes_per_second,
            b.inflate_burst_bytes,
            b.strike_interval.as_millis(),
            b.strike_window.as_millis(),
            b.strikes_to_kick,
        );
        let l = &g.latency;
        let _ = write!(
            out,
            "\n[guard.latency]\n\
             # A spike is a round trip spike_ms above the player's recent median, or above ceiling_ms.\n\
             spike_ms = {}\n\
             ceiling_ms = {}\n\
             window_ms = {}\n\
             spikes_to_kick = {}\n",
            l.spike.as_millis(),
            l.ceiling.as_millis(),
            l.window.as_millis(),
            l.spikes_to_kick,
        );
        let r = &g.recidivism;
        let _ = write!(
            out,
            "\n[guard.recidivism]\n\
             # Kicks after login block the Xbox account, never the address.\n\
             kicks_to_block = {}\n\
             memory_ms = {}\n\
             block_duration_ms = {}\n\
             tracked_accounts = {}\n",
            r.kicks_to_block,
            r.memory.as_millis(),
            r.block_duration.as_millis(),
            r.tracked_accounts,
        );
        let m = &g.movement;
        let _ = write!(
            out,
            "\n[guard.movement_limits]\n\
             max_horizontal_speed = {}\n\
             max_teleport_distance = {}\n\
             max_abs_coordinate = {}\n\
             move_vector_limit = {}\n\
             pitch_limit = {}\n\
             max_ticks_ahead = {}\n\
             max_tick_lag = {}\n\
             max_tick_gap = {}\n\
             strike_window_ms = {}\n\
             strikes_to_kick = {}\n\
             correction_window_ms = {}\n\
             corrections_to_kick = {}\n\
             # Inputs this many ticks past one round trip after a correction are not corrected again.\n\
             correction_grace_ticks = {}\n\
             teleport_resend_ms = {}\n\
             teleport_timeout_ms = {}\n",
            float(m.max_horizontal_speed),
            float(m.max_teleport_distance),
            float(m.max_abs_coordinate),
            float(m.move_vector_limit),
            float(m.pitch_limit),
            m.max_ticks_ahead,
            m.max_tick_lag,
            m.max_tick_gap,
            m.strike_window.as_millis(),
            m.strikes_to_kick,
            m.correction_window.as_millis(),
            m.corrections_to_kick,
            m.correction_grace_ticks,
            m.teleport_resend.as_millis(),
            m.teleport_timeout.as_millis(),
        );
        let e = &self.entities;
        let _ = write!(
            out,
            "\n[entities]\n\
             # Item and experience orb caps per chunk. Past the soft cap only natural\n\
             # sources are refused; past the hard cap block drops merge or replace the\n\
             # oldest item and player drops stay in the inventory. Hard caps 1 to {}.\n\
             item_soft_cap = {}\n\
             item_hard_cap = {}\n\
             xp_soft_cap = {}\n\
             xp_hard_cap = {}\n\
             # A 3x3 chunk square holds at most this many times the cap, 1 to 9.\n\
             neighbourhood_factor = {}\n\
             # Entities in the whole server, 1 to {MAX_ENTITIES}.\n\
             max_entities = {}\n",
            ClassCaps::MAX,
            e.caps.item.soft,
            e.caps.item.hard,
            e.caps.xp.soft,
            e.caps.xp.hard,
            e.caps.neighbourhood_factor,
            e.max_entities,
        );
        let k = &g.blocks;
        let _ = write!(
            out,
            "\n[guard.blocks]\n\
             # Farthest block a player may break, from the eyes to the block centre.\n\
             reach = {}\n\
             creative_reach = {}\n",
            float(k.reach),
            float(k.creative_reach),
        );
        out
    }
}

fn float(value: f32) -> String {
    let short = format!("{value:?}");
    if short.parse::<f64>().is_ok_and(|v| v as f32 == value) {
        short
    } else {
        format!("{:?}", f64::from(value))
    }
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn join_addresses(addresses: &[SocketAddr]) -> String {
    addresses
        .iter()
        .map(SocketAddr::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn join_layers(layers: &[FlatLayer]) -> String {
    layers
        .iter()
        .map(|l| {
            if l.thickness == 1 {
                l.block.clone()
            } else {
                format!("{}*{}", l.thickness, l.block)
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn apply(config: &mut Config, entry: &Entry) -> Result<(), String> {
    let v = &entry.value;
    let c = config;
    let g = &mut c.guard;
    match (entry.table.as_str(), entry.key.as_str()) {
        ("server", "name") => c.server.name = name(v)?,
        ("server", "max_players") => c.server.max_players = uint(v, 1, MAX_PLAYERS)?,
        ("server", "view_distance") => {
            c.server.view_distance = uint(v, MIN_VIEW_DISTANCE, MAX_VIEW_DISTANCE)?;
        }
        ("server", "game_mode") => {
            c.server.game_mode = match string(v)? {
                "survival" => Mode::Survival,
                "creative" => Mode::Creative,
                _ => return Err("expected \"survival\" or \"creative\"".into()),
            };
        }
        ("server", "difficulty") => {
            c.server.difficulty = Difficulty::from_name(string(v)?).ok_or_else(|| {
                "expected \"peaceful\", \"easy\", \"normal\" or \"hard\"".to_owned()
            })?;
        }
        ("server", "keep_inventory") => c.server.keep_inventory = boolean(v)?,
        ("network", "bind") => {
            c.network.bind = string(v)?
                .parse()
                .map_err(|_| "expected an IP address".to_owned())?;
        }
        ("network", "udp_port") => c.network.udp_port = port(v)?,
        ("network", "signaling_port") => c.network.signaling_port = port(v)?,
        ("network", "advertise") => c.network.advertise = advertise(string(v)?)?,
        ("network", "allow_loopback") => c.network.allow_loopback = boolean(v)?,
        ("network", "compression_threshold") => {
            c.network.compression_threshold = u16::try_from(uint(v, 0, u32::from(u16::MAX))?)
                .map_err(|_| "out of range".to_owned())?;
        }
        ("world", "generator") => {
            c.world.generator = match string(v)? {
                "flat" => GeneratorKind::Flat,
                "vanilla" => GeneratorKind::Vanilla,
                _ => return Err("expected \"flat\" or \"vanilla\"".into()),
            };
        }
        ("world", "level_name") => c.world.level_name = level_name(v)?,
        ("world", "seed") => c.world.seed = integer(v)?,
        ("world", "radius_limit") => c.world.radius_limit = uint(v, 1, MAX_RADIUS_LIMIT)?,
        ("world", "flat_layers") => c.world.flat_layers = layers(string(v)?)?,
        ("world", "block_network_ids") => {
            c.world.block_network_ids = match string(v)? {
                "hashes" => BlockIdMode::Hashes,
                "sequential" => BlockIdMode::Sequential,
                _ => return Err("expected \"hashes\" or \"sequential\"".into()),
            };
        }
        ("worldgen", key) => {
            let wg = &mut c.worldgen;
            match key {
                "threads" => wg.threads = uint(v, 0, bound(MAX_THREADS))?,
                "cache_mib" => wg.cache_mib = uint(v, 0, MAX_CACHE_MIB)?,
                "per_player_rate" => wg.per_player_rate = uint(v, 1, MAX_RATE)?,
                "per_player_burst" => wg.per_player_burst = uint(v, 1, MAX_RATE)?,
                "per_player_in_flight" => wg.per_player_in_flight = uint(v, 1, MAX_IN_FLIGHT)?,
                "queue" => wg.queue = uint(v, 1, bound(MAX_QUEUE))?,
                _ => return Err("unknown key".into()),
            }
        }
        ("storage", key) => {
            let st = &mut c.storage;
            match key {
                "path" => {
                    st.path = match string(v)? {
                        "" => None,
                        _ => Some(path(v)?),
                    };
                }
                "autosave_seconds" => st.autosave_seconds = uint(v, 0, MAX_AUTOSAVE_SECONDS)?,
                "max_region_files_open" => {
                    st.max_region_files_open = uint(v, 1, MAX_REGION_FILES_OPEN)?;
                }
                _ => return Err("unknown key".into()),
            }
        }
        ("paths", "identity_key") => c.paths.identity_key = path(v)?,
        ("paths", "jwks") => c.paths.jwks = path(v)?,
        ("paths", "block_states") => c.paths.block_states = path(v)?,
        ("login", "workers") => c.login.workers = uint(v, 0, bound(logins::MAX_WORKERS))?,
        ("login", "queue") => c.login.queue = uint(v, 1, bound(logins::MAX_QUEUE))?,
        ("login", "per_ip") => c.login.per_ip = uint(v, 1, bound(logins::MAX_PER_IP))?,
        ("login", "pending_per_address") => {
            c.login.pending_per_address = uint(v, 1, bound(logins::MAX_PENDING))?;
        }
        ("login", "pending_per_account") => {
            c.login.pending_per_account = uint(v, 1, bound(logins::MAX_PENDING))?;
        }
        ("guard", "movement") => {
            g.movement.enforce = match string(v)? {
                "log" => false,
                "enforce" => true,
                _ => return Err("expected \"log\" or \"enforce\"".into()),
            };
        }
        ("guard.budgets", key) => {
            let b = &mut g.budgets;
            match key {
                "packets_per_second" => b.packets_per_second = count(v)?,
                "packet_burst" => b.packet_burst = count(v)?,
                "chunk_requests_per_second" => b.chunk_requests_per_second = count(v)?,
                "chunk_request_burst" => b.chunk_request_burst = count(v)?,
                "actions_per_tick" => b.actions_per_tick = count(v)?,
                "inflate_bytes_per_second" => b.inflate_bytes_per_second = bytes(v)?,
                "inflate_burst_bytes" => b.inflate_burst_bytes = bytes(v)?,
                "strike_interval_ms" => b.strike_interval = millis(v)?,
                "strike_window_ms" => b.strike_window = millis(v)?,
                "strikes_to_kick" => b.strikes_to_kick = count(v)?,
                _ => return Err("unknown key".into()),
            }
        }
        ("guard.latency", key) => {
            let l = &mut g.latency;
            match key {
                "spike_ms" => l.spike = millis(v)?,
                "ceiling_ms" => l.ceiling = millis(v)?,
                "window_ms" => l.window = millis(v)?,
                "spikes_to_kick" => l.spikes_to_kick = count(v)?,
                _ => return Err("unknown key".into()),
            }
        }
        ("guard.recidivism", key) => {
            let r = &mut g.recidivism;
            match key {
                "kicks_to_block" => r.kicks_to_block = count(v)?,
                "memory_ms" => r.memory = millis(v)?,
                "block_duration_ms" => r.block_duration = millis(v)?,
                "tracked_accounts" => {
                    r.tracked_accounts = usize::try_from(uint(
                        v,
                        1,
                        bound(lesslands_guard::config::MAX_TRACKED_ACCOUNTS),
                    )?)
                    .map_err(|_| "out of range".to_owned())?;
                }
                _ => return Err("unknown key".into()),
            }
        }
        ("guard.movement_limits", key) => {
            let m = &mut g.movement;
            match key {
                "max_horizontal_speed" => m.max_horizontal_speed = positive(v)?,
                "max_teleport_distance" => m.max_teleport_distance = positive(v)?,
                "max_abs_coordinate" => m.max_abs_coordinate = positive(v)?,
                "move_vector_limit" => m.move_vector_limit = positive(v)?,
                "pitch_limit" => m.pitch_limit = positive(v)?,
                "max_ticks_ahead" => m.max_ticks_ahead = ticks(v)?,
                "max_tick_lag" => m.max_tick_lag = ticks(v)?,
                "max_tick_gap" => m.max_tick_gap = ticks(v)?,
                "strike_window_ms" => m.strike_window = millis(v)?,
                "strikes_to_kick" => m.strikes_to_kick = count(v)?,
                "correction_window_ms" => m.correction_window = millis(v)?,
                "corrections_to_kick" => m.corrections_to_kick = count(v)?,
                "correction_grace_ticks" => {
                    m.correction_grace_ticks = uint(v, 0, 200).map(u64::from)?;
                }
                "teleport_resend_ms" => m.teleport_resend = millis(v)?,
                "teleport_timeout_ms" => m.teleport_timeout = millis(v)?,
                _ => return Err("unknown key".into()),
            }
        }
        ("guard.blocks", key) => {
            let k = &mut g.blocks;
            match key {
                "reach" => k.reach = positive(v)?,
                "creative_reach" => k.creative_reach = positive(v)?,
                _ => return Err("unknown key".into()),
            }
        }
        ("entities", key) => {
            let e = &mut c.entities;
            let cap = |v: &Value| {
                uint(v, 0, u32::from(ClassCaps::MAX)).map(|n| u16::try_from(n).unwrap_or(0))
            };
            match key {
                "item_soft_cap" => e.caps.item.soft = cap(v)?,
                "item_hard_cap" => e.caps.item.hard = cap(v)?,
                "xp_soft_cap" => e.caps.xp.soft = cap(v)?,
                "xp_hard_cap" => e.caps.xp.hard = cap(v)?,
                "neighbourhood_factor" => {
                    e.caps.neighbourhood_factor = u16::try_from(uint(v, 1, 9)?).unwrap_or(1);
                }
                "max_entities" => e.max_entities = uint(v, 1, MAX_ENTITIES)?,
                _ => return Err("unknown key".into()),
            }
        }
        ("server" | "network" | "world" | "paths" | "login" | "guard", _) => {
            return Err("unknown key".into());
        }
        _ => return Err("unknown table".into()),
    }
    Ok(())
}

fn expected(what: &str, v: &Value) -> String {
    format!("expected {what}, found {}", v.kind())
}

fn string(v: &Value) -> Result<&str, String> {
    match v {
        Value::String(s) => Ok(s),
        _ => Err(expected("a string", v)),
    }
}

fn integer(v: &Value) -> Result<i64, String> {
    match v {
        Value::Integer(i) => Ok(*i),
        _ => Err(expected("an integer", v)),
    }
}

fn boolean(v: &Value) -> Result<bool, String> {
    match v {
        Value::Boolean(b) => Ok(*b),
        _ => Err(expected("true or false", v)),
    }
}

fn uint(v: &Value, min: u32, max: u32) -> Result<u32, String> {
    u32::try_from(integer(v)?)
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("must be between {min} and {max}"))
}

fn bound(max: usize) -> u32 {
    u32::try_from(max).unwrap_or(u32::MAX)
}

fn count(v: &Value) -> Result<u32, String> {
    uint(v, 1, 1_000_000)
}

fn bytes(v: &Value) -> Result<u32, String> {
    uint(v, 64 * 1024, 1 << 30)
}

fn ticks(v: &Value) -> Result<u64, String> {
    uint(v, 0, 72_000).map(u64::from)
}

fn port(v: &Value) -> Result<u16, String> {
    u16::try_from(uint(v, 0, u32::from(u16::MAX))?).map_err(|_| "out of range".to_owned())
}

fn millis(v: &Value) -> Result<Duration, String> {
    const MAX_MS: u32 = 7 * 24 * 3600 * 1000;
    uint(v, 1, MAX_MS).map(|ms| Duration::from_millis(u64::from(ms)))
}

fn positive(v: &Value) -> Result<f32, String> {
    let n = match v {
        Value::Float(f) => *f,
        Value::Integer(i) if i.unsigned_abs() <= 1 << 24 => *i as f64,
        _ => return Err(expected("a number", v)),
    };
    let n = n as f32;
    if n.is_finite() && n > 0.0 {
        Ok(n)
    } else {
        Err("must be a positive number".into())
    }
}

fn name(v: &Value) -> Result<String, String> {
    let s = string(v)?;
    let chars = s.chars().count();
    if chars == 0 || chars > MAX_NAME_CHARS || s.chars().any(char::is_control) {
        return Err(format!(
            "must be 1 to {MAX_NAME_CHARS} characters without control characters"
        ));
    }
    Ok(s.to_owned())
}

fn path(v: &Value) -> Result<PathBuf, String> {
    let s = string(v)?;
    if s.is_empty() || s.len() > MAX_PATH_LEN || s.chars().any(char::is_control) {
        return Err(format!("must be a path of 1 to {MAX_PATH_LEN} bytes"));
    }
    Ok(PathBuf::from(s))
}

fn level_name(v: &Value) -> Result<String, String> {
    let s = string(v)?;
    let valid = !s.is_empty()
        && s.len() <= MAX_LEVEL_NAME
        && !s.starts_with(['.', ' '])
        && !s.ends_with(['.', ' '])
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" _-.".contains(&b));
    if !valid {
        return Err(format!(
            "must be 1 to {MAX_LEVEL_NAME} letters, digits, spaces, `_`, `-` or `.`, not starting or ending with `.` or a space"
        ));
    }
    Ok(s.to_owned())
}

fn advertise(s: &str) -> Result<Vec<SocketAddr>, String> {
    let mut out = Vec::new();
    for item in s.split(',').map(str::trim).filter(|i| !i.is_empty()) {
        if out.len() == MAX_ADVERTISED {
            return Err(format!("at most {MAX_ADVERTISED} addresses"));
        }
        let address = match item.parse::<IpAddr>() {
            Ok(ip) => SocketAddr::new(ip, 0),
            Err(_) => item.parse::<SocketAddr>().map_err(|_| {
                format!("`{}` is not an IP address", crate::log::printable(item, 64))
            })?,
        };
        if address.ip().is_unspecified() || address.ip().is_multicast() {
            return Err("advertised addresses must be unicast".into());
        }
        out.push(address);
    }
    Ok(out)
}

fn layers(s: &str) -> Result<Vec<FlatLayer>, String> {
    let mut out = Vec::new();
    let mut total = 0u32;
    for item in s.split(',').map(str::trim) {
        if out.len() == MAX_FLAT_LAYERS {
            return Err(format!("at most {MAX_FLAT_LAYERS} layers"));
        }
        let (count, block) = match item.split_once('*') {
            Some((n, block)) => (
                n.trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|n| *n >= 1)
                    .ok_or("layer counts must be positive integers")?,
                block.trim(),
            ),
            None => (1, item),
        };
        let valid = block.len() <= 128
            && block.split_once(':').is_some_and(|(ns, path)| {
                !ns.is_empty()
                    && !path.is_empty()
                    && block.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b"_:.-/".contains(&b)
                    })
            });
        if !valid {
            return Err("layers must look like `minecraft:stone` or `3*minecraft:dirt`".into());
        }
        total = total.saturating_add(u32::from(count));
        if total > MAX_WORLD_HEIGHT {
            return Err(format!("layers are thicker than {MAX_WORLD_HEIGHT} blocks"));
        }
        out.push(FlatLayer {
            block: block.to_owned(),
            thickness: count,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_round_trips() -> Result<(), Invalid> {
        let config = Config::default();
        let parsed = Config::parse(config.render().as_bytes())?;
        assert_eq!(parsed, config);
        Ok(())
    }

    #[test]
    fn custom_values_round_trip() -> Result<(), Invalid> {
        let mut config = Config::default();
        config.server.name = "My \"server\"\\".into();
        config.network.advertise = vec![
            "203.0.113.5:19132"
                .parse()
                .map_err(|_| Invalid::Parse(ParseError::NotUtf8))?,
        ];
        config.world.flat_layers = vec![FlatLayer {
            block: "minecraft:stone".into(),
            thickness: 60,
        }];
        config.world.block_network_ids = BlockIdMode::Sequential;
        config.world.radius_limit = 4096;
        config.world.level_name = "My world-2".into();
        config.storage = StorageSection {
            path: Some("/srv/worlds/main".into()),
            autosave_seconds: 0,
            max_region_files_open: 9,
        };
        config.worldgen = WorldgenSection {
            threads: 3,
            cache_mib: 0,
            per_player_rate: 100,
            per_player_burst: 7,
            per_player_in_flight: 1,
            queue: 99,
        };
        config.guard.movement.max_teleport_distance = 12.5;
        config.guard.movement.enforce = true;
        config.guard.movement.teleport_timeout = Duration::from_secs(20);
        config.guard.latency.spike = Duration::from_millis(750);
        config.guard.latency.ceiling = Duration::from_millis(2500);
        config.guard.budgets.inflate_bytes_per_second = 4 << 20;
        config.guard.recidivism.tracked_accounts = 5000;
        config.guard.blocks.reach = 6.5;
        config.guard.blocks.creative_reach = 12.0;
        config.server.game_mode = Mode::Creative;
        config.entities.caps.item = ClassCaps { soft: 10, hard: 20 };
        config.entities.caps.neighbourhood_factor = 2;
        config.entities.max_entities = 500;
        config.server.difficulty = Difficulty::Hard;
        config.server.keep_inventory = true;
        config.login = LoginSection {
            workers: 3,
            queue: 4096,
            per_ip: 1,
            pending_per_address: 9,
            pending_per_account: 1,
        };
        assert_eq!(Config::parse(config.render().as_bytes())?, config);
        Ok(())
    }

    #[test]
    fn movement_checks_log_by_default() -> Result<(), Invalid> {
        assert!(!Config::default().guard.movement.enforce);
        let text = Config::default().render();
        let guard = text.split("\n[").find(|t| t.starts_with("guard]\n"));
        assert!(guard.is_some_and(|t| t.ends_with("movement = \"log\"\n")));
        let config = Config::parse(b"[guard]\nmovement = \"enforce\"\n")?;
        assert!(config.guard.movement.enforce);
        Ok(())
    }

    #[test]
    fn partial_files_keep_defaults() -> Result<(), Invalid> {
        let config = Config::parse(
            b"[server]\nmax_players = 5\n\n[network]\nadvertise = \"198.51.100.2, 2001:db8::1\"\n",
        )?;
        assert_eq!(config.server.max_players, 5);
        assert_eq!(config.server.view_distance, 8);
        assert_eq!(config.network.advertise.len(), 2);
        assert_eq!(config.guard, GuardConfig::default());
        Ok(())
    }

    fn problem(input: &str) -> Option<String> {
        match Config::parse(input.as_bytes()) {
            Err(Invalid::Value(v)) => Some(v.problem),
            _ => None,
        }
    }

    #[test]
    fn rejects_bad_values() {
        for input in [
            "[server]\nmax_players = 0",
            "[server]\nmax_players = 5000",
            "[server]\nview_distance = 1",
            "[server]\nview_distance = \"8\"",
            "[server]\nname = \"\"",
            "[server]\nname = \"a\\nb\"",
            "[server]\nmotd = \"x\"",
            "[network]\nbind = \"localhost\"",
            "[network]\nudp_port = 70000",
            "[network]\nadvertise = \"0.0.0.0\"",
            "[network]\nadvertise = \"example.com\"",
            "[network]\ncompression_threshold = -1",
            "[entities]\nitem_soft_cap = 200",
            "[entities]\nitem_hard_cap = 0",
            "[entities]\nxp_hard_cap = 5000",
            "[entities]\nneighbourhood_factor = 0",
            "[entities]\nmax_entities = 0",
            "[entities]\nmobs = 1",
            "[world]\nflat_layers = \"stone\"",
            "[world]\nflat_layers = \"0*minecraft:stone\"",
            "[world]\nflat_layers = \"400*minecraft:stone\"",
            "[world]\nflat_layers = \"\"",
            "[world]\nblock_network_ids = \"runtime\"",
            "[world]\ngenerator = \"amplified\"",
            "[world]\ngenerator = 1",
            "[world]\nradius_limit = 0",
            "[world]\nradius_limit = 1875001",
            "[worldgen]\nthreads = 257",
            "[worldgen]\ncache_mib = 65537",
            "[worldgen]\nper_player_rate = 0",
            "[worldgen]\nper_player_burst = 10001",
            "[worldgen]\nper_player_in_flight = 0",
            "[worldgen]\nqueue = 0",
            "[worldgen]\nqueue = 1048577",
            "[worldgen]\nseed = 1",
            "[world]\nlevel_name = \"\"",
            "[world]\nlevel_name = \"..\"",
            "[world]\nlevel_name = \".hidden\"",
            "[world]\nlevel_name = \"a/b\"",
            "[world]\nlevel_name = \"a\\\\b\"",
            "[world]\nlevel_name = \"world \"",
            "[storage]\nautosave_seconds = -1",
            "[storage]\nautosave_seconds = 86401",
            "[storage]\nmax_region_files_open = 0",
            "[storage]\nmax_region_files_open = 4097",
            "[storage]\npath = 1",
            "[storage]\nfsync = true",
            "[paths]\njwks = \"\"",
            "[login]\nworkers = 65",
            "[login]\nworkers = -1",
            "[login]\nqueue = 0",
            "[login]\nqueue = 4097",
            "[login]\nper_ip = 0",
            "[login]\nper_ip = 65",
            "[login]\nthreads = 2",
            "[guard.movement_limits]\nmax_teleport_distance = -1.0",
            "[guard.movement_limits]\nmax_teleport_distance = 0",
            "[guard.movement]\nmax_teleport_distance = 1.0",
            "[guard]\nmovement = \"strict\"",
            "[server]\ngame_mode = \"adventure\"",
            "[server]\ndifficulty = \"insane\"",
            "[server]\ndifficulty = 2",
            "[server]\nkeep_inventory = 1",
            "[server]\ngame_mode = 1",
            "[guard.blocks]\nreach = 0",
            "[guard.blocks]\nreach = -3.0",
            "[guard.blocks]\nfar = 3.0",
            "[guard]\nmovement = true",
            "[guard]\nother = 1",
            "[guard.budgets]\ninflate_burst_bytes = 1024",
            "[guard.recidivism]\ntracked_ips = 10",
            "[login]\npending_per_address = 0",
            "[login]\npending_per_account = 65",
            "[guard.budgets]\nstrike_window_ms = 0",
            "[guard.budgets]\nunknown = 1",
            "[guard.other]\nx = 1",
            "[other]\nx = 1",
            "top = 1",
        ] {
            assert!(problem(input).is_some(), "{input}");
        }
        assert_eq!(
            problem("[server]\nmax_players = 0").as_deref(),
            Some("must be between 1 and 1024")
        );
    }

    #[test]
    fn vanilla_terrain_is_accepted() -> Result<(), Invalid> {
        let config = Config::parse(b"[world]\ngenerator = \"vanilla\"")?;
        assert_eq!(config.world.generator, GeneratorKind::Vanilla);
        let written = Config::parse(config.render().as_bytes())?;
        assert_eq!(written.world.generator, GeneratorKind::Vanilla);
        Ok(())
    }

    #[test]
    fn worldgen_settings_follow_the_file() -> Result<(), Invalid> {
        let defaults = Config::default().worldgen_settings();
        assert_eq!(defaults, worldgen::Settings::default());
        let config = Config::parse(
            b"[world]\nradius_limit = 300\n\n[worldgen]\nthreads = 2\ncache_mib = 1\nper_player_rate = 8\nper_player_burst = 9\nper_player_in_flight = 3\nqueue = 50\n",
        )?;
        let s = config.worldgen_settings();
        assert_eq!(
            (
                s.threads,
                s.cache_bytes,
                s.per_player_rate,
                s.per_player_burst
            ),
            (2, worldgen::MIB, 8, 9)
        );
        assert_eq!(
            (s.per_player_in_flight, s.queue, s.radius_limit),
            (3, 50, 300)
        );
        Ok(())
    }

    #[test]
    fn the_world_folder_follows_the_level_name() -> Result<(), Invalid> {
        let base = Path::new("/srv/lesslands");
        let config = Config::default();
        assert_eq!(config.world_dir(base), base.join("worlds/world"));
        assert_eq!(config.autosave(), Some(Duration::from_secs(60)));
        let config = Config::parse(
            b"[world]\nlevel_name = \"Skyblock 2\"\n[storage]\nautosave_seconds = 0\n",
        )?;
        assert_eq!(config.world_dir(base), base.join("worlds/Skyblock 2"));
        assert_eq!(config.autosave(), None);
        let config = Config::parse(b"[storage]\npath = \"saves/main\"\n")?;
        assert_eq!(config.world_dir(base), base.join("saves/main"));
        let config = Config::parse(b"[storage]\npath = \"\"\n")?;
        assert_eq!(config.storage.path, None);
        Ok(())
    }

    #[test]
    fn creates_the_default_file_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("lesslands-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(FILE_NAME);
        let _ = std::fs::remove_file(&path);
        let (first, created) = Config::load_or_create(&path)?;
        assert!(created);
        assert_eq!(first, Config::default());
        std::fs::write(&path, "[server]\nmax_players = 3\n")?;
        let (second, created) = Config::load_or_create(&path)?;
        assert!(!created);
        assert_eq!(second.server.max_players, 3);
        std::fs::write(&path, "[server]\nmax_players = 0\n")?;
        let error = Config::load_or_create(&path)
            .err()
            .ok_or("bad file accepted")?;
        assert!(
            error
                .to_string()
                .ends_with("line 2: [server] max_players: must be between 1 and 1024")
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
