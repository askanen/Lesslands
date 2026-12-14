use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use lesslands_auth::{AuthError, Jwks, VerifiedIdentity};
use lesslands_guard::{GuardConfig, Reason, Verdict};
use lesslands_net::session::{NetCommand, NetEvent, SessionId};
use lesslands_proto::Writer;
use lesslands_proto::batch;
use lesslands_proto::compression::{self, DEFAULT_LEVEL};
use lesslands_proto::packets::login::{DisconnectReason, PlayStatusKind};
use lesslands_proto::packets::{
    ClientPacket, Login, PROTOCOL_VERSION, RequestNetworkSettings, ServerPacket,
};
use lesslands_world::{BlockIdMode, BlockStates, FlatGenerator, Vanilla};
use tokio::sync::watch;

use super::codec::{self, Compression};
use super::logins::{LoginLimits, Verifier};
use super::{BUSY, Clock, End, Game, GameSetup, LOGIN_TIMEOUT, Mode, Stage, TICK, World};
use crate::test_keys::{self, NOW_UNIX};

type TestResult = Result<(), Box<dyn std::error::Error>>;
type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

const THRESHOLD: u16 = 256;
const XUID_BASE: u64 = 2_535_400_000_000_000;
const UNKNOWN_ID: u32 = 0x3FE;

struct Gate {
    open: Mutex<bool>,
    changed: Condvar,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            open: Mutex::new(false),
            changed: Condvar::new(),
        })
    }

    fn wait(&self) {
        let Ok(mut open) = self.open.lock() else {
            return;
        };
        let give_up = Instant::now() + Duration::from_secs(5);
        while !*open {
            let left = give_up.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            match self.changed.wait_timeout(open, left) {
                Ok((guard, _)) => open = guard,
                Err(_) => return,
            }
        }
    }

    fn release(&self) {
        if let Ok(mut open) = self.open.lock() {
            *open = true;
        }
        self.changed.notify_all();
    }
}

fn request(xuid: u64, sleep_ms: u64) -> Vec<u8> {
    format!("{xuid} {sleep_ms}").into_bytes()
}

fn fake(
    base: VerifiedIdentity,
    gate: Option<Arc<Gate>>,
    seen: Arc<Mutex<Vec<String>>>,
) -> Verifier {
    Arc::new(move |request: &[u8], jwks: &Jwks, _unix: u64| {
        if let Ok(mut seen) = seen.lock() {
            seen.extend(jwks.key_ids().map(str::to_owned));
        }
        if let Some(gate) = &gate {
            gate.wait();
        }
        let text =
            std::str::from_utf8(request).map_err(|_| AuthError::AuthenticationTypeRefused)?;
        let (xuid, sleep_ms) = text
            .split_once(' ')
            .and_then(|(x, s)| Some((x.parse::<u64>().ok()?, s.parse::<u64>().ok()?)))
            .ok_or(AuthError::AuthenticationTypeRefused)?;
        std::thread::sleep(Duration::from_millis(sleep_ms));
        Ok(VerifiedIdentity {
            xuid,
            name: format!("P{}", xuid.wrapping_sub(XUID_BASE)),
            ..base.clone()
        })
    })
}

fn client_message(packet: ClientPacket, compressed: bool) -> AnyResult<Vec<u8>> {
    let mut w = Writer::new();
    packet.encode(&mut w)?;
    let raw = w.into_inner();
    let body = batch::join([raw.as_slice()])?;
    Ok(if compressed {
        compression::compress(&body, THRESHOLD, DEFAULT_LEVEL)
    } else {
        body
    })
}

fn period_two_message(len: usize) -> AnyResult<Vec<u8>> {
    let mut w = Writer::new();
    w.var_u32(UNKNOWN_ID);
    let mut packet = w.into_inner();
    let body = len.saturating_sub(packet.len() + 8);
    packet.extend([0x5Au8, 0xA5].iter().copied().cycle().take(body));
    let batch = batch::join([packet.as_slice()])?;
    Ok(compression::compress(&batch, 1, 10))
}

