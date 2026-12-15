use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use lesslands_auth::{AuthError, Jwks, VerifiedIdentity};
use lesslands_guard::GuardConfig;
use lesslands_net::session::{DisconnectReason as NetReason, NetCommand, NetEvent, SessionId};
use lesslands_proto::Writer;
use lesslands_proto::batch;
use lesslands_proto::compression::{self, DEFAULT_LEVEL};
use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::login::PlayStatusKind;
use lesslands_proto::packets::player_auth_input::{
    InputFlag, InputFlags, InputMode, InteractionModel, PlayMode,
};
use lesslands_proto::packets::resource_packs::PackResponse;
use lesslands_proto::packets::{
    ClientPacket, Login, PROTOCOL_VERSION, PlayerAuthInput, RequestChunkRadius,
    RequestNetworkSettings, ResourcePackClientResponse, ServerPacket, SetLocalPlayerAsInitialised,
    StartGame,
};
use lesslands_sim::inventory::{Inventory, Place};
use lesslands_sim::movement::{Body, Controls, SolidBlocks, WorldView, step};
use lesslands_sim::survival::{DamageSource, Stats};
use lesslands_storage::store::PLAYERS_DIR;
use lesslands_storage::{Blocks, Storage, WorldStore};
use lesslands_types::ChunkPos;
use lesslands_world::{BlockIdMode, BlockStates, FlatGenerator, Region, Stack, Vanilla};
use tokio::sync::watch;

use super::codec::{self, Compression};
use super::health::Health;
use super::logins::{LoginLimits, Verifier};
use super::players::Profile;
use super::{Clock, Game, GameSetup, Mode, TICK, World};
use crate::persist::Persisting;
use crate::test_keys::{self, NOW_UNIX};

pub(super) type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;
pub(super) type TestResult = AnyResult<()>;

const THRESHOLD: u16 = 256;
pub(super) const XUID: u64 = 2_535_400_000_000_077;
const WAIT: Duration = Duration::from_secs(30);

pub(super) struct TempWorld(pub(super) PathBuf);

impl TempWorld {
    pub(super) fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lesslands-players-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }

    fn players(&self) -> PathBuf {
        self.0.join(PLAYERS_DIR)
    }
}

