use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lesslands_types::ChunkPos;
use lesslands_world::{
    Chunk, ChunkReady, ChunkRequest, ChunkSource, RefuseReason, RegionId, RequesterId, SourceBusy,
    Ticket,
};

use crate::blocks::Blocks;
use crate::chunk::{decode_record, encode_record};
use crate::meta::sync_dir;
use crate::player::{self, PlayerData};
use crate::region::{RegionPos, Write};
use crate::store::{DiskError, Log, PLAYERS_DIR, Severity, WorldStore};

pub const DEFAULT_IN_FLIGHT: u32 = 16;
pub const DEFAULT_QUEUE: usize = 4096;
pub const MAX_REQUESTERS: usize = 16_384;
pub const MAX_IN_FLIGHT: u32 = 4096;
pub const MAX_QUEUE: usize = 1 << 20;
pub const COMMIT_DELAY: Duration = Duration::from_secs(2);
pub const COMMIT_CHUNKS: usize = 256;
pub const COMMIT_BYTES: usize = 32 * 1024 * 1024;
pub const RETRY_DELAY: Duration = Duration::from_secs(5);
pub const DEFER_POLL: Duration = Duration::from_millis(10);
pub const MAX_GENERATED_BYTES: usize = 256 * 1024 * 1024;
pub const MESSAGES_PER_PUMP: usize = 4096;
pub const MAX_STALE: usize = 65_536;
pub const STOP_ATTEMPTS: usize = 3;
pub const COMMIT_PLAYERS: usize = 256;
pub const MAX_PLAYER_LOADS: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub per_player_in_flight: u32,
    pub queue: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            per_player_in_flight: DEFAULT_IN_FLIGHT,
            queue: DEFAULT_QUEUE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub round: u64,
    pub saved: u64,
    pub unsaved: usize,
    pub players: u64,
    pub unsaved_players: usize,
    pub elapsed: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub loaded: u64,
    pub generated: u64,
    pub corrupt: u64,
    pub saved: u64,
    pub failed: u64,
    pub dropped: u64,
    pub players_loaded: u64,
    pub players_saved: u64,
    pub players_set_aside: u64,
    pub players_failed: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlayerOutcome {
    Found(Box<PlayerData>),
    New,
    SetAside(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerLoad {
    pub ticket: u64,
    pub xuid: u64,
    pub outcome: PlayerOutcome,
}

enum Msg {
    Load(Ticket),
    Save(Box<Chunk>),
    Encoded(ChunkPos, Vec<u8>),
    SavePlayer(u64, Box<PlayerData>),
    LoadPlayer(u64, u64),
    Flush(u64),
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Disk,
    Deferred,
    Forwarded(Ticket),
}

#[derive(Debug, Clone, Copy)]
struct Pending {
    req: ChunkRequest,
    state: State,
}

type Key = (RegionId, ChunkPos);

#[derive(Debug)]
struct Book {
    open: bool,
    limit: u32,
    queue: usize,
    accounts: HashMap<RequesterId, u32>,
    tickets: HashMap<Ticket, Pending>,
    keys: HashMap<Key, Vec<Ticket>>,
    local: usize,
}

impl Book {
    fn new(settings: Settings) -> Self {
        Self {
            open: true,
            limit: settings.per_player_in_flight.clamp(1, MAX_IN_FLIGHT),
            queue: settings.queue.clamp(1, MAX_QUEUE),
            accounts: HashMap::new(),
            tickets: HashMap::new(),
            keys: HashMap::new(),
            local: 0,
        }
    }

    fn admit(&mut self, ticket: Ticket, req: ChunkRequest) -> Result<(), SourceBusy> {
        if !self.open {
            return Err(SourceBusy::Closed);
        }
        if self.tickets.len() >= self.queue || self.tickets.contains_key(&ticket) {
            return Err(SourceBusy::Queue);
        }
        if !self.accounts.contains_key(&req.requester) && self.accounts.len() >= MAX_REQUESTERS {
            return Err(SourceBusy::Requesters);
        }
        let count = self.accounts.entry(req.requester).or_insert(0);
        if *count >= self.limit {
            return Err(SourceBusy::InFlight);
        }
        *count += 1;
        self.tickets.insert(
            ticket,
            Pending {
                req,
                state: State::Disk,
            },
        );
        self.keys
            .entry((req.region, req.pos))
            .or_default()
            .push(ticket);
        self.local += 1;
        Ok(())
    }

    fn settle(&mut self, ticket: Ticket) -> Option<Pending> {
        let pending = self.tickets.remove(&ticket)?;
        if let Some(count) = self.accounts.get_mut(&pending.req.requester) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.accounts.remove(&pending.req.requester);
            }
        }
        let key = (pending.req.region, pending.req.pos);
        if let Some(list) = self.keys.get_mut(&key) {
            list.retain(|t| *t != ticket);
            if list.is_empty() {
                self.keys.remove(&key);
            }
        }
        if matches!(pending.state, State::Disk | State::Deferred) {
            self.local = self.local.saturating_sub(1);
        }
        Some(pending)
    }

    fn settle_key(&mut self, key: Key) -> Option<Vec<Ticket>> {
        let tickets = self.keys.remove(&key)?;
        let mut inner = Vec::new();
        for ticket in tickets {
            if let Some(Pending {
                state: State::Forwarded(t),
                ..
            }) = self.settle(ticket)
            {
                inner.push(t);
            }
        }
        Some(inner)
    }

    fn release(&mut self, requester: RequesterId) {
        let mine: Vec<Ticket> = self
            .tickets
            .iter()
            .filter(|(_, p)| p.req.requester == requester)
            .map(|(t, _)| *t)
            .collect();
        for ticket in mine {
            self.settle(ticket);
        }
    }

    fn forwarded(&mut self, ticket: Ticket, inner: Ticket) {
        if let Some(pending) = self.tickets.get_mut(&ticket) {
            if matches!(pending.state, State::Disk | State::Deferred) {
                self.local = self.local.saturating_sub(1);
            }
            pending.state = State::Forwarded(inner);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Shared {
    book: Mutex<Book>,
    outboxes: Mutex<HashMap<RegionId, VecDeque<ChunkReady>>>,
    inner: OnceLock<Arc<dyn ChunkSource>>,
}

impl Shared {
    fn deliver(&self, region: RegionId, ready: ChunkReady) {
        let pos = ready.pos();
        let stale = {
            let mut book = lock(&self.book);
            let Some(stale) = book.settle_key((region, pos)) else {
                return;
            };
            lock(&self.outboxes)
                .entry(region)
                .or_default()
                .push_back(ready);
            stale
        };
        self.cancel_inner(&stale);
    }

    fn cancel_inner(&self, tickets: &[Ticket]) {
        if let Some(inner) = self.inner.get() {
            for ticket in tickets {
                inner.cancel(*ticket);
            }
        }
    }
}

#[derive(Default)]
struct Counters {
    edits: AtomicUsize,
    generated: AtomicUsize,
    generated_bytes: AtomicUsize,
    rounds: AtomicU64,
    reports: Mutex<Vec<Report>>,
    loaded: AtomicU64,
    forwarded: AtomicU64,
    corrupt: AtomicU64,
    saved: AtomicU64,
    failed: AtomicU64,
    dropped: AtomicU64,
    player_tickets: AtomicU64,
    player_loads: Mutex<Vec<PlayerLoad>>,
    players_loaded: AtomicU64,
    players_saved: AtomicU64,
    players_set_aside: AtomicU64,
    players_failed: AtomicU64,
}

impl Counters {
    fn stats(&self) -> Stats {
        Stats {
            loaded: self.loaded.load(Ordering::Relaxed),
            generated: self.forwarded.load(Ordering::Relaxed),
            corrupt: self.corrupt.load(Ordering::Relaxed),
            saved: self.saved.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            players_loaded: self.players_loaded.load(Ordering::Relaxed),
            players_saved: self.players_saved.load(Ordering::Relaxed),
            players_set_aside: self.players_set_aside.load(Ordering::Relaxed),
            players_failed: self.players_failed.load(Ordering::Relaxed),
        }
    }

    fn release(&self, item: &Item) {
        match item {
            Item::Chunk(_) => {
                self.edits.fetch_sub(1, Ordering::Relaxed);
            }
            Item::Encoded(bytes) => {
                self.generated.fetch_sub(1, Ordering::Relaxed);
                self.generated_bytes
                    .fetch_sub(bytes.len(), Ordering::Relaxed);
            }
        }
    }
}

pub struct Storage {
    tx: Sender<Msg>,
    shared: Arc<Shared>,
    counters: Arc<Counters>,
    blocks: Arc<Blocks>,
    version: u32,
    level: u8,
    thread: Option<JoinHandle<()>>,
}

impl Storage {
    pub fn start(store: WorldStore, settings: Settings, log: Log) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            book: Mutex::new(Book::new(settings)),
            outboxes: Mutex::new(HashMap::new()),
            inner: OnceLock::new(),
        });
        let counters = Arc::new(Counters::default());
        let blocks = Arc::clone(store.blocks());
        let version = store.meta().generator_version;
        let level = store.options().level;
        let (tx, rx) = mpsc::channel();
        let worker = Worker {
            store,
            shared: Arc::clone(&shared),
            counters: Arc::clone(&counters),
            log,
            version,
            level,
            loads: Vec::new(),
            deferred: VecDeque::new(),
            saves: HashMap::new(),
            players: BTreeMap::new(),
            save_bytes: 0,
            first_pending: None,
            flush: None,
            saved_since_report: 0,
            players_since_report: 0,
            round_started: None,
            retry_at: None,
            stale: HashSet::new(),
            stopping: false,
        };
        let thread = std::thread::Builder::new()
            .name("storage".into())
            .spawn(move || worker.run(&rx))?;
        Ok(Self {
            tx,
            shared,
            counters,
            blocks,
            version,
            level,
            thread: Some(thread),
        })
    }

    pub fn saver(&self) -> Saver {
        Saver {
            tx: self.tx.clone(),
            counters: Arc::clone(&self.counters),
            blocks: Arc::clone(&self.blocks),
            version: self.version,
            level: self.level,
        }
    }

    pub fn source(&self, inner: Arc<dyn ChunkSource>) -> DiskSource {
        let _ = self.shared.inner.set(inner);
        DiskSource {
            shared: Arc::clone(&self.shared),
            tx: self.tx.clone(),
            next: AtomicU64::new(1),
        }
    }

    pub fn generator_version(&self) -> u32 {
        self.version
    }

    pub fn stats(&self) -> Stats {
        self.counters.stats()
    }

    fn stop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    pub fn close(mut self) -> Stats {
        self.stop();
        self.counters.stats()
    }
}