fn unknown_message(compressed: bool) -> AnyResult<Vec<u8>> {
    let mut w = Writer::new();
    w.var_u32(UNKNOWN_ID);
    w.u8(1);
    let raw = w.into_inner();
    let body = batch::join([raw.as_slice()])?;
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

#[derive(Default)]
struct Seen {
    packets: Vec<ServerPacket>,
    farewell: Option<Vec<ServerPacket>>,
    struck: bool,
}

struct Rig {
    game: Game,
    base: VerifiedIdentity,
    start: Instant,
    jwks: watch::Sender<Option<Arc<Jwks>>>,
    seen: HashMap<SessionId, Seen>,
    order: Vec<SessionId>,
}

impl Rig {
    fn new(
        limits: LoginLimits,
        gate: Option<Arc<Gate>>,
    ) -> AnyResult<(Self, Arc<Mutex<Vec<String>>>)> {
        let base = test_keys::identity()?;
        let jwks = Arc::new(Jwks::from_json(test_keys::jwks_json()?.as_bytes())?);
        let (jwks_tx, jwks_rx) = watch::channel(Some(jwks));
        let states = BlockStates::vanilla()?;
        let generator = FlatGenerator::vanilla(&states)?;
        let kids = Arc::new(Mutex::new(Vec::new()));
        let start = Instant::now();
        let game = Game::with_verifier(
            GameSetup {
                name: "test".into(),
                game_mode: Mode::Survival,
                max_players: 256,
                view_distance: 2,
                compression_threshold: THRESHOLD,
                seed: 0,
                ids: BlockIdMode::Hashes,
                guard: GuardConfig::default(),
                login: limits,

                entities: lesslands_entity::Caps::default(),
                max_entities: 4096,
            },
            World {
                states,
                spawn: generator.spawn(),
                source: Box::new(lesslands_worldgen::Service::start(
                    lesslands_worldgen::Settings {
                        threads: 1,
                        ..lesslands_worldgen::Settings::default()
                    },
                    Arc::new(generator),
                )?),
                vanilla: Vanilla::load()?,
            },
            jwks_rx,
            start,
            fake(base.clone(), gate, Arc::clone(&kids)),
        )?;
        Ok((
            Self {
                game,
                base,
                start,
                jwks: jwks_tx,
                seen: HashMap::new(),
                order: Vec::new(),
            },
            kids,
        ))
    }

    fn clock(now: Instant) -> Clock {
        Clock {
            now,
            unix: NOW_UNIX,
        }
    }

    fn connect(&mut self, n: u64, ip: Ipv4Addr, now: Instant) -> AnyResult<SessionId> {
        self.connect_as(n, IpAddr::V4(ip), XUID_BASE + n, now)
    }

    fn connected(&mut self, n: u64, ip: IpAddr, xuid: u64, now: Instant) -> AnyResult<SessionId> {
        self.collect()?;
        let id = SessionId::from_raw(n);
        self.game.handle_event(
            NetEvent::Connected {
                session: id,
                address: SocketAddr::new(ip, 40_000),
                identity: Box::new(VerifiedIdentity {
                    xuid,
                    ..self.base.clone()
                }),
            },
            Self::clock(now),
        );
        Ok(id)
    }

    fn send(&mut self, id: SessionId, message: Vec<u8>, now: Instant) {
        self.game.handle_event(
            NetEvent::Message {
                session: id,
                message,
            },
            Self::clock(now),
        );
    }

    fn connect_as(&mut self, n: u64, ip: IpAddr, xuid: u64, now: Instant) -> AnyResult<SessionId> {
        let id = self.connected(n, ip, xuid, now)?;
        let settings = client_message(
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
            Self::clock(now),
        );
        let _ = self.game.take_commands();
        Ok(id)
    }

    fn login(&mut self, id: SessionId, request: Vec<u8>, now: Instant) -> TestResult {
        let message = client_message(
            Login {
                client_protocol: PROTOCOL_VERSION,
                connection_request: request,
            }
            .into(),
            true,
        )?;
        self.game.handle_event(
            NetEvent::Message {
                session: id,
                message,
            },
            Self::clock(now),
        );
        Ok(())
    }

    fn collect(&mut self) -> TestResult {
        for command in self.game.take_commands() {
            match command {
                NetCommand::Send { session, message } => {
                    let packets = decode(&message)?;
                    if packets.iter().any(is_login_success) {
                        self.order.push(session);
                    }
                    self.seen
                        .entry(session)
                        .or_default()
                        .packets
                        .extend(packets);
                }
                NetCommand::Disconnect { session, farewell } => {
                    let packets = match farewell {
                        Some(m) => decode(&m)?,
                        None => Vec::new(),
                    };
                    self.seen.entry(session).or_default().farewell = Some(packets);
                }
                NetCommand::Strike { session } => {
                    self.seen.entry(session).or_default().struck = true;
                }
                NetCommand::Silence { .. } => {}
            }
        }
        Ok(())
    }

    fn logged_in(&self, id: SessionId) -> bool {
        self.seen
            .get(&id)
            .is_some_and(|s| s.packets.iter().any(is_login_success))
    }

    fn farewell(&self, id: SessionId) -> Option<&[ServerPacket]> {
        self.seen.get(&id)?.farewell.as_deref()
    }

    fn settle(&mut self, give_up: Duration) -> TestResult {
        let until = Instant::now() + give_up;
        while self.game.verifying() > 0 {
            if Instant::now() > until {
                return Err("verifications never finished".into());
            }
            std::thread::sleep(Duration::from_millis(1));
            self.game.poll_logins(Self::clock(Instant::now()));
        }
        self.collect()
    }
}

fn is_login_success(p: &ServerPacket) -> bool {
    matches!(p, ServerPacket::PlayStatus(s) if s.status == PlayStatusKind::LoginSuccess)
}

fn is_busy(packets: &[ServerPacket]) -> bool {
    packets
        .iter()
        .any(|p| matches!(p, ServerPacket::Disconnect(d) if d.message.as_ref().is_some_and(|m| m.message == BUSY)))
}

fn ip(n: u64) -> Ipv4Addr {
    Ipv4Addr::from(0x0A00_0000 | u32::try_from(n).unwrap_or(0))
}

fn percentile(sorted: &[Duration], p: usize) -> Duration {
    let index = (sorted.len().saturating_sub(1) * p) / 100;
    sorted.get(index).copied().unwrap_or_default()
}

#[test]
fn a_login_burst_does_not_stretch_ticks() -> TestResult {
    const LOGINS: u64 = 64;
    const VERIFY_MS: u64 = 25;
    let limits = LoginLimits {
        workers: 4,
        queue: 64,
        per_ip: 4,
        ..LoginLimits::default()
    };
    let (mut rig, _) = Rig::new(limits, None)?;
    let mut ids = Vec::new();
    for n in 1..=LOGINS {
        ids.push(rig.connect(n, ip(n), Instant::now())?);
    }
    let burst = Instant::now();
    for (n, id) in (1..=LOGINS).zip(ids.iter().copied()) {
        rig.login(id, request(XUID_BASE + n, VERIFY_MS), Instant::now())?;
    }
    let queueing = burst.elapsed();
    assert_eq!(rig.game.verifying(), 64);

    let mut ticks = Vec::new();
    let until = Instant::now() + Duration::from_secs(20);
    while ids.iter().any(|id| !rig.logged_in(*id)) {
        if Instant::now() > until {
            return Err("logins never finished".into());
        }
        std::thread::sleep(Duration::from_millis(5));
        let started = Instant::now();
        rig.game.tick(Rig::clock(started));
        ticks.push(started.elapsed());
        rig.collect()?;
    }
    let total = burst.elapsed();
    ticks.sort();
    let worst = ticks.last().copied().unwrap_or_default();
    eprintln!(
        "{LOGINS} logins of {VERIFY_MS} ms on 4 workers: queued in {queueing:?}, all in {total:?}; \
         {} ticks, p50 {:?}, p99 {:?}, max {worst:?}",
        ticks.len(),
        percentile(&ticks, 50),
        percentile(&ticks, 99),
    );
    assert!(queueing < TICK, "queueing took {queueing:?}");
    assert!(worst < TICK, "a tick took {worst:?}");
    assert!(total >= Duration::from_millis(LOGINS * VERIFY_MS / 4));
    assert_eq!(rig.game.verifying(), 0);
    assert_eq!(rig.game.players().len(), 0);
    assert!(
        rig.game
            .sessions
            .values()
            .all(|s| matches!(s.stage, Stage::Packs { .. }))
    );
    Ok(())
}

#[test]
fn a_full_queue_refuses_logins() -> TestResult {
    let gate = Gate::new();
    let limits = LoginLimits {
        workers: 1,
        queue: 2,
        per_ip: 64,
        ..LoginLimits::default()
    };
    let (mut rig, _) = Rig::new(limits, Some(Arc::clone(&gate)))?;
    let now = Instant::now();
    let mut ids = Vec::new();
    for n in 1..=3 {
        let id = rig.connect(n, ip(1), now)?;
        rig.login(id, request(XUID_BASE + n, 0), now)?;
        ids.push(id);
    }
    rig.collect()?;
    let [first, second, third] = ids.as_slice() else {
        return Err("three sessions".into());
    };
    assert!(rig.farewell(*third).is_some_and(is_busy));
    assert_eq!(rig.game.sessions(), 2);
    assert_eq!(rig.game.verifying(), 2);

    gate.release();
    rig.settle(Duration::from_secs(10))?;
    assert!(rig.logged_in(*first));
    assert!(rig.logged_in(*second));
    assert!(!rig.logged_in(*third));

    let again = rig.connect(4, ip(1), now)?;
    rig.login(again, request(XUID_BASE + 4, 0), now)?;
    rig.settle(Duration::from_secs(10))?;
    assert!(rig.logged_in(again), "room is back once results are read");
    Ok(())
}

#[test]
fn one_address_cannot_hold_every_slot() -> TestResult {
    let gate = Gate::new();
    let limits = LoginLimits {
        workers: 1,
        queue: 64,
        per_ip: 2,
        ..LoginLimits::default()
    };
    let (mut rig, _) = Rig::new(limits, Some(Arc::clone(&gate)))?;
    let now = Instant::now();
    for n in 1..=3 {
        let id = rig.connect(n, ip(1), now)?;
        rig.login(id, request(XUID_BASE + n, 0), now)?;
    }
    let other = rig.connect(4, ip(2), now)?;
    rig.login(other, request(XUID_BASE + 4, 0), now)?;
    rig.collect()?;
    assert!(rig.farewell(SessionId::from_raw(3)).is_some_and(is_busy));
    assert_eq!(rig.game.verifying(), 3);

    let repeat = SessionId::from_raw(1);
    rig.login(repeat, request(XUID_BASE + 1, 0), now)?;
    assert_eq!(rig.game.verifying(), 3, "one verification per session");

    gate.release();
    rig.settle(Duration::from_secs(10))?;
    for n in [1, 2, 4] {
        assert!(rig.logged_in(SessionId::from_raw(n)), "session {n}");
    }
    Ok(())
}

#[test]
fn a_disconnect_during_verification_discards_the_result() -> TestResult {
    let gate = Gate::new();
    let (mut rig, _) = Rig::new(LoginLimits::default(), Some(Arc::clone(&gate)))?;
    let now = Instant::now();
    let gone = rig.connect(1, ip(1), now)?;
    rig.login(gone, request(XUID_BASE + 1, 0), now)?;
    let reused = rig.connect(2, ip(2), now)?;
    rig.login(reused, request(XUID_BASE + 2, 0), now)?;
    assert_eq!(rig.game.verifying(), 2);

    for id in [gone, reused] {
        rig.game.handle_event(
            NetEvent::Disconnected {
                session: id,
                reason: lesslands_net::session::DisconnectReason::Closed,
            },
            Rig::clock(now),
        );
    }
    let back = rig.connect(2, ip(2), now)?;
    rig.collect()?;
    rig.seen.clear();

    gate.release();
    rig.settle(Duration::from_secs(10))?;
    assert!(rig.seen.is_empty(), "nothing is sent for stale results");
    assert_eq!(rig.game.sessions(), 1);
    assert_eq!(
        rig.game.sessions.get(&back).map(|s| s.stage),
        Some(Stage::Login)
    );
    Ok(())
}

#[test]
fn results_may_come_back_in_any_order() -> TestResult {
    let limits = LoginLimits {
        workers: 2,
        queue: 8,
        per_ip: 8,
        ..LoginLimits::default()
    };
    let (mut rig, _) = Rig::new(limits, None)?;
    let now = Instant::now();
    let slow = rig.connect(1, ip(1), now)?;
    let fast = rig.connect(2, ip(2), now)?;
    rig.login(slow, request(XUID_BASE + 1, 300), now)?;
    rig.login(fast, request(XUID_BASE + 2, 0), now)?;
    rig.settle(Duration::from_secs(10))?;
    assert_eq!(rig.order, vec![fast, slow]);
    let name = |id: SessionId| rig.game.sessions.get(&id).and_then(|s| s.name.clone());
    assert_eq!(name(slow).as_deref(), Some("P1"));
    assert_eq!(name(fast).as_deref(), Some("P2"));
    Ok(())
}

#[test]
fn verification_uses_the_key_set_current_when_queued() -> TestResult {
    let gate = Gate::new();
    let (mut rig, kids) = Rig::new(LoginLimits::default(), Some(Arc::clone(&gate)))?;
    let now = Instant::now();
    let id = rig.connect(1, ip(1), now)?;
    rig.login(id, request(XUID_BASE + 1, 0), now)?;
    let replaced = test_keys::jwks_json()?.replace("\"K1\"", "\"K2\"");
    rig.jwks
        .send_replace(Some(Arc::new(Jwks::from_json(replaced.as_bytes())?)));
    gate.release();
    rig.settle(Duration::from_secs(10))?;
    assert!(rig.logged_in(id));
    let kids = kids.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(kids, vec!["K1".to_owned()]);
    Ok(())
}

#[test]
fn verifying_sessions_still_time_out() -> TestResult {
    let gate = Gate::new();
    let (mut rig, _) = Rig::new(LoginLimits::default(), Some(Arc::clone(&gate)))?;
    let start = rig.start;
    let id = rig.connect(1, ip(1), start)?;
    rig.login(id, request(XUID_BASE + 1, 0), start)?;
    rig.game.tick(Rig::clock(start + LOGIN_TIMEOUT + TICK));
    rig.collect()?;
    assert!(rig.farewell(id).is_some_and(|f| f.iter().any(|p| matches!(
        p,
        ServerPacket::Disconnect(d) if d.reason == DisconnectReason::TIMEOUT
    ))));
    assert_eq!(rig.game.sessions(), 0);
    rig.seen.clear();
    gate.release();
    rig.settle(Duration::from_secs(10))?;
    assert!(rig.seen.is_empty());
    Ok(())
}

fn v6(n: u16) -> IpAddr {
    IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 7, 0, 0, 0, n))
}

