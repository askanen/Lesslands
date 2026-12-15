mod blocks;
mod chunks;
pub mod codec;
mod containers;
mod eating;
mod health;
mod inventory;
pub mod logins;
pub mod packets;
mod placing;
mod players;
mod saving;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lesslands_auth::{Jwks, VerifiedIdentity};
use lesslands_entity::{Caps, Handle, RuntimeIds};
use lesslands_guard::window::TokenBucket;
use lesslands_guard::{Budgets, GuardConfig, Reason, Recidivism, Verdict};
use lesslands_net::nethernet::limits::AddressKey;
use lesslands_net::session::{NetCommand, NetEvent, SessionId};
use lesslands_proto::DecodeError;
use lesslands_proto::packets::common::{BlockPos as WireBlockPos, Vec3};
use lesslands_proto::packets::login::{DisconnectReason, PlayStatusKind};
use lesslands_proto::packets::movement::{MoveMode, MovePlayer, TeleportData};
use lesslands_proto::packets::resource_packs::PackResponse;
use lesslands_proto::packets::start_game::BlockEntry;
use lesslands_proto::packets::{
    ChunkRadiusUpdated, ClientPacket, Login, NetworkChunkPublisherUpdate, NetworkStackLatency,
    PROTOCOL_VERSION, PlayStatus, PlayerAuthInput, RequestChunkRadius, RequestNetworkSettings,
    ServerPacket,
};
use lesslands_sim::inventory::{Inventory, Place};
use lesslands_sim::items::Items;
use lesslands_sim::movement::{SolidBlocks, WorldView};
use lesslands_sim::player::{InputContext, Player, PlayerConfig, TickOutcome};
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::{
    BlockIdMode, BlockStates, ChunkReady, ChunkSource, ItemTable, Region, Ticket, Vanilla,
};
use tokio::sync::watch;

use crate::log::printable;
use crate::outbox::Outbox;
use codec::Compression;
use logins::{Cancel, Done, Job, LoginLimits, Outcome, Pool, Verifier};

pub const TICK: Duration = Duration::from_millis(50);
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(10);
pub const PACKS_TIMEOUT: Duration = Duration::from_secs(30);
pub const SPAWN_TIMEOUT: Duration = Duration::from_secs(30);
pub const PROBE_INTERVAL: Duration = Duration::from_secs(2);
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
pub const CHUNKS_PER_TICK: usize = 16;
pub const SPAWN_CHUNKS: usize = 25;
pub const MOVEMENT_REPORT_INTERVAL: Duration = Duration::from_secs(10);
pub const UNLOAD_INTERVAL: u64 = 100;
pub const UNLOAD_MARGIN: i64 = 2;
pub const MIN_CHUNK_RADIUS: u32 = 2;
pub const MAX_NAME_CHARS: usize = 32;
pub const BUSY: &str = "The server is busy, try again";
pub const MAX_EDITED_CHUNKS: usize = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Survival,
    Creative,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GameSetup {
    pub name: String,
    pub game_mode: Mode,
    pub max_players: usize,
    pub view_distance: u32,
    pub compression_threshold: u16,
    pub seed: i64,
    pub ids: BlockIdMode,
    pub guard: GuardConfig,
    pub login: LoginLimits,
    pub entities: Caps,
    pub max_entities: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    pub now: Instant,
    pub unix: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    NetworkSettings,
    Login,
    Verifying { ticket: u64 },
    Packs { stack_sent: bool },
    ChunkRadius,
    Spawning,
    Initialise,
    Playing,
}