impl Drop for Storage {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone)]
pub struct Saver {
    tx: Sender<Msg>,
    counters: Arc<Counters>,
    blocks: Arc<Blocks>,
    version: u32,
    level: u8,
}

impl Saver {
    pub fn save(&self, chunk: Chunk) -> bool {
        self.counters.edits.fetch_add(1, Ordering::Relaxed);
        if self.tx.send(Msg::Save(Box::new(chunk))).is_ok() {
            return true;
        }
        self.counters.edits.fetch_sub(1, Ordering::Relaxed);
        self.counters.failed.fetch_add(1, Ordering::Relaxed);
        false
    }

    pub fn save_generated(&self, chunk: &Chunk) -> bool {
        if self.counters.generated_bytes.load(Ordering::Relaxed) >= MAX_GENERATED_BYTES {
            self.counters.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let Ok(record) = encode_record(chunk, &self.blocks, self.version, self.level) else {
            self.counters.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        };
        let len = record.len();
        self.counters.generated.fetch_add(1, Ordering::Relaxed);
        self.counters
            .generated_bytes
            .fetch_add(len, Ordering::Relaxed);
        if self.tx.send(Msg::Encoded(chunk.pos(), record)).is_ok() {
            return true;
        }
        self.counters.generated.fetch_sub(1, Ordering::Relaxed);
        self.counters
            .generated_bytes
            .fetch_sub(len, Ordering::Relaxed);
        self.counters.dropped.fetch_add(1, Ordering::Relaxed);
        false
    }

    pub fn flush(&self) -> u64 {
        let round = self.counters.rounds.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.tx.send(Msg::Flush(round));
        round
    }

    pub fn save_player(&self, xuid: u64, data: PlayerData) -> bool {
        if self.tx.send(Msg::SavePlayer(xuid, Box::new(data))).is_ok() {
            return true;
        }
        self.counters.players_failed.fetch_add(1, Ordering::Relaxed);
        false
    }

    pub fn load_player(&self, xuid: u64) -> Option<u64> {
        let ticket = self.counters.player_tickets.fetch_add(1, Ordering::Relaxed) + 1;
        self.tx.send(Msg::LoadPlayer(xuid, ticket)).ok()?;
        Some(ticket)
    }

    pub fn player_loads(&self) -> Vec<PlayerLoad> {
        std::mem::take(&mut *lock(&self.counters.player_loads))
    }

    pub fn backlog(&self) -> usize {
        self.counters.edits.load(Ordering::Relaxed)
    }

    pub fn generated_backlog(&self) -> usize {
        self.counters.generated.load(Ordering::Relaxed)
    }

    pub fn reports(&self) -> Vec<Report> {
        std::mem::take(&mut *lock(&self.counters.reports))
    }

    pub fn stats(&self) -> Stats {
        self.counters.stats()
    }
}

pub struct DiskSource {
    shared: Arc<Shared>,
    tx: Sender<Msg>,
    next: AtomicU64,
}

impl DiskSource {
    fn inner(&self) -> Option<&Arc<dyn ChunkSource>> {
        self.shared.inner.get()
    }
}

impl ChunkSource for DiskSource {
    fn request(&self, req: ChunkRequest) -> Result<Ticket, SourceBusy> {
        let ticket = Ticket(self.next.fetch_add(1, Ordering::Relaxed));
        lock(&self.shared.book).admit(ticket, req)?;
        if self.tx.send(Msg::Load(ticket)).is_err() {
            lock(&self.shared.book).settle(ticket);
            return Err(SourceBusy::Closed);
        }
        Ok(ticket)
    }