#[test]
fn connections_not_yet_in_game_are_capped_per_address_and_account() -> TestResult {
    let (mut rig, _) = Rig::new(LoginLimits::default(), None)?;
    let now = Instant::now();
    let defaults = LoginLimits::default();
    let per_address = u64::try_from(defaults.pending_per_address)?;
    for n in 1..=per_address + 1 {
        let id = rig.connect(n, ip(1), now)?;
        assert_eq!(rig.game.sessions.contains_key(&id), n <= per_address, "{n}");
    }
    let other = rig.connect(20, ip(2), now)?;
    assert!(rig.game.sessions.contains_key(&other));
    for n in 0..=per_address {
        let id = rig.connect_as(30 + n, v6(u16::try_from(n)? + 1), XUID_BASE + 30 + n, now)?;
        assert_eq!(
            rig.game.sessions.contains_key(&id),
            n < per_address,
            "v6 {n}"
        );
    }
    let account = XUID_BASE + 99;
    let per_account = u64::try_from(defaults.pending_per_account)?;
    for n in 0..=per_account {
        let id = rig.connect_as(40 + n, IpAddr::V4(ip(50 + n)), account, now)?;
        assert_eq!(
            rig.game.sessions.contains_key(&id),
            n < per_account,
            "account {n}"
        );
    }
    rig.collect()?;
    assert!(rig.seen.values().all(|s| !s.struck));
    Ok(())
}