#[derive(Debug)]
enum End {
    Disconnect(DisconnectReason, &'static str),
    Refuse(PlayStatusKind),
    Verdict(Verdict),
    Strike(&'static str),
    Quiet,
}

struct View {
    session: SessionId,
    runtime_id: u64,
    player: Player,
    radius: u32,
    center: ChunkPos,
    sent: HashSet<ChunkPos>,
    queue: VecDeque<ChunkPos>,
    waiting: HashMap<ChunkPos, Ticket>,
    arrived: Vec<ChunkPos>,
    spawn: Vec<ChunkPos>,
    probe: Option<(i64, Instant)>,
    next_probe: Instant,
    reported: Option<Instant>,
    breaking: Option<blocks::Breaking>,
    refused_breaks: u32,
    break_reported: Option<Instant>,
    inventory: Inventory,
    known: HashMap<Handle, u64>,
    dirty: Vec<Place>,
    resync: bool,
    drops: TokenBucket,
    refused_stacks: u32,
    health: health::Health,
    placing: placing::Placing,
    container: containers::Viewer,
    eating: Option<lesslands_sim::eating::Eating>,
}

struct Session {
    address_key: AddressKey,
    identity: Box<VerifiedIdentity>,
    stage: Stage,
    compression: Compression,
    deadline: Instant,
    budgets: Budgets,
    malformed: u32,
    name: Option<String>,
    pending: Vec<Vec<u8>>,
    view: Option<View>,
    login: Option<Cancel>,
    profile: players::Profile,
}

impl Session {
    fn before_login(&self) -> bool {
        matches!(
            self.stage,
            Stage::NetworkSettings | Stage::Login | Stage::Verifying { .. }
        )
    }

    fn strict(&self) -> bool {
        matches!(self.stage, Stage::NetworkSettings | Stage::Login)
    }
}

pub struct World {
    pub states: BlockStates,
    pub spawn: BlockPos,
    pub source: Box<dyn ChunkSource>,
    pub vanilla: Vanilla,
}

struct SpawnPackets {
    before_start: Vec<Vec<u8>>,
    blocks: Vec<BlockEntry>,
    after_start: Vec<Vec<u8>>,
}

impl SpawnPackets {
    fn new(vanilla: &Vanilla) -> std::io::Result<Self> {
        let data = packets::SpawnData::new(vanilla).map_err(std::io::Error::other)?;
        let encode = |list: &[ServerPacket]| {
            list.iter()
                .map(|p| codec::encode_packet(p).map_err(std::io::Error::other))
                .collect::<std::io::Result<Vec<_>>>()
        };
        Ok(Self {
            before_start: encode(&data.before_start)?,
            blocks: data.blocks,
            after_start: encode(&data.after_start)?,
        })
    }
}

pub struct Game {
    setup: GameSetup,
    player_config: PlayerConfig,
    states: BlockStates,
    spawn: BlockPos,
    source: Box<dyn ChunkSource>,
    waiters: HashMap<ChunkPos, Vec<SessionId>>,
    ready: Vec<ChunkReady>,
    refused: u64,
    solids: SolidBlocks,
    spawn_packets: SpawnPackets,
    region: Region,
    loaded: HashSet<ChunkPos>,
    region_full: bool,
    jwks: watch::Receiver<Option<Arc<Jwks>>>,
    recidivism: Recidivism,
    sessions: BTreeMap<SessionId, Session>,
    epoch: Instant,
    tick: u64,
    ids: RuntimeIds,
    items: Items,
    item_table: ItemTable,
    loot: lesslands_entity::Rng,
    next_probe: i64,
    next_ticket: u64,
    logins: Pool,
    outbox: Outbox,
    persistence: Option<saving::Persistence>,
    difficulty: lesslands_sim::survival::Difficulty,
    keep_inventory: bool,
    placing: placing::Shared,
    containers: containers::Containers,
}

impl Game {
    pub fn new(
        setup: GameSetup,
        world: World,
        jwks: watch::Receiver<Option<Arc<Jwks>>>,
        epoch: Instant,
    ) -> std::io::Result<Self> {
        Self::with_verifier(setup, world, jwks, epoch, logins::mojang())
    }

    pub(crate) fn with_verifier(
        mut setup: GameSetup,
        world: World,
        jwks: watch::Receiver<Option<Arc<Jwks>>>,
        epoch: Instant,
        verifier: Verifier,
    ) -> std::io::Result<Self> {
        setup.login = setup.login.sanitized();
        let logins = Pool::new(setup.login, verifier)?;
        setup.guard = setup.guard.sanitized();
        let burst = &mut setup.guard.budgets.inflate_burst_bytes;
        *burst = (*burst).max(u32::try_from(codec::MIN_INFLATE_BURST).unwrap_or(u32::MAX));
        setup.max_players = setup.max_players.max(1);
        setup.view_distance = setup.view_distance.max(MIN_CHUNK_RADIUS);
        let side = u64::from(setup.view_distance) * 2 + 1 + 2 * UNLOAD_MARGIN as u64;
        let max_chunks = (setup.max_players as u64)
            .saturating_mul(side * side)
            .clamp(1024, 1 << 20);
        let spawn_packets = SpawnPackets::new(&world.vanilla)?;
        let item_table = ItemTable::new(&world.vanilla.items, &world.states)
            .map_err(|e| std::io::Error::other(format!("item table: {e:?}")))?;
        let placing = placing::Shared::new(&item_table, &world.states, setup.ids)?;
        let containers = containers::Containers::new(
            &item_table,
            &world.states,
            setup.ids,
            setup.compression_threshold,
        )?;
        if setup.entities.validate().is_err() {
            setup.entities = Caps::default();
        }
        setup.max_entities = setup.max_entities.clamp(1, inventory::MAX_ENTITIES);
        let seed = u64::try_from(epoch.elapsed().as_nanos() & u128::from(u64::MAX)).unwrap_or(0)
            ^ setup.seed.unsigned_abs();
        Ok(Self {
            items: Items::new(setup.entities, setup.max_entities, seed),
            item_table,
            loot: lesslands_entity::Rng::new(seed.rotate_left(17)),
            ids: RuntimeIds::new(),
            spawn_packets,
            player_config: PlayerConfig {
                guard: setup.guard,
                ..PlayerConfig::default()
            },
            recidivism: Recidivism::new(&setup.guard.recidivism),
            solids: SolidBlocks::from_states(&world.states),
            states: world.states,
            spawn: world.spawn,
            source: world.source,
            waiters: HashMap::new(),
            ready: Vec::new(),
            refused: 0,
            region: {
                let mut region =
                    Region::whole_world(usize::try_from(max_chunks).unwrap_or(1 << 20));
                region.set_max_edited(MAX_EDITED_CHUNKS);
                region
            },
            loaded: HashSet::new(),
            region_full: false,
            jwks,
            sessions: BTreeMap::new(),
            epoch,
            tick: 0,
            next_probe: 1,
            next_ticket: 1,
            logins,
            outbox: Outbox::default(),
            persistence: None,
            difficulty: lesslands_sim::survival::Difficulty::default(),
            keep_inventory: false,
            placing,
            containers,
            setup,
        })
    }

    pub fn outbox(&mut self) -> &mut Outbox {
        &mut self.outbox
    }

    pub fn server_tick(&self) -> u64 {
        self.tick
    }

    pub fn players(&self) -> Vec<String> {
        self.sessions
            .values()
            .filter(|s| s.stage == Stage::Playing)
            .filter_map(|s| s.name.clone())
            .collect()
    }

    pub fn sessions(&self) -> usize {
        self.sessions.len()
    }

    pub fn verifying(&self) -> usize {
        self.logins.in_flight()
    }

    pub fn player_feet(&self, session: SessionId) -> Option<Vec3> {
        let view = self.sessions.get(&session)?.view.as_ref()?;
        Some(view.player.feet())
    }

    pub fn block_name(&self, pos: lesslands_types::BlockPos) -> Option<&str> {
        let id = self.region.block(pos)?;
        self.states.state(id).map(|s| &*s.name)
    }

    pub fn network_block_id(&self, name: &str) -> Option<u32> {
        let id = self.states.default_state(name)?;
        self.states.network_id(id, self.setup.ids)
    }

    fn elapsed(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.epoch)
    }

    pub fn handle_event(&mut self, event: NetEvent, clock: Clock) {
        match event {
            NetEvent::Connected {
                session,
                address,
                identity,
            } => self.connect(session, address, identity, clock.now),
            NetEvent::Message { session, message } => self.message(session, &message, clock),
            NetEvent::Disconnected { session, reason } => {
                self.outbox.forget(session);
                if let Some(s) = self.sessions.remove(&session) {
                    self.leave(&s);
                    self.forget_chunks(&s);
                    if let Some(name) = &s.name {
                        crate::info!("{name} left ({reason})");
                    }
                }
            }
        }
    }

    pub fn tick(&mut self, clock: Clock) {
        self.poll_logins(clock);
        self.poll_profiles(clock.now);
        self.drain_world();
        self.tick = self.tick.wrapping_add(1);
        self.tick_items();
        self.tick_containers();
        let ids: Vec<SessionId> = self.sessions.keys().copied().collect();
        for id in ids {
            let Some(mut s) = self.sessions.remove(&id) else {
                continue;
            };
            let result = self
                .tick_session(&mut s, clock.now)
                .and_then(|()| self.flush(id, &mut s));
            self.settle(id, s, result, clock.now);
        }
        if self.tick.is_multiple_of(UNLOAD_INTERVAL) {
            self.unload_far_chunks();
        }
        self.tick_storage(clock.now);
    }

    pub fn shutdown(&mut self, now: Instant) {
        let ids: Vec<SessionId> = self.sessions.keys().copied().collect();
        for id in ids {
            if let Some(s) = self.sessions.remove(&id) {
                self.end(
                    id,
                    s,
                    End::Disconnect(DisconnectReason::SHUTDOWN, "Server closed"),
                    now,
                );
            }
        }
        self.save_everything();
    }

    pub fn take_commands(&mut self) -> Vec<NetCommand> {
        self.outbox.drain()
    }

    fn connect(
        &mut self,
        id: SessionId,
        address: SocketAddr,
        identity: Box<VerifiedIdentity>,
        now: Instant,
    ) {
        let elapsed = self.elapsed(now);
        if self
            .recidivism
            .blocked_for(identity.xuid, elapsed)
            .is_some()
        {
            self.outbox.disconnect(id, None);
            return;
        }
        let address_key = AddressKey::from(address.ip());
        let (same_address, same_account) = self
            .sessions
            .values()
            .filter(|o| o.stage != Stage::Playing)
            .fold((0usize, 0usize), |(a, x), o| {
                (
                    a + usize::from(o.address_key == address_key),
                    x + usize::from(o.identity.xuid == identity.xuid),
                )
            });
        if same_address >= self.setup.login.pending_per_address
            || same_account >= self.setup.login.pending_per_account
        {
            self.outbox.disconnect(id, None);
            return;
        }
        self.sessions.insert(
            id,
            Session {
                address_key,
                identity,
                stage: Stage::NetworkSettings,
                compression: Compression::Off,
                deadline: now + LOGIN_TIMEOUT,
                budgets: Budgets::new(&self.setup.guard.budgets, elapsed),
                malformed: 0,
                name: None,
                pending: Vec::new(),
                view: None,
                login: None,
                profile: players::Profile::None,
            },
        );
    }

    fn message(&mut self, id: SessionId, message: &[u8], clock: Clock) {
        let Some(mut s) = self.sessions.remove(&id) else {
            return;
        };
        let result = self
            .process(&mut s, id, message, clock)
            .and_then(|()| self.flush(id, &mut s));
        self.settle(id, s, result, clock.now);
    }

    fn settle(&mut self, id: SessionId, s: Session, result: Result<(), End>, now: Instant) {
        match result {
            Ok(()) => {
                self.sessions.insert(id, s);
            }
            Err(end) => self.end(id, s, end, now),
        }
    }

    fn process(
        &mut self,
        s: &mut Session,
        id: SessionId,
        message: &[u8],
        clock: Clock,
    ) -> Result<(), End> {
        let elapsed = self.elapsed(clock.now);
        let limit = match s.stage {
            Stage::NetworkSettings => codec::PRE_LOGIN_LIMIT,
            Stage::Login => codec::LOGIN_LIMIT,
            _ => codec::PLAY_LIMIT,
        };
        let reserve = codec::inflate_reserve(message, s.compression, limit);
        let verdict = s
            .budgets
            .on_inflate(elapsed, u64::try_from(reserve).unwrap_or(u64::MAX));
        if !verdict.is_accept() {
            if s.before_login() {
                return Err(End::Strike("too much data to inflate"));
            }
            self.allow(s, verdict)?;
            return Ok(());
        }
        let Ok(payload) = codec::decode_batch(message, s.compression, reserve) else {
            return self.invalid_batch(s, elapsed);
        };
        s.budgets
            .spend_inflate(elapsed, u64::try_from(payload.len()).unwrap_or(u64::MAX));
        let Ok(packets) = codec::split(&payload, limit) else {
            return self.invalid_batch(s, elapsed);
        };
        for raw in packets {
            let verdict = s.budgets.on_packet(elapsed);
            if !self.allow(s, verdict)? {
                continue;
            }
            match ClientPacket::decode(raw) {
                Ok((header, packet)) => {
                    if header.sender_sub_client == 0 && header.target_sub_client == 0 {
                        self.packet(s, id, packet, clock)?;
                    } else if s.strict() {
                        return Err(End::Strike("sub-client packet before login"));
                    }
                }
                Err(DecodeError::UnknownPacket(_)) if s.strict() => {
                    return Err(End::Strike("unexpected packet before login"));
                }
                Err(DecodeError::UnknownPacket(_)) => {}
                Err(e) => {
                    s.malformed = s.malformed.saturating_add(1);
                    if s.malformed == 1 {
                        crate::warn!(
                            "session {}: malformed packet {}: {e}",
                            id.get(),
                            packet_id(raw)
                        );
                    }
                    if s.before_login() {
                        return Err(End::Strike("malformed packet before login"));
                    }
                    let verdict = s.budgets.on_malformed(elapsed);
                    self.allow(s, verdict)?;
                }
            }
        }
        Ok(())
    }

    fn invalid_batch(&mut self, s: &mut Session, elapsed: Duration) -> Result<(), End> {
        if s.before_login() {
            return Err(End::Strike("invalid batch before login"));
        }
        let verdict = s.budgets.on_malformed(elapsed);
        self.allow(s, verdict)?;
        Ok(())
    }

    fn allow(&mut self, s: &mut Session, verdict: Verdict) -> Result<bool, End> {
        match verdict {
            Verdict::Accept => Ok(true),
            Verdict::Drop(_) => Ok(false),
            Verdict::Rollback(_) => {
                if let Some(view) = s.view.as_mut() {
                    view.player.rollback();
                }
                Ok(false)
            }
            Verdict::Kick(_) | Verdict::Block(..) => Err(End::Verdict(verdict)),
        }
    }

    fn packet(
        &mut self,
        s: &mut Session,
        id: SessionId,
        packet: ClientPacket,
        clock: Clock,
    ) -> Result<(), End> {
        match (s.stage, packet) {
            (Stage::NetworkSettings, ClientPacket::RequestNetworkSettings(p)) => {
                self.network_settings(s, id, &p)
            }
            (Stage::Login, ClientPacket::Login(p)) => self.login(s, id, p, clock),
            (Stage::Packs { stack_sent }, ClientPacket::ResourcePackClientResponse(p)) => {
                match p.response {
                    PackResponse::Completed => {
                        if !stack_sent {
                            push(&mut s.pending, packets::resource_pack_stack());
                        }
                        self.start_game(s, id, clock.now)?;
                    }
                    _ if !stack_sent => {
                        push(&mut s.pending, packets::resource_pack_stack());
                        s.stage = Stage::Packs { stack_sent: true };
                    }
                    _ => {}
                }
                Ok(())
            }
            (
                Stage::ChunkRadius | Stage::Spawning | Stage::Initialise | Stage::Playing,
                ClientPacket::RequestChunkRadius(p),
            ) => self.chunk_radius(s, &p, clock.now),
            (Stage::Initialise, ClientPacket::SetLocalPlayerAsInitialised(p)) => {
                if let Some(view) = s.view.as_ref()
                    && view.runtime_id == p.entity_runtime_id
                {
                    let tick = view.player.last_input().map_or(0, |i| i.tick);
                    let name = s.name.as_deref().unwrap_or("");
                    push(
                        &mut s.pending,
                        packets::player_metadata(view.runtime_id, name, tick),
                    );
                    s.stage = Stage::Playing;
                    if let Some(name) = &s.name {
                        crate::info!("{name} joined");
                    }
                }
                Ok(())
            }
            (Stage::Initialise | Stage::Playing, ClientPacket::PlayerAuthInput(p)) => {
                self.input(s, &p, clock.now)
            }
            (Stage::Playing, ClientPacket::NetworkStackLatency(p)) => {
                self.latency(s, &p, clock.now)
            }
            (Stage::Playing, ClientPacket::ItemStackRequest(p)) => {
                self.stack_requests(s, &p.requests, clock.now)
            }
            (Stage::Playing, ClientPacket::MobEquipment(p)) => self.equipment(s, &p, clock.now),
            (Stage::Playing, ClientPacket::Interact(p)) => {
                self.interact(s, &p);
                Ok(())
            }
            (Stage::Playing, ClientPacket::ContainerClose(p)) => {
                self.container_close(s, &p, clock.now);
                Ok(())
            }
            (Stage::Playing, ClientPacket::InventoryTransaction(p)) => {
                self.transaction(s, &p, clock.now)
            }
            (Stage::Playing, ClientPacket::Respawn(p)) => self.respawn_request(s, &p, clock.now),
            (Stage::Playing, ClientPacket::PlayerActionPacket(p)) => {
                self.player_action(s, &p, clock.now)
            }
            (Stage::NetworkSettings | Stage::Login, _) => {
                Err(End::Strike("unexpected packet before login"))
            }
            _ => Ok(()),
        }
    }

    fn network_settings(
        &mut self,
        s: &mut Session,
        id: SessionId,
        p: &RequestNetworkSettings,
    ) -> Result<(), End> {
        if p.client_protocol != PROTOCOL_VERSION {
            return Err(End::Refuse(outdated(p.client_protocol)));
        }
        push(
            &mut s.pending,
            packets::network_settings(self.setup.compression_threshold),
        );
        self.flush(id, s)?;
        s.compression = Compression::On {
            threshold: self.setup.compression_threshold,
        };
        s.stage = Stage::Login;
        Ok(())
    }

    fn login(&mut self, s: &mut Session, id: SessionId, p: Login, clock: Clock) -> Result<(), End> {
        if p.client_protocol != PROTOCOL_VERSION {
            return Err(End::Refuse(outdated(p.client_protocol)));
        }
        let jwks = self.jwks.borrow().clone();
        let Some(jwks) = jwks else {
            crate::info!("session {}: login refused, no valid key set", id.get());
            return Err(End::Disconnect(
                DisconnectReason::NOT_AUTHENTICATED,
                "Authentication is unavailable",
            ));
        };
        let ticket = self.next_ticket;
        let (cancel, cancelled) = Cancel::new();
        let queued = self
            .logins
            .submit(Job {
                session: id,
                ticket,
                address: s.address_key,
                request: p.connection_request,
                jwks,
                unix: clock.unix,
                cancelled,
            })
            .is_ok();
        if !queued {
            crate::info!("session {}: login refused, verification busy", id.get());
            return Err(End::Disconnect(DisconnectReason::NO_REASON, BUSY));
        }
        self.next_ticket = self.next_ticket.wrapping_add(1);
        s.stage = Stage::Verifying { ticket };
        s.login = Some(cancel);
        Ok(())
    }

    pub fn poll_logins(&mut self, clock: Clock) {
        for done in self.logins.poll() {
            self.finish_login(done, clock);
        }
    }

    fn finish_login(&mut self, done: Done, clock: Clock) {
        let id = done.session;
        let Some(mut s) = self.sessions.remove(&id) else {
            return;
        };
        if s.stage
            != (Stage::Verifying {
                ticket: done.ticket,
            })
        {
            self.sessions.insert(id, s);
            return;
        }
        s.login = None;
        let result = self
            .admit(&mut s, id, done.outcome, clock)
            .and_then(|()| self.flush(id, &mut s));
        self.settle(id, s, result, clock.now);
    }

    fn admit(
        &mut self,
        s: &mut Session,
        id: SessionId,
        outcome: Outcome,
        clock: Clock,
    ) -> Result<(), End> {
        let identity = match outcome {
            Outcome::Verified(identity) => identity,
            Outcome::Refused(e) => {
                crate::info!("session {}: login refused: {e}", id.get());
                return Err(End::Disconnect(
                    DisconnectReason::NOT_AUTHENTICATED,
                    "Authentication failed",
                ));
            }
            Outcome::Crashed => {
                crate::error!("session {}: login verification crashed", id.get());
                return Err(End::Disconnect(DisconnectReason::UNKNOWN, "Server error"));
            }
            Outcome::Cancelled => return Err(End::Quiet),
        };
        if identity.xuid != s.identity.xuid || identity.client_key != s.identity.client_key {
            crate::info!(
                "session {}: login refused: identity differs from signaling",
                id.get()
            );
            return Err(End::Disconnect(
                DisconnectReason::NOT_AUTHENTICATED,
                "Authentication failed",
            ));
        }
        let xuid = s.identity.xuid;
        let twins: Vec<SessionId> = self
            .sessions
            .iter()
            .filter(|(_, o)| o.name.is_some() && o.identity.xuid == xuid)
            .map(|(other, _)| *other)
            .collect();
        for twin in twins {
            if let Some(old) = self.sessions.remove(&twin) {
                self.end(
                    twin,
                    old,
                    End::Disconnect(DisconnectReason::KICKED, "Logged in from another location"),
                    clock.now,
                );
            }
        }
        let players = self.sessions.values().filter(|o| o.name.is_some()).count();
        if players >= self.setup.max_players {
            return Err(End::Refuse(PlayStatusKind::LoginFailedServerFull));
        }
        s.profile = self.request_profile(xuid, id)?;
        let name = printable(&identity.name, MAX_NAME_CHARS);
        crate::info!("{name} logged in (session {})", id.get());
        s.name = Some(name);
        push(
            &mut s.pending,
            PlayStatus {
                status: PlayStatusKind::LoginSuccess,
            },
        );
        push(&mut s.pending, packets::resource_packs_info());
        s.stage = Stage::Packs { stack_sent: false };
        s.deadline = clock.now + PACKS_TIMEOUT;
        Ok(())
    }

    fn spawn_feet(&self) -> Vec3 {
        let spawn = self.spawn;
        Vec3 {
            x: spawn.x as f32 + 0.5,
            y: spawn.y as f32,
            z: spawn.z as f32 + 0.5,
        }
    }

    fn start_game(&mut self, s: &mut Session, id: SessionId, now: Instant) -> Result<(), End> {
        let Some(restored) = self.take_profile(s) else {
            return Ok(());
        };
        let mut player = Player::new(restored.feet, &self.player_config, self.elapsed(now));
        player.set_rotation(restored.rotation);
        player.set_may_fly(self.setup.game_mode == Mode::Creative);
        let Some(runtime_id) = self.ids.allocate().map(|id| id.get()) else {
            return Err(End::Disconnect(DisconnectReason::UNKNOWN, "Server error"));
        };
        let spawn = self.spawn;
        let world = packets::WorldInfo {
            name: &self.setup.name,
            seed: self.setup.seed,
            spawn: WireBlockPos {
                x: spawn.x,
                y: spawn.y,
                z: spawn.z,
            },
            hashed_ids: self.setup.ids == BlockIdMode::Hashes,
            difficulty: self.difficulty,
        };
        let unique_id = i64::try_from(runtime_id).unwrap_or(i64::MAX);
        s.pending
            .extend(self.spawn_packets.before_start.iter().cloned());
        let mut start = packets::start_game(
            &world,
            runtime_id,
            player.network_position(),
            self.spawn_packets.blocks.clone(),
            self.setup.game_mode,
        );
        start.pitch = restored.rotation.pitch;
        start.yaw = restored.rotation.yaw;
        push(&mut s.pending, start);
        s.pending
            .extend(self.spawn_packets.after_start.iter().cloned());
        s.pending.push(self.placing.content().to_vec());
        self.send_crafting_data(id, s)?;
        push(&mut s.pending, packets::attributes(runtime_id, self.tick));
        push(
            &mut s.pending,
            packets::abilities(unique_id, self.setup.game_mode),
        );
        s.view = Some(View {
            session: id,
            runtime_id,
            center: chunk_of(player.feet()),
            player,
            radius: 0,
            sent: HashSet::new(),
            queue: VecDeque::new(),
            waiting: HashMap::new(),
            arrived: Vec::new(),
            spawn: Vec::new(),
            probe: None,
            next_probe: now + PROBE_INTERVAL,
            reported: None,
            breaking: None,
            refused_breaks: 0,
            break_reported: None,
            inventory: restored.inventory,
            known: HashMap::new(),
            dirty: Vec::new(),
            resync: false,
            drops: TokenBucket::new(
                inventory::DROPS_PER_SECOND,
                inventory::DROP_BURST,
                self.elapsed(now),
            ),
            refused_stacks: 0,
            health: restored.health,
            placing: placing::Placing::new(self.elapsed(now)),
            container: containers::Viewer::default(),
            eating: None,
        });
        health::sync_attributes(s);
        self.send_inventory(s);
        s.stage = Stage::ChunkRadius;
        s.deadline = now + SPAWN_TIMEOUT;
        Ok(())
    }

    fn chunk_radius(
        &mut self,
        s: &mut Session,
        p: &RequestChunkRadius,
        now: Instant,
    ) -> Result<(), End> {
        let verdict = s.budgets.on_chunk_requests(self.elapsed(now), 1);
        if !self.allow(s, verdict)? {
            return Ok(());
        }
        let Some(mut view) = s.view.take() else {
            return Ok(());
        };
        let mut radius = u32::try_from(p.chunk_radius.max(0))
            .unwrap_or(0)
            .clamp(MIN_CHUNK_RADIUS, self.setup.view_distance);
        if u32::from(p.max_chunk_radius) >= MIN_CHUNK_RADIUS {
            radius = radius.min(u32::from(p.max_chunk_radius));
        }
        view.radius = radius;
        push(
            &mut s.pending,
            ChunkRadiusUpdated {
                chunk_radius: i32::try_from(radius).unwrap_or(i32::MAX),
            },
        );
        self.refresh(&mut view, &mut s.pending, None);
        let spawning = s.stage == Stage::ChunkRadius;
        if spawning {
            view.spawn = view.queue.iter().take(SPAWN_CHUNKS).copied().collect();
            s.stage = Stage::Spawning;
        }
        s.view = Some(view);
        if spawning {
            self.stream_chunks(s, SPAWN_CHUNKS)?;
            self.finish_spawn(s);
        }
        Ok(())
    }

    fn input(&mut self, s: &mut Session, p: &PlayerAuthInput, now: Instant) -> Result<(), End> {
        if self.dead_input(s, p, now)? {
            if let Some(request) = &p.item_stack_request {
                self.stack_requests(s, std::slice::from_ref(&**request), now)?;
            }
            return Ok(());
        }
        self.auth_item_interaction(s, p, now)?;
        let elapsed = self.elapsed(now);
        let Some(view) = s.view.as_mut() else {
            return Ok(());
        };
        let world = WorldView::new(&self.region, &self.solids);
        let outcome = view.player.handle_input(
            p,
            InputContext {
                now: elapsed,
                server_tick: self.tick,
            },
            &world,
        );
        if let Some(correction) = outcome.correction {
            push(&mut s.pending, correction);
        }
        if matches!(outcome.verdict, Verdict::Kick(_) | Verdict::Block(..)) {
            return Err(End::Verdict(outcome.verdict));
        }
        report_movement(view, s.name.as_deref(), now);
        let center = chunk_of(view.player.feet());
        if center != view.center && view.radius > 0 {
            let previous = view.center;
            view.center = center;
            if let Some(mut view) = s.view.take() {
                self.refresh(&mut view, &mut s.pending, Some(previous));
                s.view = Some(view);
            }
        }
        self.block_actions(s, p, outcome.verdict, now);
        if let Some(request) = &p.item_stack_request
            && s.stage == Stage::Playing
        {
            self.stack_requests(s, std::slice::from_ref(&**request), now)?;
        }
        Ok(())
    }

    fn latency(
        &mut self,
        s: &mut Session,
        p: &NetworkStackLatency,
        now: Instant,
    ) -> Result<(), End> {
        let elapsed = self.elapsed(now);
        let Some(view) = s.view.as_mut() else {
            return Ok(());
        };
        let Some((stamp, sent)) = view.probe else {
            return Ok(());
        };
        if !probe_matches(stamp, p.timestamp) {
            return Ok(());
        }
        view.probe = None;
        let verdict = view
            .player
            .guard_mut()
            .latency
            .on_sample(elapsed, now.saturating_duration_since(sent));
        self.allow(s, verdict).map(|_| ())
    }

    fn tick_session(&mut self, s: &mut Session, now: Instant) -> Result<(), End> {
        if s.stage != Stage::Playing && now >= s.deadline {
            return Err(End::Disconnect(DisconnectReason::TIMEOUT, "Timed out"));
        }
        let Some(view) = s.view.as_mut() else {
            return Ok(());
        };
        if s.stage == Stage::Playing {
            let world = WorldView::new(&self.region, &self.solids);
            let outcome = view.player.on_server_tick(
                InputContext {
                    now: self.elapsed(now),
                    server_tick: self.tick,
                },
                &world,
            );
            if let Some(packet) = resent_teleport(view, &outcome, self.tick) {
                push(&mut s.pending, packet);
            }
            if matches!(outcome.verdict, Verdict::Kick(_) | Verdict::Block(..)) {
                return Err(End::Verdict(outcome.verdict));
            }
            report_movement(view, s.name.as_deref(), now);
            if let Some((_, sent)) = view.probe
                && now.saturating_duration_since(sent) >= PROBE_TIMEOUT
            {
                view.probe = None;
                let verdict = view
                    .player
                    .guard_mut()
                    .latency
                    .on_sample(self.elapsed(now), PROBE_TIMEOUT);
                self.allow(s, verdict)?;
            } else if view.probe.is_none() && now >= view.next_probe {
                let stamp = self.next_probe;
                self.next_probe = (self.next_probe % 1_000_000).saturating_add(1);
                view.probe = Some((stamp, now));
                view.next_probe = now + PROBE_INTERVAL;
                push(
                    &mut s.pending,
                    NetworkStackLatency {
                        timestamp: stamp,
                        needs_response: true,
                    },
                );
            }
        }
        self.tick_health(s);
        if s.view.as_ref().is_some_and(|v| v.radius > 0) {
            self.stream_chunks(s, CHUNKS_PER_TICK)?;
            self.finish_spawn(s);
        }
        self.flush_inventory(s);
        Ok(())
    }

    fn unload_far_chunks(&mut self) {
        let views: HashSet<(ChunkPos, i64)> = self
            .sessions
            .values()
            .filter_map(|s| s.view.as_ref())
            .map(|v| (v.center, i64::from(v.radius) + UNLOAD_MARGIN))
            .collect();
        let mut keep = kept_chunks(&self.loaded, &views);
        if keep.len() == self.loaded.len() {
            return;
        }
        let far: Vec<ChunkPos> = self
            .loaded
            .iter()
            .copied()
            .filter(|pos| !keep.contains(pos))
            .collect();
        for pos in far {
            if self.release_chunk(pos) {
                self.region_full = false;
            } else {
                keep.insert(pos);
            }
        }
        self.loaded = keep;
    }

    fn flush(&mut self, id: SessionId, s: &mut Session) -> Result<(), End> {
        if s.pending.is_empty() {
            return Ok(());
        }
        let pending = std::mem::take(&mut s.pending);
        let messages = codec::encode_batches(&pending, s.compression).map_err(|e| {
            crate::error!("session {}: cannot encode a batch: {e}", id.get());
            End::Quiet
        })?;
        for message in messages {
            if self.outbox.send(id, message).is_err() {
                crate::warn!("session {}: outgoing queue full", id.get());
                return Err(End::Quiet);
            }
        }
        Ok(())
    }

    fn farewell(&self, s: &Session, packet: ServerPacket) -> Option<Vec<u8>> {
        let bytes = codec::encode_packet(&packet).ok()?;
        codec::encode_batches(&[bytes], s.compression)
            .ok()?
            .into_iter()
            .next()
    }

    fn end(&mut self, id: SessionId, mut s: Session, end: End, now: Instant) {
        self.release_containers(&mut s);
        self.leave(&s);
        self.forget_chunks(&s);
        let label = s
            .name
            .clone()
            .unwrap_or_else(|| format!("session {}", id.get()));
        match end {
            End::Disconnect(reason, message) => {
                let _ = self.flush(id, &mut s);
                let farewell = self.farewell(&s, packets::disconnect(reason, message).into());
                self.outbox.disconnect(id, farewell);
                crate::info!("{label} disconnected: {message}");
            }
            End::Refuse(status) => {
                let _ = self.flush(id, &mut s);
                let farewell = self.farewell(&s, PlayStatus { status }.into());
                self.outbox.disconnect(id, farewell);
                crate::info!("{label} refused: {status:?}");
            }
            End::Verdict(verdict) => {
                let xuid = s.identity.xuid;
                match self.recidivism.on_kick(xuid, self.elapsed(now), verdict) {
                    Verdict::Block(reason, duration) => {
                        self.outbox.forget(id);
                        self.outbox.disconnect(id, None);
                        crate::warn!("{label} blocked for {}s: {reason:?}", duration.as_secs());
                    }
                    other => {
                        let reason = other.reason().unwrap_or(Reason::PacketRate);
                        let _ = self.flush(id, &mut s);
                        let farewell = self.farewell(
                            &s,
                            packets::disconnect(DisconnectReason::KICKED, "Kicked by the server")
                                .into(),
                        );
                        self.outbox.disconnect(id, farewell);
                        crate::info!("{label} kicked: {reason:?}");
                    }
                }
            }
            End::Strike(why) => {
                self.outbox.strike(id);
                crate::info!("{label} dropped: {why}");
            }
            End::Quiet => {
                self.outbox.forget(id);
                self.outbox.disconnect(id, None);
            }
        }
    }
}

fn report_movement(view: &mut View, name: Option<&str>, now: Instant) {
    let Some(reason) = view.player.guard_mut().movement.take_suppressed() else {
        return;
    };
    if view
        .reported
        .is_some_and(|last| now.saturating_duration_since(last) < MOVEMENT_REPORT_INTERVAL)
    {
        return;
    }
    view.reported = Some(now);
    crate::info!(
        "{} would be kicked for {reason:?} (guard movement = \"log\")",
        name.unwrap_or("a player")
    );
}

fn resent_teleport(view: &View, outcome: &TickOutcome, tick: u64) -> Option<MovePlayer> {
    let position = outcome.teleport?;
    let rotation = view.player.rotation();
    Some(MovePlayer {
        entity_runtime_id: view.runtime_id,
        position,
        pitch: rotation.pitch,
        yaw: rotation.yaw,
        head_yaw: rotation.head_yaw,
        mode: MoveMode::Teleport,
        on_ground: view.player.on_ground(),
        ridden_entity_runtime_id: 0,
        teleport: Some(TeleportData {
            cause: 0,
            source_entity_type: 0,
        }),
        tick,
    })
}

fn push<P: Into<ServerPacket>>(pending: &mut Vec<Vec<u8>>, packet: P) {
    match codec::encode_packet(&packet.into()) {
        Ok(bytes) => pending.push(bytes),
        Err(e) => crate::error!("cannot encode a packet: {e}"),
    }
}

fn outdated(client_protocol: i32) -> PlayStatusKind {
    if client_protocol < PROTOCOL_VERSION {
        PlayStatusKind::LoginFailedClient
    } else {
        PlayStatusKind::LoginFailedServer
    }
}

fn packet_id(raw: &[u8]) -> u32 {
    let mut r = lesslands_proto::Reader::new(raw);
    r.var_u32().map_or(0, |v| v & 0x3FF)
}

fn probe_matches(stamp: i64, reply: i64) -> bool {
    reply == stamp
        || stamp.checked_mul(1_000_000) == Some(reply)
        || stamp.checked_mul(1000) == Some(reply)
}

fn chunk_of(feet: Vec3) -> ChunkPos {
    ChunkPos::new((feet.x.floor() as i32) >> 4, (feet.z.floor() as i32) >> 4)
}

fn within(pos: ChunkPos, center: ChunkPos, radius: i64) -> bool {
    let dx = i64::from(pos.x) - i64::from(center.x);
    let dz = i64::from(pos.z) - i64::from(center.z);
    dx.saturating_mul(dx).saturating_add(dz.saturating_mul(dz)) <= radius.saturating_mul(radius)
}

fn kept_chunks(loaded: &HashSet<ChunkPos>, views: &HashSet<(ChunkPos, i64)>) -> HashSet<ChunkPos> {
    let mut keep = HashSet::with_capacity(loaded.len());
    for &(center, radius) in views {
        let r = i32::try_from(radius).unwrap_or(0);
        for dx in -r..=r {
            for dz in -r..=r {
                let pos = ChunkPos::new(center.x.saturating_add(dx), center.z.saturating_add(dz));
                if loaded.contains(&pos) && within(pos, center, radius) {
                    keep.insert(pos);
                }
            }
        }
    }
    keep
}

fn refresh_view(view: &mut View, pending: &mut Vec<Vec<u8>>) {
    let r = i64::from(view.radius);
    let center = view.center;
    view.sent.retain(|p| within(*p, center, r));
    let mut wanted = Vec::new();
    let ri = i32::try_from(view.radius).unwrap_or(0);
    for dx in -ri..=ri {
        for dz in -ri..=ri {
            let pos = ChunkPos::new(center.x.saturating_add(dx), center.z.saturating_add(dz));
            if within(pos, center, r)
                && !view.sent.contains(&pos)
                && !view.waiting.contains_key(&pos)
            {
                wanted.push((dx * dx + dz * dz, pos));
            }
        }
    }
    wanted.sort_by_key(|(d, p)| (*d, p.x, p.z));
    view.queue = wanted.into_iter().map(|(_, p)| p).collect();
    let feet = view.player.feet();
    push(
        pending,
        NetworkChunkPublisherUpdate {
            position: WireBlockPos {
                x: feet.x.floor() as i32,
                y: feet.y.floor() as i32,
                z: feet.z.floor() as i32,
            },
            radius: view.radius.saturating_mul(16),
            saved_chunks: Vec::new(),
        },
    );
}

#[cfg(test)]
mod login_tests;

#[cfg(test)]
mod players_tests;

#[cfg(test)]
mod chests_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_accept_known_scalings() {
        assert!(probe_matches(7, 7_000_000));
        assert!(probe_matches(7, 7000));
        assert!(probe_matches(7, 7));
        assert!(!probe_matches(7, 8_000_000));
        assert!(!probe_matches(i64::MAX, -1));
    }

