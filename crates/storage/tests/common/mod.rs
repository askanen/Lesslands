#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use lesslands_storage::store::Identity;
use lesslands_storage::{Blocks, Log, Options, Severity, WorldStore};
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::{
    BlockStates, ChunkReady, ChunkRequest, ChunkSource, FlatGenerator, RegionId, RequesterId,
    SourceBusy, Ticket,
};

pub type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;
pub type TestResult = AnyResult<()>;

pub const R: RegionId = RegionId(0);
pub const WAIT: Duration = Duration::from_secs(20);

pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lesslands-storage-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn identity() -> Identity {
    Identity {
        seed: 7,
        generator: "flat".into(),
        generator_settings: "minecraft:bedrock,2*minecraft:dirt,minecraft:grass_block".into(),
        generator_version: 1,
    }
}

type Vanilla = (Arc<BlockStates>, Arc<Blocks>, FlatGenerator);

static VANILLA: LazyLock<Result<Vanilla, String>> = LazyLock::new(|| {
    let states = BlockStates::vanilla().map_err(|e| e.to_string())?;
    let blocks = Blocks::new(&states);
    let flat = FlatGenerator::vanilla(&states).map_err(|e| e.to_string())?;
    Ok((Arc::new(states), Arc::new(blocks), flat))
});

pub fn vanilla() -> AnyResult<Vanilla> {
    match &*VANILLA {
        Ok((states, blocks, flat)) => Ok((Arc::clone(states), Arc::clone(blocks), flat.clone())),
        Err(e) => Err(e.clone().into()),
    }
}

#[derive(Default)]
pub struct Lines(pub Mutex<Vec<(Severity, String)>>);

impl Lines {
    pub fn log(self: &Arc<Self>) -> Log {
        let me = Arc::clone(self);
        Arc::new(move |s, m| {
            if let Ok(mut v) = me.0.lock() {
                v.push((s, m.to_owned()));
            }
        })
    }

    pub fn count(&self, severity: Severity) -> usize {
        self.0
            .lock()
            .map_or(0, |v| v.iter().filter(|(s, _)| *s == severity).count())
    }
}

pub fn open(dir: &Path, blocks: &Arc<Blocks>, log: Log) -> AnyResult<WorldStore> {
    let (store, _) = WorldStore::open(
        dir,
        &identity(),
        BlockPos::new(0, -60, 0),
        Arc::clone(blocks),
        Options::default(),
        log,
    )?;
    Ok(store)
}

pub struct Inner {
    pub flat: FlatGenerator,
    pub ready: Mutex<HashMap<RegionId, VecDeque<ChunkReady>>>,
    pub next: AtomicU64,
    pub refuse: AtomicBool,
    pub requests: Mutex<Vec<ChunkPos>>,
    pub cancelled: Mutex<Vec<Ticket>>,
    pub released: Mutex<Vec<RequesterId>>,
}

impl Inner {
    pub fn new(flat: FlatGenerator) -> Arc<Self> {
        Arc::new(Self {
            flat,
            ready: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1000),
            refuse: AtomicBool::new(false),
            requests: Mutex::new(Vec::new()),
            cancelled: Mutex::new(Vec::new()),
            released: Mutex::new(Vec::new()),
        })
    }

    pub fn requested(&self) -> Vec<ChunkPos> {
        self.requests.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

impl ChunkSource for Inner {
    fn request(&self, req: ChunkRequest) -> Result<Ticket, SourceBusy> {
        if self.refuse.load(Ordering::SeqCst) {
            return Err(SourceBusy::Rate);
        }
        if let Ok(mut v) = self.requests.lock() {
            v.push(req.pos);
        }
        if let Ok(mut ready) = self.ready.lock() {
            ready
                .entry(req.region)
                .or_default()
                .push_back(ChunkReady::Generated(self.flat.generate(req.pos)));
        }
        Ok(Ticket(self.next.fetch_add(1, Ordering::Relaxed)))
    }

    fn update_interest(&self, _: RequesterId, _: ChunkPos, _: Option<(f32, f32)>) {}

    fn cancel(&self, ticket: Ticket) {
        if let Ok(mut v) = self.cancelled.lock() {
            v.push(ticket);
        }
    }

    fn release(&self, requester: RequesterId) {
        if let Ok(mut v) = self.released.lock() {
            v.push(requester);
        }
    }

    fn drain_ready(&self, region: RegionId, max: usize, out: &mut Vec<ChunkReady>) {
        if let Ok(mut ready) = self.ready.lock()
            && let Some(q) = ready.get_mut(&region)
        {
            let n = max.min(q.len());
            out.extend(q.drain(..n));
        }
    }

    fn in_flight(&self) -> usize {
        0
    }
}

pub fn req(x: i32, z: i32, requester: u64) -> ChunkRequest {
    ChunkRequest {
        pos: ChunkPos::new(x, z),
        requester: RequesterId(requester),
        region: R,
    }
}

pub fn collect(source: &dyn ChunkSource, n: usize) -> AnyResult<Vec<ChunkReady>> {
    let mut out = Vec::new();
    let give_up = Instant::now() + WAIT;
    while out.len() < n {
        if Instant::now() > give_up {
            return Err(format!("{} of {n} results", out.len()).into());
        }
        source.drain_ready(R, n - out.len(), &mut out);
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(out)
}

pub fn wait_for(what: impl Fn() -> bool) -> TestResult {
    let give_up = Instant::now() + WAIT;
    while !what() {
        if Instant::now() > give_up {
            return Err("condition never reached".into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}