#[test]
fn an_unexpected_packet_before_login_strikes_and_ends_the_session() -> TestResult {
    let (mut rig, _) = Rig::new(LoginLimits::default(), None)?;
    let now = Instant::now();
    let early = rig.connected(1, IpAddr::V4(ip(1)), XUID_BASE + 1, now)?;
    let login = client_message(
        Login {
            client_protocol: PROTOCOL_VERSION,
            connection_request: request(XUID_BASE + 1, 0),
        }
        .into(),
        false,
    )?;
    rig.send(early, login, now);
    let unknown = rig.connect(2, ip(2), now)?;
    rig.send(unknown, unknown_message(true)?, now);
    let raw = rig.connect(3, ip(3), now)?;
    rig.send(raw, unknown_message(false)?, now);
    rig.collect()?;
    for id in [early, unknown, raw] {
        let seen = rig.seen.get(&id).ok_or("nothing sent")?;
        assert!(seen.struck, "session {}", id.get());
        assert_eq!(
            seen.farewell.as_deref(),
            Some(&[][..]),
            "session {}",
            id.get()
        );
        assert!(!rig.game.sessions.contains_key(&id));
    }
    Ok(())
}

#[test]
fn an_invalid_batch_before_login_strikes_without_a_reply() -> TestResult {
    let (mut rig, _) = Rig::new(LoginLimits::default(), None)?;
    let now = Instant::now();
    let id = rig.connect(1, ip(1), now)?;
    rig.send(id, vec![0x00, 0xFF, 0xFF, 0xFF, 0x13], now);
    let other = rig.connect(2, ip(2), now)?;
    rig.send(other, vec![0x42, 1, 2, 3], now);
    rig.collect()?;
    for id in [id, other] {
        let seen = rig.seen.get(&id).ok_or("nothing sent")?;
        assert!(seen.struck);
        assert!(seen.packets.is_empty());
        assert_eq!(seen.farewell.as_deref(), Some(&[][..]));
    }
    Ok(())
}