    #[test]
    fn kept_chunks_match_a_scan_of_every_view() {
        let loaded: HashSet<ChunkPos> = (-40..40)
            .flat_map(|x| (-40..40).map(move |z| ChunkPos::new(x, z)))
            .collect();
        let views: HashSet<(ChunkPos, i64)> = [
            (ChunkPos::new(0, 0), 4),
            (ChunkPos::new(3, 1), 4),
            (ChunkPos::new(-30, 25), 10),
            (ChunkPos::new(60, 60), 4),
        ]
        .into_iter()
        .collect();
        let naive: HashSet<ChunkPos> = loaded
            .iter()
            .copied()
            .filter(|p| views.iter().any(|(c, r)| within(*p, *c, *r)))
            .collect();
        assert_eq!(kept_chunks(&loaded, &views), naive);
        assert!(kept_chunks(&loaded, &HashSet::new()).is_empty());
    }

    #[test]
    fn chunk_circles_are_inclusive() {
        let c = ChunkPos::new(0, 0);
        assert!(within(ChunkPos::new(2, 0), c, 2));
        assert!(!within(ChunkPos::new(2, 1), c, 2));
        assert!(within(
            ChunkPos::new(i32::MIN, 0),
            ChunkPos::new(i32::MIN, 0),
            0
        ));
        assert_eq!(
            chunk_of(Vec3 {
                x: -0.5,
                y: 0.0,
                z: 31.9
            }),
            ChunkPos::new(-1, 1)
        );
    }
}