    fn update_interest(
        &self,
        requester: RequesterId,
        center: ChunkPos,
        heading: Option<(f32, f32)>,
    ) {
        if let Some(inner) = self.inner() {
            inner.update_interest(requester, center, heading);
        }
    }

    fn cancel(&self, ticket: Ticket) {
        let settled = lock(&self.shared.book).settle(ticket);
        if let Some(Pending {
            state: State::Forwarded(inner_ticket),
            ..
        }) = settled
            && let Some(inner) = self.inner()
        {
            inner.cancel(inner_ticket);
        }
    }

    fn release(&self, requester: RequesterId) {
        lock(&self.shared.book).release(requester);
        if let Some(inner) = self.inner() {
            inner.release(requester);
        }
    }

    fn drain_ready(&self, region: RegionId, max: usize, out: &mut Vec<ChunkReady>) {
        let start = out.len();
        {
            let mut outboxes = lock(&self.shared.outboxes);
            if let Some(queue) = outboxes.get_mut(&region) {
                let n = max.min(queue.len());
                out.extend(queue.drain(..n));
                if queue.is_empty() {
                    outboxes.remove(&region);
                }
            }
        }
        let taken = out.len() - start;
        if taken >= max {
            return;
        }
        let Some(inner) = self.inner() else {
            return;
        };
        let mut fresh = Vec::new();
        inner.drain_ready(region, max - taken, &mut fresh);
        if fresh.is_empty() {
            return;
        }
        let mut stale = Vec::new();
        {
            let mut book = lock(&self.shared.book);
            for ready in fresh {
                if let Some(tickets) = book.settle_key((region, ready.pos())) {
                    stale.extend(tickets);
                    out.push(ready);
                }
            }
        }
        self.shared.cancel_inner(&stale);
    }