#[test]
fn audit_pas01_a_slow_inflate_in_place_of_login_costs_one_inflate() -> TestResult {
    let (mut rig, _) = Rig::new(LoginLimits::default(), None)?;
    let now = Instant::now();
    let message = period_two_message(codec::LOGIN_LIMIT)?;
    assert!(message.len() < 4096);
    let ids: Vec<SessionId> = (1..=4)
        .map(|n| rig.connect(n, ip(n), now))
        .collect::<AnyResult<_>>()?;
    let started = Instant::now();
    for _ in 0..120 {
        for id in &ids {
            rig.send(*id, message.clone(), now);
        }
    }
    let spent = started.elapsed();
    rig.collect()?;
    eprintln!("4 sessions x 120 period-2 messages of 2 MiB in place of Login: {spent:?}");
    assert_eq!(rig.game.sessions(), 0);
    for id in &ids {
        assert!(rig.seen.get(id).is_some_and(|s| s.struck));
    }
    Ok(())
}

#[test]
fn inflating_is_budgeted_while_verifying() -> TestResult {
    let gate = Gate::new();
    let (mut rig, _) = Rig::new(LoginLimits::default(), Some(Arc::clone(&gate)))?;
    let now = Instant::now();
    let id = rig.connect(1, ip(1), now)?;
    rig.login(id, request(XUID_BASE + 1, 0), now)?;
    let message = period_two_message(codec::PLAY_LIMIT)?;
    let mut sent = 0;
    while rig.game.sessions.contains_key(&id) && sent < 100 {
        rig.send(id, message.clone(), now);
        sent += 1;
    }
    rig.collect()?;
    assert!(sent <= 3, "{sent} messages of 1 MiB inflated at once");
    assert!(rig.seen.get(&id).is_some_and(|s| s.struck));
    gate.release();
    rig.settle(Duration::from_secs(10))?;
    assert!(!rig.logged_in(id));
    Ok(())
}