impl Drop for TempWorld {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn verifier(base: VerifiedIdentity) -> Verifier {
    Arc::new(move |request: &[u8], _: &Jwks, _: u64| {
        let xuid = std::str::from_utf8(request)
            .ok()
            .and_then(|t| t.parse::<u64>().ok())
            .ok_or(AuthError::AuthenticationTypeRefused)?;
        Ok(VerifiedIdentity {
            xuid,
            name: format!("P{}", xuid % 1000),
            ..base.clone()
        })
    })
}

fn message(packet: ClientPacket, compressed: bool) -> AnyResult<Vec<u8>> {
    let mut w = Writer::new();
    packet.encode(&mut w)?;
    let body = batch::join([w.into_inner().as_slice()])?;
    Ok(if compressed {
        compression::compress(&body, THRESHOLD, DEFAULT_LEVEL)
    } else {
        body
    })
}

fn decode(message: &[u8]) -> AnyResult<Vec<ServerPacket>> {
    let payload = codec::decode_batch(
        message,
        Compression::On {
            threshold: THRESHOLD,
        },
        codec::PLAY_LIMIT,
    )?;
    let mut out = Vec::new();
    for raw in codec::split(&payload, codec::PLAY_LIMIT)? {
        out.push(ServerPacket::decode(raw)?.1);
    }
    Ok(out)
}

pub(super) struct Server {
    pub(super) game: Game,
    storage: Storage,
    base: VerifiedIdentity,
    now: Instant,
    pub(super) seen: HashMap<SessionId, Vec<ServerPacket>>,
    pub(super) ended: HashMap<SessionId, Vec<ServerPacket>>,
    next: u64,
}

impl Server {
    pub(super) fn start(dir: &Path) -> AnyResult<Self> {
        let states = BlockStates::vanilla()?;
        let generator = FlatGenerator::vanilla(&states)?;
        let spawn = generator.spawn();
        let log: lesslands_storage::Log = Arc::new(|_, _| {});
        let (store, _) = WorldStore::open(
            dir,
            &lesslands_storage::Identity {
                seed: 7,
                generator: "flat".into(),
                generator_settings: "players".into(),
                generator_version: 1,
            },
            spawn,
            Arc::new(Blocks::new(&states)),
            lesslands_storage::Options::default(),
            Arc::clone(&log),
        )?;
        let storage = Storage::start(store, lesslands_storage::Settings::default(), log)?;
        let generation = lesslands_worldgen::Service::start(
            lesslands_worldgen::Settings {
                threads: 1,
                ..lesslands_worldgen::Settings::default()
            },
            Arc::new(Persisting::new(Arc::new(generator), storage.saver())),
        )?;
        let source = storage.source(Arc::new(generation));
        let base = test_keys::identity()?;
        let jwks = Arc::new(Jwks::from_json(test_keys::jwks_json()?.as_bytes())?);
        let (_jwks_tx, jwks_rx) = watch::channel(Some(jwks));
        let now = Instant::now();
        let mut game = Game::with_verifier(
            GameSetup {
                name: "players".into(),
                game_mode: Mode::Survival,
                max_players: 8,
                view_distance: 3,
                compression_threshold: THRESHOLD,
                seed: 7,
                ids: BlockIdMode::Hashes,
                guard: GuardConfig::default(),
                login: LoginLimits::default(),
                entities: lesslands_entity::Caps::default(),
                max_entities: 4096,
            },
            World {
                states,
                spawn,
                source: Box::new(source),
                vanilla: Vanilla::load()?,
            },
            jwks_rx,
            now,
            verifier(base.clone()),
        )?;
        game.attach_storage(storage.saver(), None, now);
        Ok(Self {
            game,
            storage,
            base,
            now,
            seen: HashMap::new(),
            ended: HashMap::new(),
            next: 1,
        })
    }

    fn clock(&self) -> Clock {
        Clock {
            now: self.now,
            unix: NOW_UNIX,
        }
    }

    fn collect(&mut self) -> TestResult {
        for command in self.game.take_commands() {
            match command {
                NetCommand::Send { session, message } => {
                    let packets = decode(&message)?;
                    self.seen.entry(session).or_default().extend(packets);
                }
                NetCommand::Disconnect { session, farewell } => {
                    let packets = match farewell {
                        Some(m) => decode(&m)?,
                        None => Vec::new(),
                    };
                    self.ended.insert(session, packets);
                }
                NetCommand::Strike { .. } | NetCommand::Silence { .. } => {}
            }
        }
        Ok(())
    }