    fn in_flight(&self) -> usize {
        let local = lock(&self.shared.book).local;
        local + self.inner().map_or(0, |i| i.in_flight())
    }
}

enum Item {
    Chunk(Box<Chunk>),
    Encoded(Vec<u8>),
}

impl Item {
    fn bytes(&self) -> usize {
        match self {
            Self::Chunk(_) => 0,
            Self::Encoded(b) => b.len(),
        }
    }
}

enum Lookup {
    Found(Chunk),
    Missing,
    Failed,
}

struct Worker {
    store: WorldStore,
    shared: Arc<Shared>,
    counters: Arc<Counters>,
    log: Log,
    version: u32,
    level: u8,
    loads: Vec<Ticket>,
    deferred: VecDeque<Ticket>,
    saves: HashMap<ChunkPos, Item>,
    players: BTreeMap<u64, Box<PlayerData>>,
    save_bytes: usize,
    first_pending: Option<Instant>,
    flush: Option<u64>,
    saved_since_report: u64,
    players_since_report: u64,
    round_started: Option<Instant>,
    retry_at: Option<Instant>,
    stale: HashSet<ChunkPos>,
    stopping: bool,
}

impl Worker {
    fn run(mut self, rx: &Receiver<Msg>) {
        loop {
            let first = match self.timeout(Instant::now()) {
                None => rx.recv().ok(),
                Some(wait) => match rx.recv_timeout(wait) {
                    Ok(msg) => Some(msg),
                    Err(RecvTimeoutError::Timeout) => {
                        self.tick();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => None,
                },
            };
            let Some(first) = first else {
                self.finish();
                return;
            };
            self.handle(first);
            for _ in 1..MESSAGES_PER_PUMP {
                if self.stopping {
                    break;
                }
                match rx.try_recv() {
                    Ok(msg) => self.handle(msg),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.stopping = true;
                        break;
                    }
                }
            }
            if self.stopping {
                while let Ok(msg) = rx.try_recv() {
                    self.handle(msg);
                }
                self.finish();
                return;
            }
            self.tick();
        }
    }