#[test]
fn kicks_block_the_account_not_the_address() -> TestResult {
    let (mut rig, _) = Rig::new(LoginLimits::default(), None)?;
    let now = Instant::now();
    let account = XUID_BASE + 7;
    let kick = |rig: &mut Rig, n: u64, address: Ipv4Addr, reason: Reason| -> TestResult {
        let id = rig.connect_as(n, IpAddr::V4(address), account, now)?;
        let s = rig.game.sessions.remove(&id).ok_or("session missing")?;
        rig.game
            .end(id, s, End::Verdict(Verdict::Kick(reason)), now);
        rig.collect()
    };
    for n in 1..=10 {
        kick(&mut rig, n, ip(n), Reason::LatencySpikes)?;
    }
    for n in 11..=13 {
        kick(&mut rig, n, ip(n), Reason::PacketRate)?;
    }
    let blocked = rig.connect_as(20, IpAddr::V4(ip(99)), account, now)?;
    let neighbour = rig.connect_as(21, IpAddr::V4(ip(13)), XUID_BASE + 8, now)?;
    rig.collect()?;
    assert!(!rig.game.sessions.contains_key(&blocked));
    assert!(rig.game.sessions.contains_key(&neighbour));
    assert!(rig.seen.values().all(|s| !s.struck));
    Ok(())
}