    fn settle(&mut self) -> TestResult {
        let give_up = Instant::now() + WAIT;
        loop {
            let clock = self.clock();
            self.game.poll_logins(clock);
            self.game.poll_profiles(clock.now);
            self.collect()?;
            let loading = self
                .game
                .sessions
                .values()
                .any(|s| matches!(s.profile, Profile::Loading { .. }));
            if self.game.verifying() == 0 && self.game.chunks_in_flight() == 0 && !loading {
                return Ok(());
            }
            if Instant::now() > give_up {
                return Err("the server never settled".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub(super) fn step(&mut self) -> TestResult {
        self.settle()?;
        self.now += TICK;
        let clock = self.clock();
        self.game.tick(clock);
        self.collect()
    }

    pub(super) fn send(&mut self, id: SessionId, packet: ClientPacket) -> TestResult {
        let bytes = message(packet, true)?;
        let clock = self.clock();
        self.game.handle_event(
            NetEvent::Message {
                session: id,
                message: bytes,
            },
            clock,
        );
        self.collect()
    }

    pub(super) fn until(&mut self, mut done: impl FnMut(&Self) -> bool) -> TestResult {
        for _ in 0..400 {
            if done(self) {
                return Ok(());
            }
            self.step()?;
        }
        Err("condition not reached".into())
    }

    pub(super) fn packets(&self, id: SessionId) -> &[ServerPacket] {
        self.seen.get(&id).map_or(&[], Vec::as_slice)
    }

    fn login(&mut self, xuid: u64) -> AnyResult<SessionId> {
        let id = SessionId::from_raw(self.next);
        self.next += 1;
        let clock = self.clock();
        self.game.handle_event(
            NetEvent::Connected {
                session: id,
                address: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 9)), 40_000),
                identity: Box::new(VerifiedIdentity {
                    xuid,
                    ..self.base.clone()
                }),
            },
            clock,
        );
        let settings = message(
            RequestNetworkSettings {
                client_protocol: PROTOCOL_VERSION,
            }
            .into(),
            false,
        )?;
        self.game.handle_event(
            NetEvent::Message {
                session: id,
                message: settings,
            },
            clock,
        );
        let _ = self.game.take_commands();
        self.send(
            id,
            Login {
                client_protocol: PROTOCOL_VERSION,
                connection_request: xuid.to_string().into_bytes(),
            }
            .into(),
        )?;
        self.settle()?;
        self.collect()?;
        let success = self.packets(id).iter().any(|p| {
            matches!(p, ServerPacket::PlayStatus(s) if s.status == PlayStatusKind::LoginSuccess)
        });
        if !success {
            return Err(format!("no login success: {:?}", self.ended.get(&id)).into());
        }
        self.send(
            id,
            ResourcePackClientResponse {
                response: PackResponse::Completed,
            }
            .into(),
        )?;
        Ok(id)
    }

    pub(super) fn join(&mut self, xuid: u64) -> AnyResult<(SessionId, StartGame)> {
        let id = self.login(xuid)?;
        self.until(|s| {
            s.ended.contains_key(&id)
                || s.packets(id)
                    .iter()
                    .any(|p| matches!(p, ServerPacket::StartGame(_)))
        })?;
        let start = self
            .packets(id)
            .iter()
            .find_map(|p| match p {
                ServerPacket::StartGame(s) => Some((**s).clone()),
                _ => None,
            })
            .ok_or_else(|| format!("no StartGame: {:?}", self.ended.get(&id)))?;
        self.send(
            id,
            RequestChunkRadius {
                chunk_radius: 3,
                max_chunk_radius: 3,
            }
            .into(),
        )?;
        self.until(|s| {
            s.packets(id).iter().any(|p| {
                matches!(p, ServerPacket::PlayStatus(p) if p.status == PlayStatusKind::PlayerSpawn)
            })
        })?;
        self.send(
            id,
            SetLocalPlayerAsInitialised {
                entity_runtime_id: start.entity_runtime_id,
            }
            .into(),
        )?;
        self.step()?;
        Ok((id, start))
    }

    pub(super) fn leave(&mut self, id: SessionId) -> TestResult {
        let clock = self.clock();
        self.game.handle_event(
            NetEvent::Disconnected {
                session: id,
                reason: NetReason::Closed,
            },
            clock,
        );
        self.collect()
    }

    pub(super) fn stop(mut self) -> AnyResult<lesslands_storage::Stats> {
        self.game.shutdown(self.now);
        self.collect()?;
        drop(self.game);
        Ok(self.storage.close())
    }

    fn state(&self, id: SessionId) -> AnyResult<State> {
        let view = self
            .game
            .sessions
            .get(&id)
            .and_then(|s| s.view.as_ref())
            .ok_or("no view")?;
        Ok(State {
            feet: view.player.feet(),
            yaw: view.player.rotation().yaw,
            pitch: view.player.rotation().pitch,
            stats: view.health.vitals().stats(),
            alive: view.health.alive(),
            stacks: stacks(&view.inventory),
        })
    }

    pub(super) fn walk(&mut self, id: SessionId, ticks: u64) -> TestResult {
        let states = BlockStates::vanilla()?;
        let generator = FlatGenerator::vanilla(&states)?;
        let mut region = Region::whole_world(256);
        for x in -4..=4 {
            for z in -4..=4 {
                region.adopt(generator.generate(ChunkPos::new(x, z)))?;
            }
        }
        let solids = SolidBlocks::from_states(&states);
        let mut body = Body::at_feet(self.state(id)?.feet);
        let mut tick = 0u64;
        let first = input(&body, &Controls::default(), 1, true);
        self.send(id, first.into())?;
        self.step()?;
        tick += 1;
        let controls = Controls {
            raw_move: Vec2 { x: 0.0, y: 1.0 },
            yaw: 90.0,
            ..Controls::default()
        };
        for _ in 0..ticks {
            step(&mut body, &controls, &WorldView::new(&region, &solids));
            tick += 1;
            self.send(id, input(&body, &controls, tick, false).into())?;
            self.step()?;
        }
        Ok(())
    }
}

fn input(body: &Body, controls: &Controls, tick: u64, teleported: bool) -> PlayerAuthInput {
    let mut flags = InputFlags::default();
    if body.vertical_collision {
        flags.insert(InputFlag::VerticalCollision);
    }
    if teleported {
        flags.insert(InputFlag::HandledTeleport);
    }
    PlayerAuthInput {
        pitch: 12.5,
        yaw: controls.yaw,
        position: body.network_position(),
        move_vector: controls.raw_move,
        head_yaw: controls.yaw,
        input_flags: flags,
        input_mode: InputMode::Mouse,
        play_mode: PlayMode::Normal,
        interaction_model: InteractionModel::Crosshair,
        interact_pitch: 12.5,
        interact_yaw: controls.yaw,
        tick,
        delta: body.velocity,
        item_interaction: None,
        item_stack_request: None,
        block_actions: None,
        vehicle_rotation: None,
        client_predicted_vehicle: None,
        analogue_move_vector: controls.raw_move,
        camera_orientation: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        raw_move_vector: controls.raw_move,
    }
}

fn stacks(inventory: &Inventory) -> Vec<(Place, Stack)> {
    Inventory::places()
        .filter_map(|p| inventory.get(p).map(|s| (p, s.stack)))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
struct State {
    feet: Vec3,
    yaw: f32,
    pitch: f32,
    stats: Stats,
    alive: bool,
    stacks: Vec<(Place, Stack)>,
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3 && (a.z - b.z).abs() < 1e-3
}

fn same(a: &State, b: &State) -> bool {
    near(a.feet, b.feet)
        && a.yaw == b.yaw
        && a.pitch == b.pitch
        && a.stats == b.stats
        && a.alive == b.alive
        && a.stacks == b.stacks
}

fn play(server: &mut Server, id: SessionId) -> AnyResult<State> {
    server.game.give("P77", "diamond_pickaxe", 1)?;
    server.game.give("P77", "dirt", 40)?;
    server.game.give("P77", "iron_chestplate", 1)?;
    if let Some(view) = server
        .game
        .sessions
        .get_mut(&id)
        .and_then(|s| s.view.as_mut())
    {
        let chest = view
            .inventory
            .take(Place::Main(2), 1)
            .ok_or("no chestplate")?;
        view.inventory.set(Place::Armor(1), Some(chest));
        view.inventory.set(
            Place::Main(0),
            view.inventory.get(Place::Main(0)).map(|s| Stack {
                damage: 17,
                ..s.stack
            }),
        );
    }
    server.walk(id, 30)?;
    if let Some(view) = server
        .game
        .sessions
        .get_mut(&id)
        .and_then(|s| s.view.as_mut())
    {
        view.health = Health::restored(
            Mode::Survival,
            Stats {
                health: 17.0,
                absorption: 1.0,
                food: 15,
                saturation: 0.0,
                exhaustion: 1.5,
            },
        );
    }
    let state = server.state(id)?;
    let spawn = server.game.spawn_feet();
    assert!(
        (state.feet.x - spawn.x).abs() > 2.0 || (state.feet.z - spawn.z).abs() > 2.0,
        "{state:?}"
    );
    assert_eq!(state.pitch, 12.5);
    assert_eq!(state.stats.health, 17.0);
    assert_eq!(state.stacks.len(), 3);
    Ok(state)
}

fn assert_restored(
    start: &StartGame,
    server: &Server,
    id: SessionId,
    before: &State,
) -> TestResult {
    let after = server.state(id)?;
    assert!(same(before, &after), "{before:?}\n{after:?}");
    assert!(
        (start.player_position.y - (before.feet.y + 1.62)).abs() < 1e-3
            && (start.player_position.x - before.feet.x).abs() < 1e-3,
        "{:?}",
        start.player_position
    );
    assert_eq!((start.pitch, start.yaw), (before.pitch, before.yaw));
    let health = server.packets(id).iter().any(|p| {
        matches!(p, ServerPacket::UpdateAttributes(u)
            if u.attributes.iter().any(|a| a.name == "minecraft:health" && a.value == before.stats.health))
    });
    assert!(health, "the restored health was not sent");
    Ok(())
}

#[test]
fn a_player_comes_back_where_they_left_with_their_items() -> TestResult {
    let world = TempWorld::new("rejoin");
    let mut server = Server::start(&world.0)?;
    let (id, first) = server.join(XUID)?;
    let spawn = server.game.spawn_feet();
    assert!(near(
        Vec3 {
            x: first.player_position.x,
            y: first.player_position.y - 1.62,
            z: first.player_position.z
        },
        spawn
    ));
    let before = play(&mut server, id)?;
    server.leave(id)?;
    assert!(server.game.sessions.is_empty());

    let (again, start) = server.join(XUID)?;
    assert_restored(&start, &server, again, &before)?;

    let other = server.join(XUID + 1)?.0;
    let fresh = server.state(other)?;
    assert!(near(fresh.feet, spawn));
    assert!(fresh.stacks.is_empty());
    assert_eq!(fresh.stats.health, 20.0);

    let stats = server.stop()?;
    assert_eq!(stats.players_failed, 0);
    assert!(stats.players_saved >= 2, "{stats:?}");
    assert!(world.players().join(format!("{XUID}.lsp")).is_file());

    let mut server = Server::start(&world.0)?;
    let (id, start) = server.join(XUID)?;
    assert_restored(&start, &server, id, &before)?;
    let stats = server.stop()?;
    assert_eq!((stats.players_loaded, stats.players_failed), (1, 0));
    Ok(())
}

#[test]
fn a_second_login_takes_over_without_losing_or_copying_items() -> TestResult {
    let world = TempWorld::new("twin");
    let mut server = Server::start(&world.0)?;
    let (first, _) = server.join(XUID)?;
    let before = play(&mut server, first)?;
    let (second, start) = server.join(XUID)?;
    assert!(server.ended.contains_key(&first));
    assert!(!server.game.sessions.contains_key(&first));
    assert_restored(&start, &server, second, &before)?;
    server.game.give("P77", "stick", 5)?;
    let after = server.state(second)?;
    let (third, _) = server.join(XUID)?;
    assert!(server.ended.contains_key(&second));
    assert_eq!(server.state(third)?.stacks, after.stacks);
    server.stop()?;
    Ok(())
}

#[test]
fn a_player_who_left_dead_respawns_at_the_world_spawn_with_what_they_kept() -> TestResult {
    let world = TempWorld::new("dead");
    let mut server = Server::start(&world.0)?;
    let (id, _) = server.join(XUID)?;
    play(&mut server, id)?;
    server
        .game
        .damage_player(id, DamageSource::Void, 100.0)
        .ok_or("no damage")?;
    assert!(!server.state(id)?.alive);
    server.leave(id)?;
    let (id, _) = server.join(XUID)?;
    let state = server.state(id)?;
    assert!(state.alive);
    assert!(near(state.feet, server.game.spawn_feet()));
    assert_eq!(state.stats.health, 20.0);
    assert!(state.stacks.is_empty(), "{:?}", state.stacks);
    server.stop()?;
    Ok(())
}

#[test]
fn damaged_player_data_starts_fresh_and_unreadable_data_refuses_the_login() -> TestResult {
    let world = TempWorld::new("damaged");
    let mut server = Server::start(&world.0)?;
    std::fs::write(
        world.players().join(format!("{XUID}.lsp")),
        b"LSPLAYER garbage",
    )?;
    std::fs::create_dir_all(world.players().join(format!("{}.lsp", XUID + 1)))?;
    let (id, _) = server.join(XUID)?;
    let state = server.state(id)?;
    assert!(state.stacks.is_empty());
    assert!(near(state.feet, server.game.spawn_feet()));
    let aside = std::fs::read_dir(world.players())?
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".broken-"))
        .count();
    assert_eq!(aside, 1);