    fn tick(&mut self) {
        self.serve_loads();
        self.retry_deferred();
        let now = Instant::now();
        if self.commit_due(now) {
            self.commit_all(now);
        }
    }

    fn timeout(&self, now: Instant) -> Option<Duration> {
        if !self.deferred.is_empty() {
            return Some(DEFER_POLL);
        }
        if !self.pending() {
            return None;
        }
        let due = self
            .first_pending
            .map_or(now, |t| t + COMMIT_DELAY)
            .max(self.retry_at.unwrap_or(now));
        Some(
            due.saturating_duration_since(now)
                .max(Duration::from_millis(1)),
        )
    }

    fn log(&self, severity: Severity, message: &str) {
        (self.log)(severity, message);
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Load(ticket) => self.loads.push(ticket),
            Msg::Save(chunk) => self.queue_save(chunk.pos(), Item::Chunk(chunk)),
            Msg::Encoded(pos, record) => self.queue_save(pos, Item::Encoded(record)),
            Msg::SavePlayer(xuid, data) => {
                self.players.insert(xuid, data);
                self.first_pending.get_or_insert_with(Instant::now);
            }
            Msg::LoadPlayer(xuid, ticket) => self.load_player(xuid, ticket),
            Msg::Flush(round) => {
                self.flush = Some(self.flush.map_or(round, |r| r.max(round)));
                self.round_started.get_or_insert_with(Instant::now);
            }
            Msg::Stop => self.stopping = true,
        }
    }

    fn pending(&self) -> bool {
        !self.saves.is_empty() || !self.players.is_empty()
    }

    fn load_player(&mut self, xuid: u64, ticket: u64) {
        let outcome = match self.players.get(&xuid) {
            Some(data) => PlayerOutcome::Found(data.clone()),
            None => self.read_player(xuid),
        };
        let mut loads = lock(&self.counters.player_loads);
        if loads.len() < MAX_PLAYER_LOADS {
            loads.push(PlayerLoad {
                ticket,
                xuid,
                outcome,
            });
        }
    }