#[test]
fn audit_pas04_a_login_counts_for_its_address_until_it_finishes() -> TestResult {
    let gate = Gate::new();
    let limits = LoginLimits {
        workers: 1,
        queue: 8,
        per_ip: 1,
        ..LoginLimits::default()
    };
    let (mut rig, _) = Rig::new(limits, Some(Arc::clone(&gate)))?;
    let now = Instant::now();
    let first = rig.connect_as(1, v6(1), XUID_BASE + 1, now)?;
    rig.login(first, request(XUID_BASE + 1, 0), now)?;
    rig.game.handle_event(
        NetEvent::Disconnected {
            session: first,
            reason: lesslands_net::session::DisconnectReason::Closed,
        },
        Rig::clock(now),
    );
    let neighbour = rig.connect_as(2, v6(2), XUID_BASE + 2, now)?;
    rig.login(neighbour, request(XUID_BASE + 2, 0), now)?;
    rig.collect()?;
    assert!(rig.farewell(neighbour).is_some_and(is_busy));
    gate.release();
    rig.settle(Duration::from_secs(10))?;
    let later = rig.connect_as(3, v6(3), XUID_BASE + 3, now)?;
    rig.login(later, request(XUID_BASE + 3, 0), now)?;
    rig.settle(Duration::from_secs(10))?;
    assert!(rig.logged_in(later));
    Ok(())
}

#[test]
fn audit_pas04_logins_of_dead_sessions_are_not_verified() -> TestResult {
    let gate = Gate::new();
    let limits = LoginLimits {
        workers: 1,
        queue: 8,
        ..LoginLimits::default()
    };
    let (mut rig, calls) = Rig::new(limits, Some(Arc::clone(&gate)))?;
    let now = Instant::now();
    let running = rig.connect(1, ip(1), now)?;
    rig.login(running, request(XUID_BASE + 1, 0), now)?;
    std::thread::sleep(Duration::from_millis(50));
    let queued = rig.connect(2, ip(2), now)?;
    rig.login(queued, request(XUID_BASE + 2, 0), now)?;
    rig.game.handle_event(
        NetEvent::Disconnected {
            session: queued,
            reason: lesslands_net::session::DisconnectReason::Closed,
        },
        Rig::clock(now),
    );
    gate.release();
    rig.settle(Duration::from_secs(10))?;
    assert!(rig.logged_in(running));
    assert_eq!(calls.lock().map_err(|_| "poisoned")?.len(), 1);
    Ok(())
}