    let refused = server.login(XUID + 1)?;
    server.until(|s| s.ended.contains_key(&refused))?;
    assert!(!server.game.sessions.contains_key(&refused));
    assert!(world.players().join(format!("{}.lsp", XUID + 1)).is_dir());
    let stats = server.stop()?;
    assert_eq!(stats.players_set_aside, 1);
    Ok(())
}

#[test]
fn items_left_in_a_crafting_grid_are_saved_in_the_inventory() -> TestResult {
    let world = TempWorld::new("grid");
    let mut server = Server::start(&world.0)?;
    let (id, _) = server.join(XUID)?;
    server.game.give("P77", "oak_log", 3)?;
    server.game.give("P77", "stick", 2)?;
    let grid = |server: &mut Server, id| -> TestResult {
        let view = server
            .game
            .sessions
            .get_mut(&id)
            .and_then(|s| s.view.as_mut())
            .ok_or("no view")?;
        let log = view.inventory.take(Place::Main(0), 3).ok_or("no log")?;
        view.inventory.set(Place::Grid(0), Some(log));
        let stick = view.inventory.take(Place::Main(1), 2).ok_or("no stick")?;
        view.inventory.set(Place::Grid(3), Some(stick));
        Ok(())
    };
    grid(&mut server, id)?;
    let names = |state: &State| -> Vec<(Place, u8)> {
        state.stacks.iter().map(|(p, s)| (*p, s.count)).collect()
    };
    assert_eq!(
        names(&server.state(id)?),
        vec![(Place::Grid(0), 3), (Place::Grid(3), 2)]
    );
    let view = server
        .game
        .sessions
        .get(&id)
        .and_then(|s| s.view.as_ref())
        .ok_or("no view")?;
    let saved = super::players::snapshot(&server.game.item_table, Mode::Survival, view);
    let saved: Vec<(u8, &str, u8)> = saved
        .items
        .iter()
        .map(|i| (i.slot, i.name.as_str(), i.count))
        .collect();
    assert_eq!(
        saved,
        vec![(0, "minecraft:oak_log", 3), (1, "minecraft:stick", 2)]
    );
    server.leave(id)?;
    let (id, _) = server.join(XUID)?;
    assert_eq!(
        names(&server.state(id)?),
        vec![(Place::Main(0), 3), (Place::Main(1), 2)]
    );
    grid(&mut server, id)?;
    let stats = server.stop()?;
    assert_eq!(stats.players_failed, 0);
    let mut server = Server::start(&world.0)?;
    let (id, _) = server.join(XUID)?;
    assert_eq!(
        names(&server.state(id)?),
        vec![(Place::Main(0), 3), (Place::Main(1), 2)]
    );
    server.stop()?;
    Ok(())
}