    fn read_player(&mut self, xuid: u64) -> PlayerOutcome {
        let dir = self.store.root().join(PLAYERS_DIR);
        let file = player::path(&dir, xuid);
        let bytes = match player::read(&dir, xuid) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return PlayerOutcome::New,
            Err(e) => {
                self.counters.players_failed.fetch_add(1, Ordering::Relaxed);
                self.log(
                    Severity::Error,
                    &format!("{}: cannot read the player data: {e}", file.display()),
                );
                return PlayerOutcome::Failed(e.to_string());
            }
        };
        let why = match player::decode(&bytes, xuid) {
            Ok(decoded) => {
                self.counters.players_loaded.fetch_add(1, Ordering::Relaxed);
                return PlayerOutcome::Found(Box::new(decoded.data));
            }
            Err(why) => why,
        };
        match player::set_aside(&dir, xuid, player::unix_now()) {
            Ok(aside) => {
                self.counters
                    .players_set_aside
                    .fetch_add(1, Ordering::Relaxed);
                self.log(
                    Severity::Warn,
                    &format!(
                        "{}: {why}; moved to {} and the player starts again with default data",
                        file.display(),
                        aside.display()
                    ),
                );
                PlayerOutcome::SetAside(why.to_string())
            }
            Err(e) => {
                self.counters.players_failed.fetch_add(1, Ordering::Relaxed);
                self.log(
                    Severity::Error,
                    &format!("{}: {why}, and it cannot be set aside: {e}", file.display()),
                );
                PlayerOutcome::Failed(format!("{why}; {e}"))
            }
        }
    }

    fn commit_players(&mut self) -> Result<u64, ()> {
        if self.players.is_empty() {
            return Ok(0);
        }
        let dir = self.store.root().join(PLAYERS_DIR);
        let saved_at = player::unix_now();
        let xuids: Vec<u64> = self.players.keys().copied().collect();
        let mut written = 0u64;
        let mut failed = false;
        for xuid in xuids {
            let Some(data) = self.players.get(&xuid) else {
                continue;
            };
            let bytes = match player::encode(xuid, saved_at, data) {
                Ok(bytes) => bytes,
                Err(e) => {
                    self.players.remove(&xuid);
                    self.counters.players_failed.fetch_add(1, Ordering::Relaxed);
                    self.log(
                        Severity::Error,
                        &format!("player {xuid}: cannot encode the player data: {e}"),
                    );
                    continue;
                }
            };
            match player::write(&dir, xuid, &bytes) {
                Ok(()) => {
                    self.players.remove(&xuid);
                    written += 1;
                }
                Err(e) => {
                    failed = true;
                    self.log(
                        Severity::Error,
                        &format!(
                            "{}: cannot save the player data: {e}; retrying in {} s",
                            player::path(&dir, xuid).display(),
                            RETRY_DELAY.as_secs()
                        ),
                    );
                }
            }
        }
        if written > 0
            && let Err(e) = sync_dir(&dir)
        {
            self.log(
                Severity::Warn,
                &format!("{}: cannot sync the folder: {e}", dir.display()),
            );
        }
        self.counters
            .players_saved
            .fetch_add(written, Ordering::Relaxed);
        if failed { Err(()) } else { Ok(written) }
    }

    fn queue_save(&mut self, pos: ChunkPos, item: Item) {
        self.save_bytes += item.bytes();
        if let Some(old) = self.saves.insert(pos, item) {
            self.save_bytes = self.save_bytes.saturating_sub(old.bytes());
            self.counters.release(&old);
        }
        self.first_pending.get_or_insert_with(Instant::now);
    }

    fn lookup(&mut self, pos: ChunkPos) -> Lookup {
        match self.saves.get(&pos) {
            Some(Item::Chunk(chunk)) => return Lookup::Found(chunk.as_ref().clone()),
            Some(Item::Encoded(record)) => match decode_record(record, pos, self.store.blocks()) {
                Ok(decoded) => return Lookup::Found(decoded.chunk),
                Err(e) => self.log(
                    Severity::Error,
                    &format!(
                        "chunk {} {}: unsaved record does not decode: {e}",
                        pos.x, pos.z
                    ),
                ),
            },
            None => {}
        }
        match self.store.load(pos) {
            Ok(Some(decoded)) => {
                if decoded.substituted > 0 {
                    self.log(
                        Severity::Warn,
                        &format!(
                            "chunk {} {}: {} unknown block state(s) replaced",
                            pos.x, pos.z, decoded.substituted
                        ),
                    );
                }
                Lookup::Found(decoded.chunk)
            }
            Ok(None) => Lookup::Missing,
            Err(DiskError::Corrupt(why)) => {
                self.counters.corrupt.fetch_add(1, Ordering::Relaxed);
                self.log(
                    Severity::Error,
                    &format!(
                        "chunk {} {}: stored record is unreadable ({why}); generating it again",
                        pos.x, pos.z
                    ),
                );
                if self.stale.len() < MAX_STALE {
                    self.stale.insert(pos);
                }
                Lookup::Missing
            }
            Err(DiskError::Io(e)) => {
                self.log(
                    Severity::Error,
                    &format!("chunk {} {}: cannot read the world: {e}", pos.x, pos.z),
                );
                Lookup::Failed
            }
        }
    }

    fn serve_loads(&mut self) {
        if self.loads.is_empty() {
            return;
        }
        let loads = std::mem::take(&mut self.loads);
        let mut groups: BTreeMap<(RegionId, ChunkPos), Vec<Ticket>> = BTreeMap::new();
        {
            let book = lock(&self.shared.book);
            for ticket in loads {
                if let Some(p) = book.tickets.get(&ticket)
                    && p.state == State::Disk
                {
                    groups
                        .entry((p.req.region, p.req.pos))
                        .or_default()
                        .push(ticket);
                }
            }
        }
        for ((region, pos), tickets) in groups {
            match self.lookup(pos) {
                Lookup::Found(chunk) => {
                    self.counters.loaded.fetch_add(1, Ordering::Relaxed);
                    self.shared.deliver(region, ChunkReady::Loaded(chunk));
                }
                Lookup::Missing => {
                    for ticket in tickets {
                        self.forward(ticket);
                    }
                }
                Lookup::Failed => {
                    self.shared
                        .deliver(region, ChunkReady::Refused(pos, RefuseReason::Failed));
                }
            }
        }
    }

    fn try_forward(&self, ticket: Ticket) -> Option<Result<(), SourceBusy>> {
        let mut book = lock(&self.shared.book);
        let pending = *book.tickets.get(&ticket)?;
        if !matches!(pending.state, State::Disk | State::Deferred) {
            return None;
        }
        let result = match self.shared.inner.get() {
            Some(inner) => inner.request(pending.req),
            None => Err(SourceBusy::Closed),
        };
        match result {
            Ok(inner_ticket) => {
                book.forwarded(ticket, inner_ticket);
                self.counters.forwarded.fetch_add(1, Ordering::Relaxed);
                Some(Ok(()))
            }
            Err(SourceBusy::Closed) => {
                drop(book);
                self.shared.deliver(
                    pending.req.region,
                    ChunkReady::Refused(pending.req.pos, RefuseReason::Failed),
                );
                Some(Ok(()))
            }
            Err(busy) => {
                if let Some(p) = book.tickets.get_mut(&ticket) {
                    p.state = State::Deferred;
                }
                Some(Err(busy))
            }
        }
    }

    fn forward(&mut self, ticket: Ticket) {
        if let Some(Err(_)) = self.try_forward(ticket) {
            self.deferred.push_back(ticket);
        }
    }

    fn retry_deferred(&mut self) {
        if self.deferred.is_empty() {
            return;
        }
        let mut blocked: HashSet<RequesterId> = HashSet::new();
        let mut full = false;
        let mut keep = VecDeque::with_capacity(self.deferred.len());
        while let Some(ticket) = self.deferred.pop_front() {
            let requester = {
                let book = lock(&self.shared.book);
                match book.tickets.get(&ticket) {
                    Some(p) if p.state == State::Deferred => p.req.requester,
                    _ => continue,
                }
            };
            if full || blocked.contains(&requester) {
                keep.push_back(ticket);
                continue;
            }
            match self.try_forward(ticket) {
                Some(Err(SourceBusy::Rate | SourceBusy::InFlight)) => {
                    blocked.insert(requester);
                    keep.push_back(ticket);
                }
                Some(Err(_)) => {
                    full = true;
                    keep.push_back(ticket);
                }
                Some(Ok(())) | None => {}
            }
        }
        self.deferred = keep;
    }

    fn commit_due(&self, now: Instant) -> bool {
        if !self.pending() {
            return self.flush.is_some();
        }
        if self.retry_at.is_some_and(|at| now < at) {
            return false;
        }
        self.flush.is_some()
            || self.saves.len() >= COMMIT_CHUNKS
            || self.players.len() >= COMMIT_PLAYERS
            || self.save_bytes >= COMMIT_BYTES
            || self
                .first_pending
                .is_some_and(|t| now.saturating_duration_since(t) >= COMMIT_DELAY)
    }

    fn encode_edit(&mut self, pos: ChunkPos, chunk: &Chunk) -> Option<(Vec<u8>, u32)> {
        let version = if self.stale.contains(&pos) {
            self.version
        } else {
            self.store
                .stored_version(pos)
                .ok()
                .flatten()
                .unwrap_or(self.version)
        };
        match encode_record(chunk, self.store.blocks(), version, self.level) {
            Ok(record) => Some((record, version)),
            Err(e) => {
                self.log(
                    Severity::Error,
                    &format!("chunk {} {}: cannot encode: {e}", pos.x, pos.z),
                );
                None
            }
        }
    }

    fn commit_all(&mut self, now: Instant) {
        let mut regions: BTreeMap<RegionPos, Vec<ChunkPos>> = BTreeMap::new();
        for pos in self.saves.keys() {
            regions.entry(RegionPos::of(*pos)).or_default().push(*pos);
        }
        let mut failed = false;
        for (region, mut positions) in regions {
            positions.sort_unstable();
            let mut kept = Vec::with_capacity(positions.len());
            let mut fresh = Vec::with_capacity(positions.len());
            for pos in positions {
                let Some(item) = self.saves.remove(&pos) else {
                    continue;
                };
                self.save_bytes = self.save_bytes.saturating_sub(item.bytes());
                let encoded = match &item {
                    Item::Encoded(_) => None,
                    Item::Chunk(chunk) => match self.encode_edit(pos, chunk) {
                        Some(encoded) => Some(encoded),
                        None => {
                            self.counters.release(&item);
                            self.counters.failed.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                    },
                };
                kept.push((pos, item));
                fresh.push(encoded);
            }
            let version = self.version;
            let writes: Vec<Write<'_>> = kept
                .iter()
                .zip(&fresh)
                .filter_map(|((pos, item), encoded)| match (item, encoded) {
                    (_, Some((record, version))) => Some(Write {
                        pos: *pos,
                        record,
                        version: *version,
                    }),
                    (Item::Encoded(record), None) => Some(Write {
                        pos: *pos,
                        record,
                        version,
                    }),
                    (Item::Chunk(_), None) => None,
                })
                .collect();
            let result = self.store.commit(region, &writes);
            drop(writes);
            match result {
                Ok(()) => {
                    for (pos, item) in &kept {
                        self.counters.release(item);
                        self.stale.remove(pos);
                    }
                    let n = kept.len() as u64;
                    self.counters.saved.fetch_add(n, Ordering::Relaxed);
                    self.saved_since_report += n;
                }
                Err(e) => {
                    failed = true;
                    self.log(
                        Severity::Error,
                        &format!(
                            "cannot save {} chunk(s) of region {} {}: {e}; retrying in {} s",
                            kept.len(),
                            region.x,
                            region.z,
                            RETRY_DELAY.as_secs()
                        ),
                    );
                    for (pos, item) in kept {
                        self.save_bytes += item.bytes();
                        self.saves.insert(pos, item);
                    }
                }
            }
        }
        let players = match self.commit_players() {
            Ok(n) => n,
            Err(()) => {
                failed = true;
                0
            }
        };
        self.players_since_report += players;
        self.retry_at = failed.then(|| now + RETRY_DELAY);
        self.first_pending = self.pending().then_some(now);
        if let Some(round) = self.flush.take() {
            let report = Report {
                round,
                saved: std::mem::take(&mut self.saved_since_report),
                unsaved: self.saves.len(),
                players: std::mem::take(&mut self.players_since_report),
                unsaved_players: self.players.len(),
                elapsed: self
                    .round_started
                    .take()
                    .map_or(Duration::ZERO, |t| t.elapsed()),
            };
            lock(&self.counters.reports).push(report);
        }
    }

    fn finish(&mut self) {
        {
            let mut book = lock(&self.shared.book);
            book.open = false;
        }
        for attempt in 0..STOP_ATTEMPTS {
            if !self.pending() {
                break;
            }
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(100));
            }
            self.retry_at = None;
            self.commit_all(Instant::now());
        }
        if self.flush.is_some() {
            self.commit_all(Instant::now());
        }
        if !self.saves.is_empty() {
            let n = self.saves.len();
            self.counters.failed.fetch_add(n as u64, Ordering::Relaxed);
            for item in self.saves.values() {
                self.counters.release(item);
            }
            self.saves.clear();
            self.log(
                Severity::Error,
                &format!("{n} chunk(s) could not be saved before stopping"),
            );
        }
        if !self.players.is_empty() {
            let n = self.players.len();
            self.counters
                .players_failed
                .fetch_add(n as u64, Ordering::Relaxed);
            self.players.clear();
            self.log(
                Severity::Error,
                &format!("{n} player file(s) could not be saved before stopping"),
            );
        }
    }
}
