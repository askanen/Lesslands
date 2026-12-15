#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64ct::{Base64, Base64UrlUnpadded, Encoding};
use lesslands_auth::{AUDIENCE, ISSUER, Jwks};
use lesslands_guard::GuardConfig;
use lesslands_net::nethernet::cert::DtlsIdentity;
use lesslands_net::nethernet::endpoint::{Endpoint, EndpointConfig, Reply};
use lesslands_net::nethernet::framing::{self, FramingLimits, Reassembler};
use lesslands_net::nethernet::http::{GameType, HttpLimits, Motd, Progress, RequestParser};
use lesslands_net::nethernet::identity::{IdentityKey, ServerIdentity, fingerprint_payload};
use lesslands_net::nethernet::sdp::{Offer, SdpLimits};
use lesslands_net::session::{DisconnectReason as NetReason, NetEvent, SessionId};
use lesslands_proto::Writer;
use lesslands_proto::batch::{self, BatchLimits};
use lesslands_proto::compression;
use lesslands_proto::packet::Packet;
use lesslands_proto::packets::actor::{AddItemActor, MetadataValue, actor_flag, metadata_key};
use lesslands_proto::packets::block::level_event;
use lesslands_proto::packets::common::{BlockPos as WireBlockPos, Vec2, Vec3};
use lesslands_proto::packets::inventory::{FullContainerName, TransactionData, container};
use lesslands_proto::packets::item::ItemInstance;
use lesslands_proto::packets::login::{DisconnectReason, PlayStatusKind};
use lesslands_proto::packets::player_auth_input::{
    InputFlag, InputFlags, InputMode, InteractionModel, PlayMode, PlayerAction, PlayerBlockAction,
    PredictedResult, TriggerType, UseItemAction, UseItemTransaction,
};
use lesslands_proto::packets::resource_packs::PackResponse;
use lesslands_proto::packets::sound::sound_event;
use lesslands_proto::packets::stack_request::{
    SlotRef, StackAction, StackRequest, StackResponse, status,
};
use lesslands_proto::packets::{
    AvailableActorIdentifiers, BiomeDefinitionList, ClientCacheStatus, ClientPacket, CraftingData,
    CreativeContent, InventoryContent, InventoryTransaction, ItemRegistry, ItemStackRequest,
    JigsawStructureData, Login, PROTOCOL_VERSION, PlayerAuthInput, RequestChunkRadius,
    RequestNetworkSettings, ResourcePackClientResponse, ServerPacket, SetLocalPlayerAsInitialised,
    StartGame, UpdateAbilities, UpdateAttributes, VoxelShapes,
};
use lesslands_server::game::logins::LoginLimits;
use lesslands_server::game::{Clock, Game, GameSetup, Mode, TICK, World};
use lesslands_server::persist::Persisting;
use lesslands_sim::movement::physics::{Body, Controls};
use lesslands_sim::movement::{SolidBlocks, WorldView, step};
use lesslands_storage::{Blocks, Storage, WorldStore};
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::chunk::PLAINS;
use lesslands_world::{
    BlockIdMode, BlockStates, ChunkReady, ChunkRequest, ChunkSource, FlatGenerator, Layer, Region,
    RegionId, RequesterId, SourceBusy, Ticket, Vanilla,
};
use lesslands_worldgen::{Service, Settings};
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use rsa::sha2::{Digest, Sha256, Sha384};
use rsa::traits::PublicKeyParts;
use rsa::{BoxedUint, PrivateKey};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::config::Fingerprint as RtcFingerprint;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceCreds, Input, Output, Rtc, RtcConfig};
use tokio::sync::watch;

type TestResult = Result<(), Box<dyn std::error::Error>>;
type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

const NOW_UNIX: u64 = 1_765_600_000;
const XUID: &str = "2535400000000042";
const CLIENT_UFRAG: &str = "cLiEnTuFrAg1";
const CLIENT_PWD: &str = "clientpasswordclientpassword0123";
const RSA_PRIMES: [&str; 2] = [
    "f4d11af82c17546fae83d4bafefbffe47f10f82818b290ea38ec2525c295edc3\
     43da80fea69399b3c1579b90a94d80d4409d58e66fdac6815cf46cbc8958d5d1\
     44a661bb0210e525df6780c30f70efcb04dadcaec4e8251647044863c50fb30a\
     24a3716036d11239caa1d2742dff16abfe64257841ec4d7d6f288ec97b31434b",
    "c296ec6edff6f0885e890becbeb6ed4976cc4ef4cb4bd5b01a14adc63e99da22\
     11512addf362ed1f628d206d667d7d7e9768a967abf7f9b5d4c7805d3f686cb7\
     a8c95ca06c69e00d0bc5cfecca541cff53e65db1509830c0c5787dee012cfde5\
     8d32da92ac99da2510b6c91334f04fa7158fb68682592ca92ecc01cae184541d",
];
const P384_SPKI_PREFIX: [u8; 23] = [
    0x30, 0x76, 0x30, 0x10, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x05, 0x2b,
    0x81, 0x04, 0x00, 0x22, 0x03, 0x62, 0x00,
];

fn b64url(bytes: &[u8]) -> String {
    Base64UrlUnpadded::encode_string(bytes)
}

fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .filter_map(|pair| std::str::from_utf8(pair).ok())
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

fn server_address() -> SocketAddr {
    SocketAddr::from(([198, 51, 100, 1], 19132))
}

fn client_address() -> SocketAddr {
    SocketAddr::from(([203, 0, 113, 10], 50000))
}

fn player_key() -> Result<SigningKey, p384::ecdsa::Error> {
    let mut secret = Sha384::new()
        .chain_update(b"lesslands-server-test-player")
        .finalize();
    if let Some(first) = secret.first_mut() {
        *first = 0x01;
    }
    SigningKey::from_slice(&secret)
}

struct Authority {
    rsa: PrivateKey,
    jwks: Arc<Jwks>,
}

impl Authority {
    fn new() -> AnyResult<Self> {
        let [p, q] = RSA_PRIMES;
        let rsa = PrivateKey::from_p_q(
            BoxedUint::from_be_slice(&hex(p), 1024)?,
            BoxedUint::from_be_slice(&hex(q), 1024)?,
            BoxedUint::from(65_537u64),
        )?;
        let public = rsa.as_public_key();
        let e: Vec<u8> = public
            .e()
            .to_be_bytes()
            .iter()
            .copied()
            .skip_while(|b| *b == 0)
            .collect();
        let json = format!(
            r#"{{"keys":[{{"kty":"RSA","kid":"K1","n":"{}","e":"{}"}}]}}"#,
            b64url(&public.n().to_be_bytes()),
            b64url(&e)
        );
        Ok(Self {
            rsa,
            jwks: Arc::new(Jwks::from_json(json.as_bytes())?),
        })
    }

    fn cpk(player: &SigningKey) -> String {
        let point = player.verifying_key().to_sec1_point(false);
        let mut der = P384_SPKI_PREFIX.to_vec();
        der.extend_from_slice(point.as_bytes());
        Base64::encode_string(&der)
    }

    fn token(&self, player: &SigningKey) -> AnyResult<String> {
        let claims = format!(
            r#"{{"iss":"{ISSUER}","aud":"{AUDIENCE}","exp":{},"nbf":{NOW_UNIX},"iat":{NOW_UNIX},"cpk":"{}","xid":"{XUID}","xname":"Alex Test"}}"#,
            NOW_UNIX + 3600,
            Self::cpk(player)
        );
        let input = format!(
            "{}.{}",
            b64url(br#"{"alg":"RS256","kid":"K1"}"#),
            b64url(claims.as_bytes())
        );
        Ok(format!(
            "{input}.{}",
            b64url(&self.rsa.pkcs1v15_sign::<Sha256>(input.as_bytes())?)
        ))
    }

    fn assertion(&self, player: &SigningKey, dtls: &DtlsIdentity) -> AnyResult<String> {
        let token = self.token(player)?;
        let header = b64url(br#"{"alg":"ES384"}"#);
        let payload = fingerprint_payload(&[dtls.fingerprint()]);
        let signing_input = format!("{header}.{}", b64url(payload.as_bytes()));
        let signature: Signature = player.sign(signing_input.as_bytes());
        let detached = format!("{header}..{}", b64url(&signature.to_bytes()));
        let inner = format!(r#"{{"fingerprints":"{detached}","token":"{token}"}}"#);
        let outer = format!(
            r#"{{"assertion":"{}","idp":{{"domain":"auth.example","protocol":"default"}}}}"#,
            inner.replace('"', "\\\"")
        );
        Ok(Base64::encode_string(outer.as_bytes()))
    }

    fn connection_request(&self, player: &SigningKey) -> AnyResult<Vec<u8>> {
        let envelope = format!(
            r#"{{"AuthenticationType":0,"Certificate":"","Token":"{}"}}"#,
            self.token(player)?
        );
        let skin = Base64::encode_string(&[0x5A; 64 * 64 * 4]);
        let patch =
            Base64::encode_string(br#"{"geometry":{"default":"geometry.humanoid.custom"}}"#);
        let data = format!(
            r#"{{"GameVersion":"1.26.70","DeviceOS":7,"LanguageCode":"en_US","SkinId":"test.skin","SkinImageWidth":64,"SkinImageHeight":64,"SkinData":"{skin}","SkinResourcePatch":"{patch}","SelfSignedId":"05601fd2-9c71-30b1-b174-5fa11b9de09f","PlayFabId":"0123456789abcdef"}}"#
        );
        let header = format!(r#"{{"alg":"ES384","x5u":"{}"}}"#, Self::cpk(player));
        let input = format!("{}.{}", b64url(header.as_bytes()), b64url(data.as_bytes()));
        let signature: Signature = player.sign(input.as_bytes());
        let jwt = format!("{input}.{}", b64url(&signature.to_bytes()));
        let mut out = Vec::new();
        for part in [envelope.as_bytes(), jwt.as_bytes()] {
            out.extend_from_slice(&i32::try_from(part.len())?.to_le_bytes());
            out.extend_from_slice(part);
        }
        Ok(out)
    }
}

fn offer_sdp(dtls: &DtlsIdentity, identity: &str) -> String {
    let c = client_address();
    format!(
        "v=0\r\no=- 4611686018427387904 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
         a=group:BUNDLE 0\r\na=extmap-allow-mixed\r\na=msid-semantic: WMS\r\n\
         a=identity:{identity}\r\n\
         m=application {port} UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 {ip}\r\n\
         a=candidate:1 1 udp 2122260223 {ip} {port} typ host generation 0 network-id 1\r\n\
         a=ice-ufrag:{CLIENT_UFRAG}\r\na=ice-pwd:{CLIENT_PWD}\r\na=ice-options:trickle\r\n\
         a=fingerprint:sha-256 {fp}\r\na=setup:actpass\r\na=mid:0\r\n\
         a=sctp-port:5000\r\na=max-message-size:262144\r\n",
        ip = c.ip(),
        port = c.port(),
        fp = dtls.fingerprint().digest_text(),
    )
}

fn post(offer: &str) -> Vec<u8> {
    format!(
        "POST /v1/join/1234567890 HTTP/1.1\r\nHost: play.example\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{offer}",
        offer.len()
    )
    .into_bytes()
}

fn parse_answer(raw: &[u8]) -> AnyResult<Offer> {
    let text = std::str::from_utf8(raw)?;
    let (head, body) = text.split_once("\r\n\r\n").ok_or("bad response")?;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    Ok(Offer::parse(
        body.replace("a=setup:active", "a=setup:actpass").as_bytes(),
        &SdpLimits {
            allow_loopback: true,
            ..SdpLimits::default()
        },
    )?)
}

fn client_rtc(answer: &Offer, dtls: &DtlsIdentity, now: Instant) -> AnyResult<(Rtc, ChannelId)> {
    let remote = answer.candidates.first().ok_or("no candidate")?.address;
    let mut rtc = RtcConfig::new()
        .set_local_ice_credentials(IceCreds {
            ufrag: CLIENT_UFRAG.into(),
            pass: CLIENT_PWD.into(),
        })
        .set_dtls_cert(dtls.certificate().clone())
        .build(now);
    rtc.add_local_candidate(Candidate::host(client_address(), "udp")?);
    rtc.add_remote_candidate(Candidate::host(remote, "udp")?);
    let mut api = rtc.direct_api();
    api.set_ice_controlling(true);
    api.set_remote_ice_credentials(IceCreds {
        ufrag: answer.ice_ufrag.clone(),
        pass: answer.ice_pwd.clone(),
    });
    api.set_remote_fingerprint(RtcFingerprint {
        hash_func: "sha-256".into(),
        bytes: answer.fingerprint.0.to_vec(),
    });
    api.start_dtls(false)?;
    api.start_sctp(false)?;
    let reliable = api.create_data_channel(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ordered: true,
        reliability: Reliability::Reliable,
        negotiated: None,
        protocol: String::new(),
    });
    api.create_data_channel(ChannelConfig {
        label: "UnreliableDataChannel".into(),
        ordered: false,
        reliability: Reliability::MaxRetransmits { retransmits: 0 },
        negotiated: None,
        protocol: String::new(),
    });
    Ok((rtc, reliable))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ground {
    Grass,
    Stone,
}

fn flat_world() -> AnyResult<(BlockStates, FlatGenerator)> {
    flat_world_on(Ground::Grass)
}

fn flat_world_on(ground: Ground) -> AnyResult<(BlockStates, FlatGenerator)> {
    let states = BlockStates::vanilla()?;
    let generator = match ground {
        Ground::Grass => FlatGenerator::vanilla(&states)?,
        Ground::Stone => {
            let layer = |name: &str, thickness| {
                states
                    .default_state(name)
                    .map(|state| Layer { state, thickness })
                    .ok_or(format!("no {name}"))
            };
            FlatGenerator::new(
                &states,
                &[layer("minecraft:bedrock", 1)?, layer("minecraft:stone", 3)?],
                PLAINS,
            )?
        }
    };
    Ok((states, generator))
}

const SPAWN_ORDER: [u32; 14] = [
    JigsawStructureData::ID,
    VoxelShapes::ID,
    StartGame::ID,
    ItemRegistry::ID,
    AvailableActorIdentifiers::ID,
    BiomeDefinitionList::ID,
    CreativeContent::ID,
    CraftingData::ID,
    UpdateAttributes::ID,
    UpdateAbilities::ID,
    InventoryContent::ID,
    InventoryContent::ID,
    InventoryContent::ID,
    InventoryContent::ID,
];

struct Harness {
    start: Instant,
    now: Instant,
    next_tick: Instant,
    authority: Authority,
    player: SigningKey,
    endpoint: Endpoint,
    game: Game,
    client: Rtc,
    client_timeout: Instant,
    to_server: VecDeque<(SocketAddr, Vec<u8>)>,
    reliable: ChannelId,
    opened: usize,
    reassembler: Reassembler,
    compressed: bool,
    threshold: u16,
    received: Vec<ServerPacket>,
    net_events: Vec<String>,
    session: Option<SessionId>,
    closed: Option<NetReason>,
    max_tick: Duration,
    busy: Duration,
    max_busy: Duration,
    lift: i32,
}

fn flat_source(generator: FlatGenerator) -> AnyResult<Box<dyn ChunkSource>> {
    Ok(Box::new(Service::start(
        Settings {
            threads: 2,
            ..Settings::default()
        },
        Arc::new(generator),
    )?))
}

impl Harness {
    fn connect() -> AnyResult<Self> {
        Self::connect_in(Mode::Survival)
    }

    fn connect_in(game_mode: Mode) -> AnyResult<Self> {
        Self::connect_with(game_mode, flat_source)
    }

    fn connect_with(
        game_mode: Mode,
        source: impl FnOnce(FlatGenerator) -> AnyResult<Box<dyn ChunkSource>>,
    ) -> AnyResult<Self> {
        Self::connect_full(game_mode, Ground::Grass, 0, source)
    }

    fn connect_lifted(
        game_mode: Mode,
        lift: i32,
        source: impl FnOnce(FlatGenerator) -> AnyResult<Box<dyn ChunkSource>>,
    ) -> AnyResult<Self> {
        Self::connect_full(game_mode, Ground::Grass, lift, source)
    }

    fn connect_full(
        game_mode: Mode,
        ground: Ground,
        lift: i32,
        source: impl FnOnce(FlatGenerator) -> AnyResult<Box<dyn ChunkSource>>,
    ) -> AnyResult<Self> {
        let now = Instant::now();
        let authority = Authority::new()?;
        let server = ServerIdentity::new(IdentityKey::generate()?, "self")?;
        let mut endpoint = Endpoint::new(
            EndpointConfig::new(
                vec![server_address()],
                Motd {
                    name: "Lesslands test".into(),
                    protocol: 2259,
                    version: "1.26.70".into(),
                    level: "flat".into(),
                    players: 0,
                    max_players: 20,
                    game_type: GameType::Survival,
                },
            ),
            server,
            now,
        )?;
        endpoint.set_jwks(Some(Arc::clone(&authority.jwks)));
        let (_jwks_tx, jwks_rx) = watch::channel(Some(Arc::clone(&authority.jwks)));
        let (states, generator) = flat_world_on(ground)?;
        let game = Game::new(
            GameSetup {
                name: "Lesslands test".into(),
                game_mode,
                max_players: 4,
                view_distance: 4,
                compression_threshold: 256,
                seed: 7,
                ids: BlockIdMode::Hashes,
                guard: GuardConfig::default(),
                login: LoginLimits::default(),
                entities: lesslands_entity::Caps::default(),
                max_entities: 4096,
            },
            World {
                states,
                spawn: {
                    let spawn = generator.spawn();
                    BlockPos::new(spawn.x, spawn.y + lift, spawn.z)
                },
                source: source(generator)?,
                vanilla: Vanilla::load()?,
            },
            jwks_rx,
            now,
        )?;

        let client_dtls = DtlsIdentity::generate(now)?;
        let player = player_key()?;
        let identity = authority.assertion(&player, &client_dtls)?;
        let mut parser = RequestParser::new(HttpLimits::default());
        let Progress::Complete(request) =
            parser.feed(&post(&offer_sdp(&client_dtls, &identity)))?
        else {
            return Err("request not complete".into());
        };
        let Reply::Respond(raw) =
            endpoint.handle_request(client_address().ip(), request, now, NOW_UNIX)
        else {
            return Err("silent reply".into());
        };
        let answer = parse_answer(&raw)?;
        let (client, reliable) = client_rtc(&answer, &client_dtls, now)?;
        let mut h = Self {
            start: now,
            now,
            next_tick: now + TICK,
            authority,
            player,
            endpoint,
            game,
            client,
            client_timeout: now,
            to_server: VecDeque::new(),
            reliable,
            opened: 0,
            reassembler: Reassembler::new(FramingLimits::default()),
            compressed: false,
            threshold: 0,
            received: Vec::new(),
            net_events: Vec::new(),
            session: None,
            closed: None,
            max_tick: Duration::ZERO,
            busy: Duration::ZERO,
            max_busy: Duration::ZERO,
            lift,
        };
        h.drain_client()?;
        h.collect_server()?;
        h.run_until(|h| h.session.is_some() && h.opened == 2, 4000)?;
        Ok(h)
    }

    fn clock(&self) -> Clock {
        Clock {
            now: self.now,
            unix: NOW_UNIX + self.now.duration_since(self.start).as_secs(),
        }
    }

    fn drain_client(&mut self) -> TestResult {
        loop {
            match self.client.poll_output()? {
                Output::Timeout(t) => {
                    self.client_timeout = t;
                    return Ok(());
                }
                Output::Transmit(t) => self.to_server.push_back((t.source, t.contents.into())),
                Output::Event(Event::ChannelOpen(..)) => self.opened += 1,
                Output::Event(Event::ChannelData(data)) => {
                    if let Some(message) = self.reassembler.push(&data.data)? {
                        let message = message.into_owned();
                        self.decode_message(&message)?;
                    }
                }
                Output::Event(_) => {}
            }
        }
    }

    fn decode_message(&mut self, message: &[u8]) -> TestResult {
        let payload = if self.compressed {
            compression::decompress(message, 4 * 1024 * 1024)?.into_owned()
        } else {
            message.to_vec()
        };
        let packets = batch::split(
            &payload,
            BatchLimits {
                max_packets: 1024,
                max_packet_len: 4 * 1024 * 1024,
            },
        )?;
        for raw in packets {
            let (_, packet) = ServerPacket::decode(raw)?;
            if let ServerPacket::NetworkSettings(s) = &packet {
                self.compressed = true;
                self.threshold = s.compression_threshold;
            }
            self.received.push(packet);
        }
        Ok(())
    }

    fn collect_server(&mut self) -> TestResult {
        loop {
            let mut progressed = false;
            while let Some(event) = self.endpoint.poll_event() {
                progressed = true;
                match &event {
                    NetEvent::Connected { session, .. } => self.session = Some(*session),
                    NetEvent::Disconnected { reason, .. } => self.closed = Some(*reason),
                    NetEvent::Message { .. } => {}
                }
                self.net_events
                    .push(format!("{event:?}").chars().take(40).collect());
                let clock = self.clock();
                let started = Instant::now();
                self.game.handle_event(event, clock);
                self.busy += started.elapsed();
            }
            for command in self.game.take_commands() {
                progressed = true;
                self.endpoint.handle_command(command, self.now);
            }
            let mut datagrams = Vec::new();
            while let Some(d) = self.endpoint.poll_transmit() {
                datagrams.push(d);
            }
            for d in datagrams {
                progressed = true;
                let receive = Receive::new(
                    Protocol::Udp,
                    server_address(),
                    client_address(),
                    &d.contents,
                )?;
                self.client
                    .handle_input(Input::Receive(self.now, receive))?;
                self.drain_client()?;
            }
            if !progressed {
                return Ok(());
            }
        }
    }

    fn step(&mut self) -> TestResult {
        let moved = !self.to_server.is_empty();
        while let Some((source, data)) = self.to_server.pop_front() {
            self.endpoint.handle_datagram(source, &data, self.now);
        }
        self.collect_server()?;
        if !moved && self.to_server.is_empty() {
            let next = self
                .client_timeout
                .min(self.endpoint.poll_timeout())
                .min(self.next_tick)
                .max(self.now + Duration::from_millis(1));
            self.advance_to(next)?;
        }
        Ok(())
    }

    fn await_logins(&mut self) -> TestResult {
        let give_up = Instant::now() + Duration::from_secs(30);
        while self.game.verifying() > 0 {
            if Instant::now() > give_up {
                return Err("login verification never finished".into());
            }
            std::thread::sleep(Duration::from_millis(1));
            let clock = self.clock();
            self.game.poll_logins(clock);
            self.collect_server()?;
        }
        Ok(())
    }

    fn await_chunks(&mut self) -> TestResult {
        let give_up = Instant::now() + Duration::from_secs(30);
        while self.game.chunks_in_flight() > 0 {
            if Instant::now() > give_up {
                return Err("chunk generation never finished".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    fn advance_to(&mut self, next: Instant) -> TestResult {
        self.await_logins()?;
        self.await_chunks()?;
        self.now = next;
        self.client.handle_input(Input::Timeout(self.now))?;
        self.drain_client()?;
        self.endpoint.handle_timeout(self.now);
        while self.now >= self.next_tick {
            let clock = self.clock();
            let started = Instant::now();
            self.game.tick(clock);
            self.max_tick = self.max_tick.max(started.elapsed());
            self.busy += started.elapsed();
            self.max_busy = self.max_busy.max(self.busy);
            self.busy = Duration::ZERO;
            self.next_tick += TICK;
        }
        self.collect_server()
    }

    fn run_until(&mut self, mut done: impl FnMut(&Self) -> bool, limit: usize) -> TestResult {
        for _ in 0..limit {
            if done(self) {
                return Ok(());
            }
            self.step()?;
        }
        Err(format!("condition not reached; events: {:?}", self.net_events).into())
    }

    fn wait(&mut self, duration: Duration) -> TestResult {
        let until = self.now + duration;
        for _ in 0..100_000 {
            if self.now >= until {
                return Ok(());
            }
            self.step()?;
        }
        Err("time did not advance".into())
    }

    fn send(&mut self, packets: &[ClientPacket]) -> TestResult {
        let mut encoded = Vec::new();
        for p in packets {
            let mut w = Writer::new();
            p.encode(&mut w)?;
            encoded.push(w.into_inner());
        }
        let body = batch::join(encoded.iter().map(Vec::as_slice))?;
        let message = if self.compressed {
            compression::compress(&body, self.threshold, compression::DEFAULT_LEVEL)
        } else {
            body
        };
        self.send_raw(&message)
    }

    fn send_raw(&mut self, message: &[u8]) -> TestResult {
        let limits = FramingLimits::new(65_536, 4 * 1024 * 1024)?;
        for fragment in framing::fragments(message, &limits)? {
            let frame = fragment.to_frame();
            let mut written = false;
            for _ in 0..2000 {
                let mut ch = self.client.channel(self.reliable).ok_or("client channel")?;
                written = ch.write(true, &frame)?;
                self.drain_client()?;
                if written {
                    break;
                }
                self.step()?;
            }
            if !written {
                return Err("client channel stayed full".into());
            }
        }
        Ok(())
    }

    fn count(&self, matches: impl Fn(&ServerPacket) -> bool) -> usize {
        self.received.iter().filter(|p| matches(p)).count()
    }

    fn session(&self) -> AnyResult<SessionId> {
        self.session.ok_or_else(|| "no session".into())
    }

    fn spawn(&mut self) -> AnyResult<u64> {
        self.send(&[RequestNetworkSettings {
            client_protocol: PROTOCOL_VERSION,
        }
        .into()])?;
        self.run_until(|h| h.compressed, 2000)?;

        let request = self.authority.connection_request(&self.player)?;
        self.send(&[Login {
            client_protocol: PROTOCOL_VERSION,
            connection_request: request,
        }
        .into()])?;
        self.run_until(
            |h| h.count(|p| matches!(p, ServerPacket::ResourcePacksInfo(_))) == 1,
            2000,
        )?;
        assert!(self.received.iter().any(|p| matches!(
            p,
            ServerPacket::PlayStatus(s) if s.status == PlayStatusKind::LoginSuccess
        )));

        self.send(&[
            ClientCacheStatus { enabled: false }.into(),
            ResourcePackClientResponse {
                response: PackResponse::AllPacksDownloaded,
            }
            .into(),
        ])?;
        self.run_until(
            |h| h.count(|p| matches!(p, ServerPacket::ResourcePackStack(_))) == 1,
            2000,
        )?;
        self.send(&[ResourcePackClientResponse {
            response: PackResponse::Completed,
        }
        .into()])?;
        self.run_until(
            |h| h.count(|p| matches!(p, ServerPacket::UpdateAbilities(_))) == 1,
            2000,
        )?;
        let start = self
            .received
            .iter()
            .find_map(|p| match p {
                ServerPacket::StartGame(s) => Some(s.clone()),
                _ => None,
            })
            .ok_or("no StartGame")?;
        assert_eq!(start.world_seed, 0);
        assert!(start.block_network_ids_are_hashes);
        assert!((start.player_position.y - (-60.0 + self.lift as f32 + 1.62)).abs() < 0.01);
        let stack = self
            .received
            .iter()
            .position(|p| matches!(p, ServerPacket::ResourcePackStack(_)))
            .ok_or("no ResourcePackStack")?;
        let order: Vec<u32> = self
            .received
            .iter()
            .skip(stack + 1)
            .map(ServerPacket::id)
            .collect();
        assert_eq!(order, SPAWN_ORDER);
        assert_eq!(start.blocks.len(), 125);
        assert!(
            start
                .blocks
                .iter()
                .all(|b| b.name.starts_with("minecraft:"))
        );
        for packet in &self.received {
            match packet {
                ServerPacket::JigsawStructureData(j) => {
                    assert!(j.structure_data.len() > 3);
                }
                ServerPacket::VoxelShapes(v) => {
                    assert_eq!(v.shapes.len(), 287);
                    assert_eq!(v.names.len(), 220);
                }
                ServerPacket::ItemRegistry(r) => {
                    assert_eq!(r.items.len(), 2109);
                    assert!(
                        r.items
                            .iter()
                            .any(|i| i.name == "minecraft:oak_boat" && i.runtime_id > 0)
                    );
                }
                ServerPacket::AvailableActorIdentifiers(a) => {
                    assert!(a.serialised_identifiers.len() > 1000);
                }
                ServerPacket::BiomeDefinitionList(b) => {
                    assert_eq!(b.definitions.len(), 90);
                    let plains = b.definitions.iter().any(|d| {
                        b.strings
                            .get(usize::try_from(d.name_index).unwrap_or(usize::MAX))
                            == Some(&"plains".to_owned())
                    });
                    assert!(plains, "the flat world's biome is defined");
                }
                _ => {}
            }
        }

        self.send(&[RequestChunkRadius {
            chunk_radius: 3,
            max_chunk_radius: 3,
        }
        .into()])?;
        self.run_until(
            |h| {
                h.received.iter().any(|p| {
                    matches!(
                        p,
                        ServerPacket::PlayStatus(s) if s.status == PlayStatusKind::PlayerSpawn
                    )
                })
            },
            2000,
        )?;
        assert!(
            self.received
                .iter()
                .any(|p| matches!(p, ServerPacket::ChunkRadiusUpdated(r) if r.chunk_radius == 3))
        );
        let spawn_chunk = self.received.iter().any(
            |p| matches!(p, ServerPacket::LevelChunk(c) if c.position.x == 0 && c.position.z == 0),
        );
        assert!(spawn_chunk, "the spawn chunk comes before PlayerSpawn");
        self.send(&[SetLocalPlayerAsInitialised {
            entity_runtime_id: start.entity_runtime_id,
        }
        .into()])?;
        self.run_until(|h| h.game.players().len() == 1, 2000)?;
        Ok(start.entity_runtime_id)
    }
}

struct ClientModel {
    body: Body,
    tick: u64,
    region: Region,
    solids: SolidBlocks,
}

impl ClientModel {
    fn new() -> AnyResult<Self> {
        Self::on(Ground::Grass)
    }

    fn on(ground: Ground) -> AnyResult<Self> {
        let (states, generator) = flat_world_on(ground)?;
        let mut region = Region::whole_world(256);
        for x in -3..=3 {
            for z in -3..=3 {
                region.adopt(generator.generate(ChunkPos::new(x, z)))?;
            }
        }
        let spawn = generator.spawn();
        Ok(Self {
            body: Body::at_feet(Vec3 {
                x: spawn.x as f32 + 0.5,
                y: spawn.y as f32,
                z: spawn.z as f32 + 0.5,
            }),
            tick: 0,
            region,
            solids: SolidBlocks::from_states(&states),
        })
    }

    fn input(&self, controls: &Controls) -> PlayerAuthInput {
        let mut flags = InputFlags::default();
        if self.body.vertical_collision {
            flags.insert(InputFlag::VerticalCollision);
        }
        PlayerAuthInput {
            pitch: 0.0,
            yaw: controls.yaw,
            position: self.body.network_position(),
            move_vector: controls.raw_move,
            head_yaw: controls.yaw,
            input_flags: flags,
            input_mode: InputMode::Mouse,
            play_mode: PlayMode::Normal,
            interaction_model: InteractionModel::Crosshair,
            interact_pitch: 0.0,
            interact_yaw: controls.yaw,
            tick: self.tick,
            delta: self.body.velocity,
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

    fn acknowledge(&mut self) -> PlayerAuthInput {
        self.tick += 1;
        let mut input = self.input(&Controls::default());
        input.input_flags.insert(InputFlag::HandledTeleport);
        input
    }

    fn walk(&mut self, yaw: f32) -> PlayerAuthInput {
        let controls = Controls {
            raw_move: Vec2 { x: 0.0, y: 1.0 },
            yaw,
            ..Controls::default()
        };
        let world = WorldView::new(&self.region, &self.solids);
        step(&mut self.body, &controls, &world);
        self.tick += 1;
        self.input(&controls)
    }
}

impl ClientModel {
    fn stand(&mut self, actions: &[(PlayerAction, BlockPos)]) -> PlayerAuthInput {
        let controls = Controls::default();
        let world = WorldView::new(&self.region, &self.solids);
        step(&mut self.body, &controls, &world);
        self.tick += 1;
        let mut input = self.input(&controls);
        if !actions.is_empty() {
            input.input_flags.insert(InputFlag::PerformBlockActions);
            input.block_actions = Some(
                actions
                    .iter()
                    .map(|&(action, pos)| PlayerBlockAction {
                        action,
                        position: WireBlockPos {
                            x: pos.x,
                            y: pos.y,
                            z: pos.z,
                        },
                        face: 1,
                    })
                    .collect(),
            );
        }
        input
    }
}

fn stand(
    h: &mut Harness,
    model: &mut ClientModel,
    actions: &[(PlayerAction, BlockPos)],
) -> TestResult {
    let input = model.stand(actions);
    h.send(&[input.into()])?;
    h.wait(TICK)
}

fn joined(mode: Mode) -> AnyResult<(Harness, ClientModel)> {
    joined_on(mode, Ground::Grass)
}

fn joined_on(mode: Mode, ground: Ground) -> AnyResult<(Harness, ClientModel)> {
    joined_full(mode, ground, flat_source)
}

fn joined_with(
    mode: Mode,
    source: impl FnOnce(FlatGenerator) -> AnyResult<Box<dyn ChunkSource>>,
) -> AnyResult<(Harness, ClientModel)> {
    joined_full(mode, Ground::Grass, source)
}

fn joined_full(
    mode: Mode,
    ground: Ground,
    source: impl FnOnce(FlatGenerator) -> AnyResult<Box<dyn ChunkSource>>,
) -> AnyResult<(Harness, ClientModel)> {
    let mut h = Harness::connect_full(mode, ground, 0, source)?;
    h.spawn()?;
    let mut model = ClientModel::on(ground)?;
    h.send(&[model.acknowledge().into()])?;
    h.wait(TICK)?;
    for _ in 0..3 {
        stand(&mut h, &mut model, &[])?;
    }
    Ok((h, model))
}

fn block_updates(h: &Harness, pos: BlockPos) -> Vec<u32> {
    h.received
        .iter()
        .filter_map(|p| match p {
            ServerPacket::UpdateBlock(u)
                if u.position
                    == (WireBlockPos {
                        x: pos.x,
                        y: pos.y,
                        z: pos.z,
                    }) =>
            {
                Some(u.block_runtime_id)
            }
            _ => None,
        })
        .collect()
}

fn level_events(h: &Harness, event: i32) -> usize {
    h.count(|p| matches!(p, ServerPacket::LevelEvent(e) if e.event == event))
}

fn network_id(h: &Harness, name: &str) -> AnyResult<u32> {
    h.game
        .network_block_id(name)
        .ok_or_else(|| format!("no {name}").into())
}

fn walk(h: &mut Harness, model: &mut ClientModel, ticks: usize) -> TestResult {
    for _ in 0..ticks {
        let input = model.walk(90.0);
        h.send(&[input.into()])?;
        h.wait(TICK)?;
    }
    Ok(())
}

fn distance(a: Vec3, b: Vec3) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

fn corrections(h: &Harness) -> usize {
    h.count(|p| matches!(p, ServerPacket::CorrectPlayerMovePrediction(_)))
}

#[test]
fn player_joins_gets_chunks_and_walks() -> TestResult {
    let mut h = Harness::connect()?;
    h.spawn()?;
    let session = h.session()?;
    let mut model = ClientModel::new()?;
    let spawn = h.game.player_feet(session).ok_or("no player")?;
    let acknowledge = model.acknowledge();
    h.send(&[acknowledge.into()])?;
    h.wait(TICK)?;
    walk(&mut h, &mut model, 40)?;
    h.wait(Duration::from_millis(200))?;

    let feet = h.game.player_feet(session).ok_or("no player")?;
    assert!(distance(feet, spawn) > 2.0, "server moved {feet:?}");
    assert!(
        distance(feet, model.body.feet()) < 0.01,
        "{feet:?} vs {:?}",
        model.body.feet()
    );
    assert_eq!(corrections(&h), 0);
    assert!(feet.x < -0.5, "walking west crosses into chunk -1");
    assert!(h.count(|p| matches!(p, ServerPacket::NetworkChunkPublisherUpdate(_))) >= 2);
    let chunks = h.count(|p| matches!(p, ServerPacket::LevelChunk(_)));
    assert!(chunks >= 29, "{chunks} chunks");
    assert!(h.count(|p| matches!(p, ServerPacket::NetworkStackLatency(_))) >= 1);
    assert_eq!(h.closed, None);
    Ok(())
}

#[test]
fn teleport_like_input_is_corrected() -> TestResult {
    let mut h = Harness::connect()?;
    h.spawn()?;
    let session = h.session()?;
    let mut model = ClientModel::new()?;
    h.send(&[model.acknowledge().into()])?;
    h.wait(TICK)?;
    walk(&mut h, &mut model, 5)?;
    let before = h.game.player_feet(session).ok_or("no player")?;
    assert_eq!(corrections(&h), 0);

    model.tick += 1;
    let mut cheat = model.input(&Controls::default());
    cheat.position.x += 30.0;
    h.send(&[cheat.into()])?;
    h.wait(Duration::from_millis(200))?;

    assert!(corrections(&h) >= 1);
    let correction = h
        .received
        .iter()
        .rev()
        .find_map(|p| match p {
            ServerPacket::CorrectPlayerMovePrediction(c) => Some(*c),
            _ => None,
        })
        .ok_or("no correction")?;
    assert!(
        distance(correction.position, before) < 2.0,
        "{correction:?}"
    );
    let after = h.game.player_feet(session).ok_or("no player")?;
    assert!(distance(after, before) < 1.0, "{after:?} vs {before:?}");
    assert_eq!(h.closed, None);
    Ok(())
}

#[test]
fn non_finite_input_is_kicked() -> TestResult {
    let mut h = Harness::connect()?;
    h.spawn()?;
    let mut model = ClientModel::new()?;
    h.send(&[model.acknowledge().into()])?;
    h.wait(TICK)?;
    model.tick += 1;
    let mut bad = model.input(&Controls::default());
    bad.position.y = f32::NAN;
    h.send(&[bad.into()])?;
    h.run_until(|h| h.closed.is_some(), 2000)?;
    h.wait(Duration::from_millis(500))?;

    assert_eq!(h.closed, Some(NetReason::Requested));
    let kicked = h
        .received
        .iter()
        .any(|p| matches!(p, ServerPacket::Disconnect(d) if d.reason == DisconnectReason::KICKED));
    assert!(kicked, "the client sees a Disconnect packet");
    assert_eq!(h.game.sessions(), 0);
    assert!(h.game.players().is_empty());
    Ok(())
}

#[test]
fn wrong_protocol_is_refused_before_login() -> TestResult {
    let mut h = Harness::connect()?;
    h.send(&[RequestNetworkSettings {
        client_protocol: PROTOCOL_VERSION - 1,
    }
    .into()])?;
    h.run_until(|h| h.closed.is_some(), 2000)?;
    h.wait(Duration::from_millis(500))?;
    assert!(h.received.iter().any(|p| matches!(
        p,
        ServerPacket::PlayStatus(s) if s.status == PlayStatusKind::LoginFailedClient
    )));
    assert_eq!(h.game.sessions(), 0);
    Ok(())
}

#[test]
fn garbage_batches_end_the_session() -> TestResult {
    let mut h = Harness::connect()?;
    h.send(&[RequestNetworkSettings {
        client_protocol: PROTOCOL_VERSION,
    }
    .into()])?;
    h.run_until(|h| h.compressed, 2000)?;
    h.send_raw(&[0x00, 0xFF, 0xFF, 0xFF, 0x13])?;
    h.run_until(|h| h.closed.is_some(), 2000)?;
    assert_eq!(h.game.sessions(), 0);
    Ok(())
}

#[test]
fn login_must_match_the_signaling_identity() -> TestResult {
    let mut h = Harness::connect()?;
    h.send(&[RequestNetworkSettings {
        client_protocol: PROTOCOL_VERSION,
    }
    .into()])?;
    h.run_until(|h| h.compressed, 2000)?;
    let mut secret = Sha384::new().chain_update(b"someone else").finalize();
    if let Some(first) = secret.first_mut() {
        *first = 0x01;
    }
    let other = SigningKey::from_slice(&secret)?;
    let request = h.authority.connection_request(&other)?;
    h.send(&[Login {
        client_protocol: PROTOCOL_VERSION,
        connection_request: request,
    }
    .into()])?;
    h.run_until(|h| h.closed.is_some(), 2000)?;
    h.wait(Duration::from_millis(500))?;
    assert!(h.received.iter().any(|p| matches!(
        p,
        ServerPacket::Disconnect(d) if d.reason == DisconnectReason::NOT_AUTHENTICATED
    )));
    assert!(h.game.players().is_empty());
    Ok(())
}

#[test]
fn idle_sessions_time_out_before_login() -> TestResult {
    let mut h = Harness::connect()?;
    h.wait(Duration::from_secs(11))?;
    h.run_until(|h| h.closed.is_some(), 2000)?;
    assert_eq!(h.closed, Some(NetReason::Requested));
    assert_eq!(h.game.sessions(), 0);
    Ok(())
}

const BELOW: BlockPos = BlockPos::new(0, -61, 0);

#[test]
fn fresh_players_get_breathing_metadata() -> TestResult {
    let mut h = Harness::connect()?;
    let runtime_id = h.spawn()?;
    h.wait(Duration::from_millis(100))?;
    let data = h
        .received
        .iter()
        .find_map(|p| match p {
            ServerPacket::SetActorData(d) => Some(d.clone()),
            _ => None,
        })
        .ok_or("no SetActorData")?;
    assert_eq!(data.entity_runtime_id, runtime_id);
    for flag in [
        actor_flag::BREATHING,
        actor_flag::HAS_GRAVITY,
        actor_flag::HAS_COLLISION,
        actor_flag::CLIMB,
    ] {
        assert!(data.metadata.flag(flag), "flag {flag} unset");
    }
    assert_eq!(
        data.metadata.get(metadata_key::AIR_SUPPLY),
        Some(&MetadataValue::Short(300))
    );
    assert_eq!(
        data.metadata.get(metadata_key::AIR_SUPPLY_MAX),
        Some(&MetadataValue::Short(300))
    );
    Ok(())
}

#[test]
fn mining_the_block_below_turns_it_into_air_and_the_player_falls() -> TestResult {
    let (mut h, mut model) = joined(Mode::Survival)?;
    let session = h.session()?;
    assert_eq!(h.game.block_name(BELOW), Some("minecraft:grass_block"));
    stand(&mut h, &mut model, &[(PlayerAction::START_BREAK, BELOW)])?;
    for _ in 0..16 {
        stand(
            &mut h,
            &mut model,
            &[(PlayerAction::CONTINUE_DESTROY_BLOCK, BELOW)],
        )?;
    }
    stand(
        &mut h,
        &mut model,
        &[
            (PlayerAction::STOP_BREAK, BELOW),
            (PlayerAction::PREDICT_DESTROY_BLOCK, BELOW),
        ],
    )?;
    h.wait(Duration::from_millis(100))?;

    assert_eq!(h.game.block_name(BELOW), Some("minecraft:air"));
    assert_eq!(
        block_updates(&h, BELOW),
        vec![network_id(&h, "minecraft:air")?]
    );
    assert_eq!(level_events(&h, level_event::START_BLOCK_CRACKING), 1);
    assert_eq!(level_events(&h, level_event::STOP_BLOCK_CRACKING), 1);
    assert_eq!(level_events(&h, level_event::PARTICLES_DESTROY_BLOCK), 1);
    let start = h
        .received
        .iter()
        .find_map(|p| match p {
            ServerPacket::LevelEvent(e) if e.event == level_event::START_BLOCK_CRACKING => Some(*e),
            _ => None,
        })
        .ok_or("no crack")?;
    assert_eq!(start.data, 65535 / 18);
    assert_eq!(
        start.position,
        Vec3 {
            x: 0.0,
            y: -61.0,
            z: 0.0
        }
    );

    let (states, _) = flat_world()?;
    model.region.set_block(BELOW, states.air())?;
    for _ in 0..10 {
        stand(&mut h, &mut model, &[])?;
    }
    h.wait(Duration::from_millis(100))?;
    let feet = h.game.player_feet(session).ok_or("no player")?;
    assert!(feet.y < -60.5, "the player did not fall: {feet:?}");
    assert!(distance(feet, model.body.feet()) < 0.01);
    assert_eq!(corrections(&h), 0);
    assert_eq!(h.closed, None);
    Ok(())
}

#[test]
fn breaks_that_are_too_fast_far_or_unbreakable_are_refused() -> TestResult {
    let (mut h, mut model) = joined(Mode::Survival)?;
    let grass = network_id(&h, "minecraft:grass_block")?;
    let bedrock = network_id(&h, "minecraft:bedrock")?;

    stand(&mut h, &mut model, &[(PlayerAction::START_BREAK, BELOW)])?;
    for _ in 0..4 {
        stand(
            &mut h,
            &mut model,
            &[(PlayerAction::CONTINUE_DESTROY_BLOCK, BELOW)],
        )?;
    }
    stand(
        &mut h,
        &mut model,
        &[(PlayerAction::PREDICT_DESTROY_BLOCK, BELOW)],
    )?;

    let far = BlockPos::new(12, -61, 0);
    stand(&mut h, &mut model, &[(PlayerAction::START_BREAK, far)])?;
    stand(
        &mut h,
        &mut model,
        &[(PlayerAction::PREDICT_DESTROY_BLOCK, far)],
    )?;

    let floor = BlockPos::new(0, -64, 0);
    stand(&mut h, &mut model, &[(PlayerAction::START_BREAK, floor)])?;
    stand(
        &mut h,
        &mut model,
        &[(PlayerAction::PREDICT_DESTROY_BLOCK, floor)],
    )?;
    h.wait(Duration::from_millis(100))?;

    assert_eq!(h.game.block_name(BELOW), Some("minecraft:grass_block"));
    assert_eq!(h.game.block_name(far), Some("minecraft:grass_block"));
    assert_eq!(h.game.block_name(floor), Some("minecraft:bedrock"));
    assert_eq!(block_updates(&h, BELOW), vec![grass]);
    assert_eq!(block_updates(&h, far), vec![grass, grass]);
    assert_eq!(block_updates(&h, floor), vec![bedrock, bedrock]);
    assert_eq!(level_events(&h, level_event::PARTICLES_DESTROY_BLOCK), 0);
    assert_eq!(h.closed, None);
    Ok(())
}

#[test]
fn creative_players_break_at_once() -> TestResult {
    let (mut h, mut model) = joined(Mode::Creative)?;
    let start = h
        .received
        .iter()
        .find_map(|p| match p {
            ServerPacket::StartGame(s) => Some(s.player_game_mode),
            _ => None,
        })
        .ok_or("no StartGame")?;
    assert_eq!(format!("{start:?}"), "Creative");
    let floor = BlockPos::new(1, -64, 0);
    stand(
        &mut h,
        &mut model,
        &[
            (PlayerAction::START_BREAK, BELOW),
            (PlayerAction::PREDICT_DESTROY_BLOCK, BELOW),
        ],
    )?;
    stand(
        &mut h,
        &mut model,
        &[(PlayerAction::PREDICT_DESTROY_BLOCK, floor)],
    )?;
    h.wait(Duration::from_millis(100))?;
    let air = network_id(&h, "minecraft:air")?;
    assert_eq!(h.game.block_name(BELOW), Some("minecraft:air"));
    assert_eq!(h.game.block_name(floor), Some("minecraft:air"));
    assert_eq!(block_updates(&h, BELOW), vec![air]);
    assert_eq!(block_updates(&h, floor), vec![air]);
    assert_eq!(level_events(&h, level_event::START_BLOCK_CRACKING), 0);
    assert!(item_adds(&h).is_empty(), "creative breaking drops nothing");
    Ok(())
}

fn item_adds(h: &Harness) -> Vec<AddItemActor> {
    h.received
        .iter()
        .filter_map(|p| match p {
            ServerPacket::AddItemActor(a) => Some(a.clone()),
            _ => None,
        })
        .collect()
}

fn item_id(h: &Harness, name: &str) -> AnyResult<i16> {
    h.received
        .iter()
        .find_map(|p| match p {
            ServerPacket::ItemRegistry(r) => r
                .items
                .iter()
                .find(|i| i.name == name)
                .map(|i| i.runtime_id),
            _ => None,
        })
        .ok_or_else(|| format!("no item {name}").into())
}

fn slot_updates(h: &Harness, window: u32, slot: u32) -> Vec<ItemInstance> {
    h.received
        .iter()
        .filter_map(|p| match p {
            ServerPacket::InventorySlot(s) if s.window_id == window && s.slot == slot => {
                Some(s.new_item.clone())
            }
            _ => None,
        })
        .collect()
}

fn responses(h: &Harness) -> Vec<StackResponse> {
    h.received
        .iter()
        .filter_map(|p| match p {
            ServerPacket::ItemStackResponse(r) => Some(r.responses.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn break_block(
    h: &mut Harness,
    model: &mut ClientModel,
    pos: BlockPos,
    ticks: usize,
) -> TestResult {
    stand(h, model, &[(PlayerAction::START_BREAK, pos)])?;
    for _ in 0..ticks {
        stand(h, model, &[(PlayerAction::CONTINUE_DESTROY_BLOCK, pos)])?;
    }
    stand(
        h,
        model,
        &[
            (PlayerAction::STOP_BREAK, pos),
            (PlayerAction::PREDICT_DESTROY_BLOCK, pos),
        ],
    )?;
    h.wait(Duration::from_millis(100))
}

fn drop_request(request_id: i32, slot: u8, count: u8, stack_network_id: i32) -> ClientPacket {
    ItemStackRequest {
        requests: vec![StackRequest {
            request_id,
            actions: vec![StackAction::Drop {
                count,
                source: SlotRef {
                    container: FullContainerName::of(container::HOTBAR),
                    slot,
                    stack_network_id,
                },
                randomly: false,
            }],
            filter_strings: Vec::new(),
            filter_cause: 0,
        }],
    }
    .into()
}

#[test]
fn grass_drops_dirt_by_hand() -> TestResult {
    let (mut h, mut model) = joined(Mode::Survival)?;
    let east = BlockPos::new(1, -61, 0);
    break_block(&mut h, &mut model, east, 17)?;
    assert_eq!(h.game.block_name(east), Some("minecraft:air"));
    let adds = item_adds(&h);
    assert_eq!(adds.len(), 1);
    assert_eq!(adds[0].item.network_id, item_id(&h, "minecraft:dirt")?);
    assert_eq!(adds[0].item.count, 1);
    assert!(
        (adds[0].position.x - 1.5).abs() < 0.25,
        "{:?}",
        adds[0].position
    );
    assert!(
        (adds[0].position.y + 60.5).abs() < 0.25,
        "{:?}",
        adds[0].position
    );
    Ok(())
}

#[test]
fn stone_needs_a_pickaxe_and_its_cobblestone_is_picked_up_and_thrown() -> TestResult {
    let (mut h, mut model) = joined_on(Mode::Survival, Ground::Stone)?;
    let runtime_id = h
        .received
        .iter()
        .find_map(|p| match p {
            ServerPacket::StartGame(s) => Some(s.entity_runtime_id),
            _ => None,
        })
        .ok_or("no StartGame")?;
    let (states, _) = flat_world_on(Ground::Stone)?;
    let east = BlockPos::new(1, -61, 0);
    break_block(&mut h, &mut model, east, 20)?;
    assert_eq!(h.game.block_name(east), Some("minecraft:stone"));
    break_block(&mut h, &mut model, east, 150)?;
    assert_eq!(h.game.block_name(east), Some("minecraft:air"));
    model.region.set_block(east, states.air())?;
    assert!(item_adds(&h).is_empty(), "stone by hand drops nothing");

    let name = h.game.players().first().cloned().ok_or("no player")?;
    h.game.give(&name, "wooden_pickaxe", 1)?;
    h.wait(TICK)?;
    let pickaxe = item_id(&h, "minecraft:wooden_pickaxe")?;
    let given = slot_updates(&h, 0, 0);
    assert_eq!(given.last().map(|i| i.network_id), Some(pickaxe));

    let west = BlockPos::new(-1, -61, 0);
    break_block(&mut h, &mut model, west, 21)?;
    assert_eq!(h.game.block_name(west), Some("minecraft:air"));
    model.region.set_block(west, states.air())?;
    let adds = item_adds(&h);
    assert_eq!(adds.len(), 1);
    let cobblestone = item_id(&h, "minecraft:cobblestone")?;
    assert_eq!(adds[0].item.network_id, cobblestone);
    assert_eq!(adds[0].item.count, 1);
    let worn = slot_updates(&h, 0, 0);
    let worn = worn.last().ok_or("no wear update")?;
    assert_eq!(worn.network_id, pickaxe);
    assert_eq!(worn.user_data.get(..3), Some(&[0xFF, 0xFF, 1][..]));

    walk(&mut h, &mut model, 20)?;
    h.wait(Duration::from_millis(500))?;
    let taken = h
        .received
        .iter()
        .find_map(|p| match p {
            ServerPacket::TakeItemActor(t) => Some(*t),
            _ => None,
        })
        .ok_or("the cobblestone was not picked up")?;
    assert_eq!(taken.item_runtime_id, adds[0].entity_runtime_id);
    assert_eq!(taken.taker_runtime_id, runtime_id);
    assert!(
        h.count(|p| matches!(
            p,
            ServerPacket::RemoveActor(r) if r.entity_unique_id == adds[0].entity_unique_id
        )) == 1
    );
    let picked = slot_updates(&h, 0, 1);
    let picked = picked.last().ok_or("no slot update for the pickup")?;
    assert_eq!(picked.network_id, cobblestone);
    assert_eq!(picked.count, 1);
    let stack_id = picked.stack_network_id.ok_or("no stack id")?;

    h.send(&[drop_request(-1, 1, 5, stack_id)])?;
    h.wait(TICK)?;
    h.send(&[drop_request(-3, 1, 1, stack_id)])?;
    h.wait(Duration::from_millis(200))?;
    h.send(&[drop_request(-5, 1, 1, stack_id)])?;
    h.wait(Duration::from_millis(200))?;
    let answers = responses(&h);
    let status: Vec<(i32, u8)> = answers.iter().map(|r| (r.request_id, r.status)).collect();
    assert_eq!(status, [(-1, 1), (-3, 0), (-5, 1)]);
    let emptied = answers[1]
        .containers
        .as_ref()
        .and_then(|c| c.first())
        .and_then(|c| c.slots.first())
        .ok_or("no slot in the response")?;
    assert_eq!((emptied.slot, emptied.count), (1, 0));
    let adds = item_adds(&h);
    assert_eq!(adds.len(), 2, "the thrown cobblestone is an item again");
    assert_eq!(adds[1].item.network_id, cobblestone);
    assert_ne!(adds[1].entity_runtime_id, adds[0].entity_runtime_id);
    assert_eq!(h.closed, None);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Interest(ChunkPos),
    Admitted(ChunkPos),
    Busy(SourceBusy),
    Cancel,
    Release(RequesterId),
}

struct Recorder {
    inner: Service,
    log: Arc<Mutex<Vec<(Instant, Seen)>>>,
}

impl Recorder {
    fn note(&self, seen: Seen) {
        if let Ok(mut log) = self.log.lock() {
            log.push((Instant::now(), seen));
        }
    }
}

impl ChunkSource for Recorder {
    fn request(&self, req: ChunkRequest) -> Result<Ticket, SourceBusy> {
        let result = self.inner.request(req);
        self.note(match result {
            Ok(_) => Seen::Admitted(req.pos),
            Err(e) => Seen::Busy(e),
        });
        result
    }

    fn update_interest(
        &self,
        requester: RequesterId,
        center: ChunkPos,
        heading: Option<(f32, f32)>,
    ) {
        self.note(Seen::Interest(center));
        self.inner.update_interest(requester, center, heading);
    }

    fn cancel(&self, ticket: Ticket) {
        self.note(Seen::Cancel);
        self.inner.cancel(ticket);
    }

    fn release(&self, requester: RequesterId) {
        self.note(Seen::Release(requester));
        self.inner.release(requester);
    }

    fn drain_ready(&self, region: RegionId, max: usize, out: &mut Vec<ChunkReady>) {
        self.inner.drain_ready(region, max, out);
    }

    fn in_flight(&self) -> usize {
        self.inner.in_flight()
    }
}

#[test]
fn fast_flight_gets_chunks_at_the_capped_rate_nearest_first() -> TestResult {
    const RATE: u32 = 8;
    const BURST: u32 = 32;
    let log = Arc::new(Mutex::new(Vec::new()));
    let log_handle = Arc::clone(&log);
    let recorder_log = Arc::clone(&log);
    let mut h = Harness::connect_with(Mode::Creative, move |generator| {
        Ok(Box::new(Recorder {
            inner: Service::start(
                Settings {
                    threads: 2,
                    per_player_rate: RATE,
                    per_player_burst: BURST,
                    ..Settings::default()
                },
                Arc::new(generator),
            )?,
            log: recorder_log,
        }))
    })?;
    let started = Instant::now();
    h.spawn()?;
    let session = h.session()?;
    let mut model = ClientModel::new()?;
    h.send(&[model.acknowledge().into()])?;
    h.wait(TICK)?;
    let base = model.body.network_position();
    let before = h.count(|p| matches!(p, ServerPacket::LevelChunk(_)));
    let flight = 60;
    for n in 1..=flight {
        model.tick += 1;
        let mut input = model.input(&Controls::default());
        input.input_flags.insert(InputFlag::StartFlying);
        input.position.x = base.x + 3.0 * n as f32;
        h.send(&[input.into()])?;
        h.wait(TICK)?;
        std::thread::sleep(TICK);
    }
    let elapsed = started.elapsed().as_secs_f64();
    let feet = h.game.player_feet(session).ok_or("no player")?;
    assert!(
        feet.x > base.x + 170.0,
        "the server follows the flight: {feet:?}"
    );
    assert_eq!(h.closed, None);

    let log = log.lock().map_err(|_| "log poisoned")?.clone();
    let admitted = log
        .iter()
        .filter(|(_, s)| matches!(s, Seen::Admitted(_)))
        .count();
    let cap = f64::from(BURST) + f64::from(RATE) * elapsed + 1.0;
    assert!(
        (admitted as f64) <= cap,
        "{admitted} chunks generated in {elapsed:.1} s"
    );
    assert!(
        log.iter()
            .any(|(_, s)| matches!(s, Seen::Busy(SourceBusy::Rate))),
        "the flight hits the rate limit"
    );
    let mut center = ChunkPos::new(0, 0);
    let mut last = 0i64;
    for (_, seen) in &log {
        match *seen {
            Seen::Interest(c) => {
                center = c;
                last = 0;
            }
            Seen::Admitted(pos) => {
                let dx = i64::from(pos.x - center.x);
                let dz = i64::from(pos.z - center.z);
                let d2 = dx * dx + dz * dz;
                assert!(d2 >= last, "{pos:?} requested after a nearer chunk");
                last = d2;
            }
            Seen::Busy(_) | Seen::Cancel | Seen::Release(_) => {}
        }
    }
    let during = h.count(|p| matches!(p, ServerPacket::LevelChunk(_))) - before;
    assert!(
        during > 0 && during <= admitted,
        "{during} chunks sent during the flight"
    );
    let far = h.received.iter().any(
        |p| matches!(p, ServerPacket::LevelChunk(c) if c.position.x >= ((feet.x as i32) >> 4) - 3),
    );
    assert!(far, "chunks reach the end of the flight");
    assert!(
        h.max_tick < Duration::from_millis(35),
        "slowest tick {:?}",
        h.max_tick
    );
    let clock = h.clock();
    h.game.handle_event(
        NetEvent::Disconnected {
            session,
            reason: NetReason::Closed,
        },
        clock,
    );
    assert_eq!(h.game.chunks_in_flight(), 0);
    let released = recorder_log_released(&log_handle)?;
    assert_eq!(released, vec![RequesterId(session.get())]);
    Ok(())
}

fn recorder_log_released(log: &Arc<Mutex<Vec<(Instant, Seen)>>>) -> AnyResult<Vec<RequesterId>> {
    let log = log.lock().map_err(|_| "log poisoned")?;
    Ok(log
        .iter()
        .filter_map(|(_, s)| match s {
            Seen::Release(r) => Some(*r),
            _ => None,
        })
        .collect())
}

#[derive(Default)]
struct Held {
    next: u64,
    tickets: std::collections::HashMap<Ticket, ChunkPos>,
    cancelled: Vec<ChunkPos>,
    released: Vec<RequesterId>,
    ready: Vec<ChunkReady>,
}

struct Holding {
    generator: FlatGenerator,
    held: Arc<Mutex<Held>>,
}

impl ChunkSource for Holding {
    fn request(&self, req: ChunkRequest) -> Result<Ticket, SourceBusy> {
        let mut held = self.held.lock().map_err(|_| SourceBusy::Closed)?;
        held.next += 1;
        let ticket = Ticket(held.next);
        if req.pos.x.abs() <= 3 && req.pos.z.abs() <= 3 {
            held.ready
                .push(ChunkReady::Generated(self.generator.generate(req.pos)));
        } else {
            held.tickets.insert(ticket, req.pos);
        }
        Ok(ticket)
    }

    fn update_interest(&self, _: RequesterId, _: ChunkPos, _: Option<(f32, f32)>) {}

    fn cancel(&self, ticket: Ticket) {
        if let Ok(mut held) = self.held.lock()
            && let Some(pos) = held.tickets.remove(&ticket)
        {
            held.cancelled.push(pos);
        }
    }

    fn release(&self, requester: RequesterId) {
        if let Ok(mut held) = self.held.lock() {
            held.tickets.clear();
            held.released.push(requester);
        }
    }

    fn drain_ready(&self, _: RegionId, max: usize, out: &mut Vec<ChunkReady>) {
        if let Ok(mut held) = self.held.lock() {
            let n = held.ready.len().min(max);
            out.extend(held.ready.drain(..n));
        }
    }

    fn in_flight(&self) -> usize {
        0
    }
}

#[test]
fn chunks_left_behind_are_cancelled_and_a_leaving_player_releases_the_rest() -> TestResult {
    let held = Arc::new(Mutex::new(Held::default()));
    let shared = Arc::clone(&held);
    let mut h = Harness::connect_with(Mode::Creative, move |generator| {
        Ok(Box::new(Holding {
            generator,
            held: shared,
        }))
    })?;
    h.spawn()?;
    let session = h.session()?;
    let mut model = ClientModel::new()?;
    h.send(&[model.acknowledge().into()])?;
    h.wait(TICK)?;
    let base = model.body.network_position();
    for n in 1..=60 {
        model.tick += 1;
        let mut input = model.input(&Controls::default());
        input.input_flags.insert(InputFlag::StartFlying);
        input.position.x = base.x + 3.0 * n as f32;
        h.send(&[input.into()])?;
        h.wait(TICK)?;
    }
    let feet = h.game.player_feet(session).ok_or("no player")?;
    let center = ChunkPos::new((feet.x.floor() as i32) >> 4, (feet.z.floor() as i32) >> 4);
    {
        let held = held.lock().map_err(|_| "poisoned")?;
        assert!(
            held.cancelled.len() > 10,
            "{} cancelled",
            held.cancelled.len()
        );
        assert!(held.cancelled.iter().all(|p| p.x < center.x));
        assert!(!held.tickets.is_empty());
        for pos in held.tickets.values() {
            let (dx, dz) = (pos.x - center.x, pos.z - center.z);
            assert!(
                dx * dx + dz * dz <= 9,
                "{pos:?} still held around {center:?}"
            );
        }
    }
    let clock = h.clock();
    h.game.handle_event(
        NetEvent::Disconnected {
            session,
            reason: NetReason::Closed,
        },
        clock,
    );
    let held = held.lock().map_err(|_| "poisoned")?;
    assert_eq!(held.released, vec![RequesterId(session.get())]);
    assert!(held.tickets.is_empty());
    Ok(())
}

struct VoidWest {
    flat: FlatGenerator,
    air: lesslands_world::StateId,
}

impl VoidWest {
    fn new(states: &BlockStates, flat: FlatGenerator) -> Self {
        Self {
            flat,
            air: states.air(),
        }
    }

    fn chunk(&self, pos: ChunkPos) -> lesslands_world::Chunk {
        if pos.x < 0 {
            lesslands_world::Chunk::new(pos, self.air, lesslands_world::chunk::PLAINS)
        } else {
            self.flat.generate(pos)
        }
    }
}

impl lesslands_worldgen::Generator for VoidWest {
    fn generate(
        &self,
        pos: ChunkPos,
    ) -> Result<lesslands_world::Chunk, lesslands_worldgen::GenerateError> {
        Ok(self.chunk(pos))
    }
}

fn void_west_model() -> AnyResult<ClientModel> {
    let (states, generator) = flat_world()?;
    let spawn = generator.spawn();
    let void = VoidWest::new(&states, generator);
    let mut region = Region::whole_world(256);
    for x in -3..=3 {
        for z in -3..=3 {
            region.adopt(void.chunk(ChunkPos::new(x, z)))?;
        }
    }
    Ok(ClientModel {
        body: Body::at_feet(Vec3 {
            x: spawn.x as f32 + 0.5,
            y: spawn.y as f32,
            z: spawn.z as f32 + 0.5,
        }),
        tick: 0,
        region,
        solids: SolidBlocks::from_states(&states),
    })
}

fn void_west_harness() -> AnyResult<Harness> {
    Harness::connect_with(Mode::Survival, |generator| {
        let states = BlockStates::vanilla()?;
        Ok(Box::new(Service::start(
            Settings {
                threads: 2,
                ..Settings::default()
            },
            Arc::new(VoidWest::new(&states, generator)),
        )?))
    })
}

fn health_updates(h: &Harness) -> Vec<f32> {
    h.received
        .iter()
        .filter_map(|p| match p {
            ServerPacket::UpdateAttributes(u) => u
                .attributes
                .iter()
                .find(|a| a.name == "minecraft:health")
                .map(|a| a.value),
            _ => None,
        })
        .collect()
}

fn actor_events(h: &Harness, event: u8) -> usize {
    h.count(|p| matches!(p, ServerPacket::ActorEvent(e) if e.event == event))
}

fn fall_into_the_void(h: &mut Harness, model: &mut ClientModel) -> TestResult {
    let session = h.session()?;
    h.send(&[model.acknowledge().into()])?;
    h.wait(TICK)?;
    for _ in 0..400 {
        if h.game.player_alive(session) == Some(false) {
            return Ok(());
        }
        let input = if model.body.feet().x > -1.0 {
            model.walk(90.0)
        } else {
            model.stand(&[])
        };
        h.send(&[input.into()])?;
        h.wait(TICK)?;
    }
    Err("the player never died".into())
}

#[test]
fn a_ten_block_fall_costs_seven_health() -> TestResult {
    use lesslands_proto::packets::survival::actor_event;
    let mut h = Harness::connect_lifted(Mode::Survival, 10, flat_source)?;
    h.spawn()?;
    let session = h.session()?;
    let mut model = ClientModel::new()?;
    model.body = Body::at_feet(Vec3 {
        x: 0.5,
        y: -50.0,
        z: 0.5,
    });
    h.send(&[model.acknowledge().into()])?;
    h.wait(TICK)?;
    let before = health_updates(&h).len();
    let mut landed = None;
    for t in 0..60 {
        stand(&mut h, &mut model, &[])?;
        if model.body.on_ground && landed.is_none() {
            landed = Some(t);
        }
        if landed.is_some_and(|l| t > l + 1) {
            break;
        }
    }
    assert!(landed.is_some(), "the client model never landed");
    let feet = h.game.player_feet(session).ok_or("no player")?;
    assert_eq!(feet.y, -60.0);
    let updates = health_updates(&h);
    assert_eq!(updates.get(before), Some(&13.0), "{updates:?}");
    let stats = h.game.player_stats(session).ok_or("no stats")?;
    assert!((13.0..=14.0).contains(&stats.health), "{stats:?}");
    assert_eq!(actor_events(&h, actor_event::HURT), 1);
    assert_eq!(actor_events(&h, actor_event::DEATH), 0);
    assert_eq!(corrections(&h), 0);
    assert_eq!(h.game.player_alive(session), Some(true));
    assert_eq!(h.closed, None);
    Ok(())
}

#[test]
fn falling_into_the_void_kills_then_respawns_at_spawn_without_corrections() -> TestResult {
    use lesslands_proto::packets::survival::{
        PlayerActionPacket, RESPAWN_ACTION, Respawn, RespawnState, actor_event,
    };
    let mut h = void_west_harness()?;
    let runtime_id = h.spawn()?;
    let session = h.session()?;
    let mut model = void_west_model()?;
    let spawn = model.body.feet();
    fall_into_the_void(&mut h, &mut model)?;
    h.wait(TICK)?;
    assert_eq!(h.game.player_alive(session), Some(false));
    assert_eq!(health_updates(&h).last(), Some(&0.0));
    assert_eq!(actor_events(&h, actor_event::DEATH), 1);
    assert!(actor_events(&h, actor_event::HURT) >= 5);
    let message = h.received.iter().find_map(|p| match p {
        ServerPacket::Text(t) => Some(t.message.clone()),
        _ => None,
    });
    assert!(
        message
            .as_deref()
            .is_some_and(|m| m.ends_with("fell out of the world")),
        "{message:?}"
    );
    assert!(h.received.iter().any(|p| matches!(
        p,
        ServerPacket::Respawn(r) if r.state == RespawnState::SearchingForSpawn
    )));

    for _ in 0..5 {
        h.send(&[model.stand(&[]).into()])?;
        h.wait(TICK)?;
    }
    assert_eq!(h.game.player_alive(session), Some(false));

    let corrections_before = corrections(&h);
    let request = Respawn {
        position: Vec3::default(),
        state: RespawnState::ClientReadyToSpawn,
        entity_runtime_id: runtime_id,
    };
    let action = PlayerActionPacket {
        entity_runtime_id: runtime_id,
        action: PlayerAction::from_raw(RESPAWN_ACTION)?,
        block_position: WireBlockPos::default(),
        result_position: WireBlockPos::default(),
        face: -1,
    };
    h.send(&[request.into(), action.into()])?;
    h.wait(TICK)?;
    assert_eq!(h.game.player_alive(session), Some(true));
    let ready = h
        .received
        .iter()
        .find_map(|p| match p {
            ServerPacket::Respawn(r) if r.state == RespawnState::ReadyToSpawn => Some(*r),
            _ => None,
        })
        .ok_or("no ReadyToSpawn")?;
    assert_eq!(ready.entity_runtime_id, runtime_id);
    assert_eq!(ready.position, Body::at_feet(spawn).network_position());
    assert_eq!(health_updates(&h).last(), Some(&20.0));

    model.body = Body::at_feet(spawn);
    h.send(&[model.acknowledge().into()])?;
    h.wait(TICK)?;
    for _ in 0..30 {
        stand(&mut h, &mut model, &[])?;
    }
    let feet = h.game.player_feet(session).ok_or("no player")?;
    assert_eq!(feet, spawn);
    let stats = h.game.player_stats(session).ok_or("no stats")?;
    assert_eq!(
        (stats.health, stats.food, stats.saturation, stats.exhaustion),
        (20.0, 20, 5.0, 0.0)
    );
    assert_eq!(corrections(&h), corrections_before);
    assert_eq!(actor_events(&h, actor_event::DEATH), 1);
    assert_eq!(h.closed, None);
    Ok(())
}

const LAKE_BOTTOM: i32 = -63;
const LAKE_TOP: i32 = -61;
const LAKE_HALF_WIDTH: i32 = 4;

struct Lake {
    flat: FlatGenerator,
    water: lesslands_world::StateId,
    xs: std::ops::RangeInclusive<i32>,
}

impl Lake {
    fn new(
        states: &BlockStates,
        flat: FlatGenerator,
        xs: std::ops::RangeInclusive<i32>,
    ) -> AnyResult<Self> {
        let water = states.default_state("minecraft:water").ok_or("no water")?;
        Ok(Self { flat, water, xs })
    }

    fn chunk(&self, pos: ChunkPos) -> lesslands_world::Chunk {
        let mut chunk = self.flat.generate(pos);
        for lx in 0..16u8 {
            for lz in 0..16u8 {
                let (x, z) = (pos.x * 16 + i32::from(lx), pos.z * 16 + i32::from(lz));
                if !self.xs.contains(&x) || z.abs() > LAKE_HALF_WIDTH {
                    continue;
                }
                for y in LAKE_BOTTOM..=LAKE_TOP {
                    if chunk.set_block(lx, y, lz, self.water).is_err() {
                        return chunk;
                    }
                }
            }
        }
        chunk
    }
}

impl lesslands_worldgen::Generator for Lake {
    fn generate(
        &self,
        pos: ChunkPos,
    ) -> Result<lesslands_world::Chunk, lesslands_worldgen::GenerateError> {
        Ok(self.chunk(pos))
    }
}

fn lake_harness(xs: std::ops::RangeInclusive<i32>, lift: i32) -> AnyResult<(Harness, ClientModel)> {
    let lake_xs = xs.clone();
    let mut h = Harness::connect_full(Mode::Survival, Ground::Grass, lift, |generator| {
        let states = BlockStates::vanilla()?;
        Ok(Box::new(Service::start(
            Settings {
                threads: 2,
                ..Settings::default()
            },
            Arc::new(Lake::new(&states, generator, lake_xs)?),
        )?))
    })?;
    h.spawn()?;
    let (states, generator) = flat_world()?;
    let spawn = generator.spawn();
    let lake = Lake::new(&states, generator, xs)?;
    let mut region = Region::whole_world(256);
    for x in -3..=3 {
        for z in -3..=3 {
            region.adopt(lake.chunk(ChunkPos::new(x, z)))?;
        }
    }
    let mut model = ClientModel {
        body: Body::at_feet(Vec3 {
            x: spawn.x as f32 + 0.5,
            y: (spawn.y + lift) as f32,
            z: spawn.z as f32 + 0.5,
        }),
        tick: 0,
        region,
        solids: SolidBlocks::from_states(&states),
    };
    h.send(&[model.acknowledge().into()])?;
    h.wait(TICK)?;
    Ok((h, model))
}

impl ClientModel {
    fn act(&mut self, controls: &Controls) -> PlayerAuthInput {
        let world = WorldView::new(&self.region, &self.solids);
        step(&mut self.body, controls, &world);
        self.tick += 1;
        let mut input = self.input(controls);
        input.pitch = controls.pitch;
        for (on, flag) in [
            (controls.jump_start, InputFlag::StartJumping),
            (controls.jump_held, InputFlag::Jumping),
            (controls.jump_held, InputFlag::JumpDown),
            (controls.sprint_start, InputFlag::StartSprinting),
            (controls.sprint_stop, InputFlag::StopSprinting),
            (controls.swim_start, InputFlag::StartSwimming),
            (controls.swim_stop, InputFlag::StopSwimming),
            (controls.want_down, InputFlag::WantDown),
            (self.body.sprinting, InputFlag::Sprinting),
        ] {
            if on {
                input.input_flags.insert(flag);
            }
        }
        input
    }
}

fn act(h: &mut Harness, model: &mut ClientModel, controls: &Controls) -> TestResult {
    let input = model.act(controls);
    h.send(&[input.into()])?;
    h.wait(TICK)
}

fn swim_east(jump: bool) -> Controls {
    Controls {
        raw_move: Vec2 { x: 0.0, y: 1.0 },
        yaw: -90.0,
        jump_held: jump,
        ..Controls::default()
    }
}

fn air_updates(h: &Harness) -> Vec<(i16, bool)> {
    h.received
        .iter()
        .filter_map(|p| match p {
            ServerPacket::SetActorData(d) if d.metadata.get(metadata_key::NAME).is_none() => {
                match d.metadata.get(metadata_key::AIR_SUPPLY) {
                    Some(MetadataValue::Short(air)) => {
                        Some((*air, d.metadata.flag(actor_flag::BREATHING)))
                    }
                    _ => None,
                }
            }
            _ => None,
        })
        .collect()
}

fn dive(h: &mut Harness, model: &mut ClientModel) -> TestResult {
    for _ in 0..80 {
        if model.body.feet().x > 7.0 {
            break;
        }
        act(h, model, &swim_east(false))?;
    }
    for _ in 0..40 {
        act(h, model, &Controls::default())?;
    }
    if model.body.feet().y > (LAKE_BOTTOM as f32) + 0.01 {
        return Err(format!("the model did not sink: {:?}", model.body.feet()).into());
    }
    Ok(())
}

#[test]
fn swimming_across_a_lake_and_climbing_out_needs_no_correction() -> TestResult {
    use lesslands_proto::packets::survival::actor_event;
    let (mut h, mut model) = lake_harness(3..=14, 0)?;
    let session = h.session()?;
    let mut lowest = f32::MAX;
    let mut swam = false;
    for _ in 0..500 {
        act(&mut h, &mut model, &swim_east(true))?;
        let feet = h.game.player_feet(session).ok_or("no player")?;
        lowest = lowest.min(feet.y);
        swam |= model.body.in_water && feet.x > 8.0;
        if feet.x > 17.0 && model.body.on_ground {
            break;
        }
    }
    let feet = h.game.player_feet(session).ok_or("no player")?;
    assert!(swam, "never swam");
    assert!(lowest < -60.5, "{lowest}");
    assert!(feet.x > 17.0 && feet.y == -60.0, "{feet:?}");
    assert_eq!(feet, model.body.feet());
    assert_eq!(corrections(&h), 0);
    assert_eq!(actor_events(&h, actor_event::HURT), 0);
    assert_eq!(h.game.player_air(session), Some(300));
    assert_eq!(h.game.player_alive(session), Some(true));
    assert_eq!(h.closed, None);
    Ok(())
}

#[test]
fn sprint_swimming_dives_and_surfaces_without_correction() -> TestResult {
    let (mut h, mut model) = lake_harness(3..=14, 0)?;
    let session = h.session()?;
    let mut started = None;
    let mut stopped = false;
    let mut posed = false;
    for t in 0..500 {
        let mut c = swim_east(false);
        match started {
            None if model.body.in_water => {
                c.sprint_start = true;
                c.swim_start = true;
                started = Some(t);
            }
            Some(at) if !stopped => {
                c.pitch = if t < at + 25 { 40.0 } else { -35.0 };
                if model.body.feet().x > 13.0 {
                    c.swim_stop = true;
                    c.sprint_stop = true;
                    stopped = true;
                }
            }
            Some(_) => c.jump_held = true,
            None => {}
        }
        act(&mut h, &mut model, &c)?;
        posed |= model.body.swim_pose();
        if model.body.feet().x > 17.0 && model.body.on_ground {
            break;
        }
    }
    let feet = h.game.player_feet(session).ok_or("no player")?;
    assert!(posed && stopped, "posed {posed} stopped {stopped}");
    assert!(feet.x > 17.0 && feet.y == -60.0, "{feet:?}");
    assert_eq!(feet, model.body.feet());
    let swimming = h.count(|p| {
        matches!(p, ServerPacket::SetActorData(d)
            if d.metadata.get(metadata_key::NAME).is_none() && d.metadata.flag(actor_flag::SWIMMING))
    });
    assert!(swimming > 0);
    assert_eq!(corrections(&h), 0);
    assert_eq!(h.game.player_air(session), Some(300));
    assert_eq!(h.closed, None);
    Ok(())
}

#[test]
fn staying_under_water_drowns_the_player() -> TestResult {
    use lesslands_proto::packets::survival::actor_event;
    let (mut h, mut model) = lake_harness(3..=14, 0)?;
    let session = h.session()?;
    dive(&mut h, &mut model)?;
    let mut died = None;
    for t in 0..700 {
        if h.game.player_alive(session) == Some(false) {
            died = Some(t);
            break;
        }
        act(&mut h, &mut model, &Controls::default())?;
    }
    h.wait(TICK)?;
    let died = died.ok_or("the player never drowned")?;
    assert!((400..=700).contains(&died), "died after {died} ticks");
    let updates = air_updates(&h);
    assert!(
        updates
            .iter()
            .all(|(air, breathing)| !breathing && (0..300).contains(air))
    );
    assert!(updates.contains(&(0, false)));
    assert!(
        updates.windows(2).take(250).all(|w| w[1].0 < w[0].0),
        "{updates:?}"
    );
    assert!(actor_events(&h, actor_event::HURT) >= 10);
    assert_eq!(actor_events(&h, actor_event::DEATH), 1);
    assert_eq!(health_updates(&h).last(), Some(&0.0));
    let message = h.received.iter().find_map(|p| match p {
        ServerPacket::Text(t) => Some(t.message.clone()),
        _ => None,
    });
    assert!(
        message.as_deref().is_some_and(|m| m.ends_with(" drowned")),
        "{message:?}"
    );
    assert_eq!(corrections(&h), 0);
    Ok(())
}

#[test]
fn surfacing_refills_the_air_and_shows_breathing_again() -> TestResult {
    let (mut h, mut model) = lake_harness(3..=14, 0)?;
    let session = h.session()?;
    dive(&mut h, &mut model)?;
    for _ in 0..60 {
        act(&mut h, &mut model, &Controls::default())?;
    }
    let air = h.game.player_air(session).ok_or("no player")?;
    assert!((150..280).contains(&air), "{air}");
    let rise = Controls {
        jump_held: true,
        ..Controls::default()
    };
    for _ in 0..80 {
        act(&mut h, &mut model, &rise)?;
    }
    assert_eq!(h.game.player_air(session), Some(300));
    let updates = air_updates(&h);
    assert_eq!(updates.last(), Some(&(300, true)), "{updates:?}");
    assert!(updates.iter().filter(|(_, breathing)| *breathing).count() == 1);
    let lowest = updates
        .iter()
        .map(|(air, _)| *air)
        .min()
        .ok_or("no updates")?;
    assert!(lowest < 280);
    assert_eq!(corrections(&h), 0);
    assert_eq!(h.closed, None);
    Ok(())
}

#[test]
fn falling_into_a_lake_costs_no_health() -> TestResult {
    use lesslands_proto::packets::survival::actor_event;
    let (mut h, mut model) = lake_harness(-4..=4, 14)?;
    let session = h.session()?;
    for _ in 0..80 {
        act(&mut h, &mut model, &Controls::default())?;
    }
    let feet = h.game.player_feet(session).ok_or("no player")?;
    assert!(feet.y < -60.0, "{feet:?}");
    assert_eq!(actor_events(&h, actor_event::HURT), 0);
    let stats = h.game.player_stats(session).ok_or("no stats")?;
    assert_eq!(stats.health, 20.0);
    assert_eq!(corrections(&h), 0);
    Ok(())
}

#[test]
fn actions_while_dead_are_refused_until_the_player_is_kicked() -> TestResult {
    let mut h = void_west_harness()?;
    h.spawn()?;
    let session = h.session()?;
    let mut model = void_west_model()?;
    fall_into_the_void(&mut h, &mut model)?;
    for _ in 0..20 {
        if h.closed.is_some() {
            break;
        }
        let input = model.stand(&[(PlayerAction::START_BREAK, BELOW)]);
        h.send(&[input.into()])?;
        h.wait(Duration::from_millis(300))?;
    }
    h.run_until(|h| h.closed.is_some(), 2000)?;
    assert_eq!(h.game.player_alive(session), None);
    assert_eq!(block_updates(&h, BELOW), Vec::<u32>::new());
    Ok(())
}

#[test]
fn a_living_player_claiming_a_respawn_is_refused() -> TestResult {
    use lesslands_proto::packets::survival::{Respawn, RespawnState};
    let (mut h, mut model) = joined(Mode::Survival)?;
    let session = h.session()?;
    let runtime_id = h
        .received
        .iter()
        .find_map(|p| match p {
            ServerPacket::StartGame(s) => Some(s.entity_runtime_id),
            _ => None,
        })
        .ok_or("no StartGame")?;
    let before = h.game.player_feet(session).ok_or("no player")?;
    for _ in 0..20 {
        if h.closed.is_some() {
            break;
        }
        h.send(&[Respawn {
            position: Vec3::default(),
            state: RespawnState::ClientReadyToSpawn,
            entity_runtime_id: runtime_id,
        }
        .into()])?;
        stand(&mut h, &mut model, &[])?;
        h.wait(Duration::from_millis(300))?;
    }
    h.run_until(|h| h.closed.is_some(), 2000)?;
    assert!(
        !h.received
            .iter()
            .any(|p| matches!(p, ServerPacket::Respawn(_))),
        "a living player gets no respawn"
    );
    assert!(distance(model.body.feet(), before) < 0.01);
    Ok(())
}

fn die_by_fall_holding_a_pickaxe(keep_inventory: bool) -> AnyResult<(Harness, u64, i16)> {
    let mut h = Harness::connect_lifted(Mode::Survival, 30, flat_source)?;
    h.game.set_keep_inventory(keep_inventory);
    let runtime_id = h.spawn()?;
    let session = h.session()?;
    let mut model = ClientModel::new()?;
    model.body = Body::at_feet(Vec3 {
        x: 0.5,
        y: -30.0,
        z: 0.5,
    });
    h.send(&[model.acknowledge().into()])?;
    h.wait(TICK)?;
    let name = h.game.players().first().cloned().ok_or("no player")?;
    h.game.give(&name, "wooden_pickaxe", 1)?;
    h.wait(TICK)?;
    let pickaxe = item_id(&h, "minecraft:wooden_pickaxe")?;
    assert_eq!(
        slot_updates(&h, 0, 0).last().map(|i| i.network_id),
        Some(pickaxe)
    );
    for _ in 0..120 {
        if h.game.player_alive(session) == Some(false) {
            break;
        }
        stand(&mut h, &mut model, &[])?;
    }
    assert_eq!(
        h.game.player_alive(session),
        Some(false),
        "the fall did not kill"
    );
    for _ in 0..3 {
        h.send(&[model.stand(&[]).into()])?;
        h.wait(TICK)?;
    }
    Ok((h, runtime_id, pickaxe))
}

fn respawn_now(h: &mut Harness, runtime_id: u64) -> TestResult {
    use lesslands_proto::packets::survival::{
        PlayerActionPacket, RESPAWN_ACTION, Respawn, RespawnState,
    };
    let session = h.session()?;
    let contents = |h: &Harness| {
        h.count(|p| matches!(p, ServerPacket::InventoryContent(c) if c.window_id == 0))
    };
    let before = contents(h);
    h.send(&[
        Respawn {
            position: Vec3::default(),
            state: RespawnState::ClientReadyToSpawn,
            entity_runtime_id: runtime_id,
        }
        .into(),
        PlayerActionPacket {
            entity_runtime_id: runtime_id,
            action: PlayerAction::from_raw(RESPAWN_ACTION)?,
            block_position: WireBlockPos::default(),
            result_position: WireBlockPos::default(),
            face: -1,
        }
        .into(),
    ])?;
    h.wait(TICK)?;
    assert_eq!(h.game.player_alive(session), Some(true));
    assert_eq!(
        contents(h),
        before + 1,
        "the inventory is resent after respawn"
    );
    Ok(())
}

fn last_inventory(h: &Harness) -> AnyResult<Vec<ItemInstance>> {
    h.received
        .iter()
        .rev()
        .find_map(|p| match p {
            ServerPacket::InventoryContent(c) if c.window_id == 0 => Some(c.content.clone()),
            _ => None,
        })
        .ok_or_else(|| "no inventory content".into())
}

#[test]
fn dying_drops_the_inventory_where_the_player_died() -> TestResult {
    let (mut h, runtime_id, pickaxe) = die_by_fall_holding_a_pickaxe(false)?;
    let session = h.session()?;
    let feet = h.game.player_feet(session).ok_or("no player")?;
    assert_eq!(feet.y, -60.0);
    let adds = item_adds(&h);
    let dropped = adds
        .iter()
        .find(|a| a.item.network_id == pickaxe)
        .ok_or("the pickaxe did not drop")?;
    assert_eq!(adds.len(), 1);
    assert_eq!(dropped.item.count, 1);
    assert!((dropped.position.x - feet.x).abs() < 0.5, "{dropped:?}");
    assert!((dropped.position.z - feet.z).abs() < 0.5, "{dropped:?}");
    assert!(
        (feet.y..feet.y + 2.5).contains(&dropped.position.y),
        "{dropped:?}"
    );

    let before = responses(&h).len();
    h.send(&[drop_request(-3, 0, 1, 1)])?;
    h.wait(TICK)?;
    let refused = responses(&h);
    assert_eq!(refused.len(), before + 1);
    assert_eq!(refused.last().map(|r| r.status), Some(status::ERROR));
    assert_eq!(item_adds(&h).len(), 1);

    respawn_now(&mut h, runtime_id)?;
    let content = last_inventory(&h)?;
    assert_eq!(content.len(), 36);
    assert!(content.iter().all(|i| i.network_id == 0));
    assert_eq!(h.closed, None);
    Ok(())
}

#[test]
fn stack_requests_while_dead_count_until_the_player_is_kicked() -> TestResult {
    let (mut h, _, _) = die_by_fall_holding_a_pickaxe(true)?;
    let session = h.session()?;
    for n in 0..20 {
        if h.closed.is_some() {
            break;
        }
        h.send(&[drop_request(-1 - 2 * n, 0, 1, 1)])?;
        h.wait(Duration::from_millis(300))?;
    }
    h.run_until(|h| h.closed.is_some(), 2000)?;
    assert_eq!(h.game.player_alive(session), None);
    assert!(responses(&h).iter().all(|r| r.status == status::ERROR));
    assert!(item_adds(&h).is_empty());
    Ok(())
}

#[test]
fn keep_inventory_keeps_the_items_through_death() -> TestResult {
    let (mut h, runtime_id, pickaxe) = die_by_fall_holding_a_pickaxe(true)?;
    assert!(
        item_adds(&h).is_empty(),
        "nothing drops with keep_inventory"
    );
    respawn_now(&mut h, runtime_id)?;
    let content = last_inventory(&h)?;
    assert_eq!(content.first().map(|i| i.network_id), Some(pickaxe));
    assert_eq!(h.closed, None);
    Ok(())
}

struct TempWorld(std::path::PathBuf);

impl Drop for TempWorld {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn stored_source(
    dir: &std::path::Path,
    slot: &mut Option<Storage>,
) -> impl FnOnce(FlatGenerator) -> AnyResult<Box<dyn ChunkSource>> {
    move |generator| {
        let states = BlockStates::vanilla()?;
        let log: lesslands_storage::Log = Arc::new(|_, _| {});
        let (store, _) = WorldStore::open(
            dir,
            &lesslands_storage::Identity {
                seed: 7,
                generator: "flat".into(),
                generator_settings: "e2e".into(),
                generator_version: 1,
            },
            generator.spawn(),
            Arc::new(Blocks::new(&states)),
            lesslands_storage::Options::default(),
            Arc::clone(&log),
        )?;
        let storage = Storage::start(store, lesslands_storage::Settings::default(), log)?;
        let generation = Service::start(
            Settings {
                threads: 2,
                ..Settings::default()
            },
            Arc::new(Persisting::new(Arc::new(generator), storage.saver())),
        )?;
        let source = storage.source(Arc::new(generation));
        *slot = Some(storage);
        Ok(Box::new(source))
    }
}

#[test]
fn a_broken_block_stays_broken_after_a_restart() -> TestResult {
    let dir =
        TempWorld(std::env::temp_dir().join(format!("lesslands-e2e-world-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    let beside = BlockPos::new(1, -61, 0);

    let mut storage = None;
    let (mut h, mut model) = joined_with(Mode::Creative, stored_source(&dir.0, &mut storage))?;
    let first = storage.ok_or("no storage")?;
    h.game.attach_storage(first.saver(), None, h.now);
    let grass = h.game.block_name(beside).map(str::to_owned);
    assert_eq!(grass.as_deref(), Some("minecraft:grass_block"));
    stand(
        &mut h,
        &mut model,
        &[
            (PlayerAction::START_BREAK, BELOW),
            (PlayerAction::PREDICT_DESTROY_BLOCK, BELOW),
        ],
    )?;
    h.wait(Duration::from_millis(100))?;
    assert_eq!(h.game.block_name(BELOW), Some("minecraft:air"));
    assert_eq!(h.game.dirty_chunks(), 1);
    h.game.shutdown(h.now);
    assert_eq!(h.game.dirty_chunks(), 0);
    drop(h);
    let stats = first.close();
    assert_eq!(stats.failed, 0);
    assert!(stats.saved >= 1, "{stats:?}");
    assert_eq!(stats.loaded, 0);

    let mut storage = None;
    let (h, _) = joined_with(Mode::Creative, stored_source(&dir.0, &mut storage))?;
    let second = storage.ok_or("no storage")?;
    assert_eq!(h.game.block_name(BELOW), Some("minecraft:air"));
    assert_eq!(h.game.block_name(beside), grass.as_deref());
    let stats = second.stats();
    assert!(stats.loaded >= 1, "{stats:?}");
    assert_eq!(
        stats.generated, 0,
        "every chunk near spawn was saved: {stats:?}"
    );
    drop(h);
    second.close();
    Ok(())
}

#[test]
fn an_edited_chunk_left_behind_is_saved_and_comes_back_from_disk() -> TestResult {
    let dir =
        TempWorld(std::env::temp_dir().join(format!("lesslands-e2e-evict-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    let mut storage = None;
    let (mut h, mut model) = joined_with(Mode::Creative, stored_source(&dir.0, &mut storage))?;
    let storage = storage.ok_or("no storage")?;
    h.game.attach_storage(storage.saver(), None, h.now);
    stand(
        &mut h,
        &mut model,
        &[
            (PlayerAction::START_BREAK, BELOW),
            (PlayerAction::PREDICT_DESTROY_BLOCK, BELOW),
        ],
    )?;
    h.wait(Duration::from_millis(100))?;
    assert_eq!(h.game.block_name(BELOW), Some("minecraft:air"));
    let base = model.body.network_position();
    let fly = |h: &mut Harness, model: &mut ClientModel, offsets: &mut dyn Iterator<Item = f32>| {
        for dx in offsets {
            model.tick += 1;
            let mut input = model.input(&Controls::default());
            input.input_flags.insert(InputFlag::StartFlying);
            input.position.x = base.x + dx;
            h.send(&[input.into()])?;
            h.wait(TICK)?;
        }
        TestResult::Ok(())
    };
    fly(&mut h, &mut model, &mut (1..=60).map(|n| 3.0 * n as f32))?;
    fly(&mut h, &mut model, &mut std::iter::repeat_n(180.0, 120))?;
    assert_eq!(h.game.block_name(BELOW), None, "the chunk was not unloaded");
    assert_eq!(h.game.dirty_chunks(), 0);
    let saver = storage.saver();
    let give_up = Instant::now() + Duration::from_secs(20);
    while saver.backlog() > 0 && Instant::now() < give_up {
        std::thread::sleep(Duration::from_millis(5));
    }
    fly(
        &mut h,
        &mut model,
        &mut (0..60).rev().map(|n| 3.0 * n as f32),
    )?;
    fly(&mut h, &mut model, &mut std::iter::repeat_n(0.0, 40))?;
    assert_eq!(h.game.block_name(BELOW), Some("minecraft:air"));
    assert!(storage.stats().loaded >= 1, "{:?}", storage.stats());
    drop(h);
    assert_eq!(storage.close().failed, 0);
    Ok(())
}

#[test]
fn autosave_and_save_all_write_edits_while_the_server_runs() -> TestResult {
    let dir = TempWorld(
        std::env::temp_dir().join(format!("lesslands-e2e-autosave-{}", std::process::id())),
    );
    let _ = std::fs::remove_dir_all(&dir.0);
    let mut storage = None;
    let (mut h, mut model) = joined_with(Mode::Creative, stored_source(&dir.0, &mut storage))?;
    let storage = storage.ok_or("no storage")?;
    h.game
        .attach_storage(storage.saver(), Some(Duration::from_secs(1)), h.now);
    let saver = storage.saver();
    let settle = |h: &mut Harness| -> TestResult {
        let give_up = Instant::now() + Duration::from_secs(20);
        while saver.backlog() > 0 && Instant::now() < give_up {
            std::thread::sleep(Duration::from_millis(5));
        }
        h.wait(TICK)
    };
    settle(&mut h)?;
    let before = storage.stats().saved;
    stand(
        &mut h,
        &mut model,
        &[
            (PlayerAction::START_BREAK, BELOW),
            (PlayerAction::PREDICT_DESTROY_BLOCK, BELOW),
        ],
    )?;
    assert_eq!(h.game.dirty_chunks(), 1);
    h.wait(Duration::from_millis(1100))?;
    assert_eq!(h.game.dirty_chunks(), 0, "autosave did not run");
    settle(&mut h)?;
    let give_up = Instant::now() + Duration::from_secs(20);
    while storage.stats().saved == before && Instant::now() < give_up {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(storage.stats().saved > before);

    let beside = BlockPos::new(1, -61, 0);
    stand(
        &mut h,
        &mut model,
        &[
            (PlayerAction::START_BREAK, beside),
            (PlayerAction::PREDICT_DESTROY_BLOCK, beside),
        ],
    )?;
    assert_eq!(h.game.dirty_chunks(), 1);
    h.game.save_all();
    h.wait(TICK)?;
    assert_eq!(
        h.game.dirty_chunks(),
        0,
        "save-all did not snapshot the chunk"
    );
    drop(h);
    let stats = storage.close();
    assert_eq!(stats.failed, 0);
    Ok(())
}

fn click_block(clicked: BlockPos, face: u8, held_network_id: i16, position: Vec3) -> ClientPacket {
    InventoryTransaction {
        legacy_request_id: 0,
        legacy_set_item_slots: None,
        actions: Vec::new(),
        data: TransactionData::UseItem(Box::new(UseItemTransaction {
            legacy_request_id: 0,
            legacy_set_item_slots: None,
            actions: Vec::new(),
            action_type: UseItemAction::ClickBlock,
            trigger_type: TriggerType::PlayerInput,
            block_position: WireBlockPos {
                x: clicked.x,
                y: clicked.y,
                z: clicked.z,
            },
            block_face: face,
            hotbar_slot: 0,
            hand: 0,
            held_item: ItemInstance {
                network_id: held_network_id,
                count: 1,
                ..ItemInstance::default()
            },
            position,
            clicked_position: Vec3 {
                x: 0.5,
                y: 1.0,
                z: 0.5,
            },
            block_runtime_id: 0,
            client_prediction: PredictedResult::Success,
            client_cooldown_state: 0,
        })),
    }
    .into()
}

const FACE_UP: u8 = 1;

fn place_on(h: &mut Harness, model: &ClientModel, ground: BlockPos, item: i16) -> TestResult {
    h.send(&[click_block(
        ground,
        FACE_UP,
        item,
        model.body.network_position(),
    )])?;
    h.wait(TICK)
}

fn place_sounds(h: &Harness) -> usize {
    h.count(|p| matches!(p, ServerPacket::LevelSoundEvent(e) if e.sound == sound_event::PLACE))
}

fn held_count(h: &Harness) -> Option<u16> {
    slot_updates(h, 0, 0).last().map(|i| i.count)
}

#[test]
fn placed_stone_costs_one_item_and_stays_after_a_restart() -> TestResult {
    let dir =
        TempWorld(std::env::temp_dir().join(format!("lesslands-e2e-place-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    let east = BlockPos::new(1, -61, 0);
    let above = BlockPos::new(1, -60, 0);

    let mut storage = None;
    let (mut h, model) = joined_with(Mode::Survival, stored_source(&dir.0, &mut storage))?;
    let first = storage.ok_or("no storage")?;
    h.game.attach_storage(first.saver(), None, h.now);
    let name = h.game.players().first().cloned().ok_or("no player")?;
    h.game.give(&name, "stone", 5)?;
    h.wait(TICK)?;
    assert_eq!(held_count(&h), Some(5));
    let stone = item_id(&h, "minecraft:stone")?;
    place_on(&mut h, &model, east, stone)?;
    assert_eq!(h.game.block_name(above), Some("minecraft:stone"));
    assert_eq!(
        block_updates(&h, above).last().copied(),
        Some(network_id(&h, "minecraft:stone")?)
    );
    assert_eq!(held_count(&h), Some(4));
    assert_eq!(place_sounds(&h), 1);
    assert_eq!(h.game.dirty_chunks(), 1);
    h.game.shutdown(h.now);
    drop(h);
    let stats = first.close();
    assert_eq!(stats.failed, 0);

    let mut storage = None;
    let (h, _) = joined_with(Mode::Survival, stored_source(&dir.0, &mut storage))?;
    let second = storage.ok_or("no storage")?;
    assert_eq!(h.game.block_name(above), Some("minecraft:stone"));
    drop(h);
    second.close();
    Ok(())
}

#[test]
fn placing_inside_oneself_or_out_of_reach_is_refused_and_rolled_back() -> TestResult {
    let (mut h, model) = joined(Mode::Survival)?;
    let name = h.game.players().first().cloned().ok_or("no player")?;
    h.game.give(&name, "stone", 5)?;
    h.wait(TICK)?;
    let stone = item_id(&h, "minecraft:stone")?;
    let air = network_id(&h, "minecraft:air")?;
    let feet = BlockPos::new(0, -60, 0);
    place_on(&mut h, &model, BELOW, stone)?;
    assert_eq!(h.game.block_name(feet), Some("minecraft:air"));
    assert_eq!(block_updates(&h, feet).last().copied(), Some(air));

    let far = BlockPos::new(10, -61, 0);
    let above_far = BlockPos::new(10, -60, 0);
    place_on(&mut h, &model, far, stone)?;
    assert_eq!(h.game.block_name(above_far), Some("minecraft:air"));
    assert_eq!(block_updates(&h, above_far).last().copied(), Some(air));

    let pickaxe_like = item_id(&h, "minecraft:dirt")?;
    let east = BlockPos::new(1, -61, 0);
    place_on(&mut h, &model, east, pickaxe_like)?;
    assert_eq!(
        h.game.block_name(BlockPos::new(1, -60, 0)),
        Some("minecraft:air")
    );

    assert_eq!(held_count(&h), Some(5));
    assert_eq!(place_sounds(&h), 0);
    assert_eq!(h.closed, None);
    Ok(())
}

fn take_stone_from_the_menu(h: &mut Harness) -> AnyResult<i16> {
    let stone = item_id(h, "minecraft:stone")?;
    let creative_id = h
        .received
        .iter()
        .find_map(|p| match p {
            ServerPacket::CreativeContent(c) => c
                .items
                .iter()
                .find(|i| i.item.network_id == i32::from(stone))
                .map(|i| i.creative_network_id),
            _ => None,
        })
        .ok_or("stone is not in the creative menu")?;
    h.send(&[ItemStackRequest {
        requests: vec![StackRequest {
            request_id: -1,
            actions: vec![
                StackAction::CraftCreative {
                    creative_item_network_id: creative_id,
                    crafts: 1,
                },
                StackAction::Take {
                    count: 64,
                    source: SlotRef {
                        container: FullContainerName::of(container::CREATED_OUTPUT),
                        slot: 50,
                        stack_network_id: -1,
                    },
                    destination: SlotRef {
                        container: FullContainerName::of(container::HOTBAR),
                        slot: 0,
                        stack_network_id: 0,
                    },
                },
            ],
            filter_strings: Vec::new(),
            filter_cause: 0,
        }],
    }
    .into()])?;
    h.wait(TICK)?;
    assert_eq!(
        responses(h).last().map(|r| r.status),
        Some(status::OK),
        "{:?}",
        responses(h)
    );
    Ok(stone)
}

#[test]
fn creative_players_take_blocks_from_the_menu_and_place_them_for_free() -> TestResult {
    let (mut h, model) = joined(Mode::Creative)?;
    let stone = take_stone_from_the_menu(&mut h)?;
    let updates_before = slot_updates(&h, 0, 0).len();
    for x in 1..=3 {
        place_on(&mut h, &model, BlockPos::new(x, -61, 0), stone)?;
        assert_eq!(
            h.game.block_name(BlockPos::new(x, -60, 0)),
            Some("minecraft:stone")
        );
    }
    assert_eq!(slot_updates(&h, 0, 0).len(), updates_before);
    assert_eq!(place_sounds(&h), 3);
    Ok(())
}

impl ClientModel {
    fn sprint(&mut self, yaw: f32, start: bool) -> PlayerAuthInput {
        let controls = Controls {
            raw_move: Vec2 { x: 0.0, y: 1.0 },
            yaw,
            sprint_start: start,
            ..Controls::default()
        };
        let world = WorldView::new(&self.region, &self.solids);
        step(&mut self.body, &controls, &world);
        self.tick += 1;
        let mut input = self.input(&controls);
        if start {
            input.input_flags.insert(InputFlag::StartSprinting);
        }
        if self.body.sprinting {
            input.input_flags.insert(InputFlag::Sprinting);
        }
        if self.body.horizontal_collision {
            input.input_flags.insert(InputFlag::HorizontalCollision);
        }
        input
    }
}

#[test]
fn sprinting_into_a_block_placed_on_the_way_needs_no_correction() -> TestResult {
    sprint_and_place(false)
}

#[test]
fn a_block_placed_through_the_auth_input_is_there_before_the_movement() -> TestResult {
    sprint_and_place(true)
}

fn sprint_and_place(through_input: bool) -> TestResult {
    let (mut h, mut model) = joined(Mode::Survival)?;
    let name = h.game.players().first().cloned().ok_or("no player")?;
    h.game.give(&name, "stone", 64)?;
    h.wait(TICK)?;
    let stone = item_id(&h, "minecraft:stone")?;
    let (states, _) = flat_world()?;
    let block = states
        .default_state("minecraft:stone")
        .ok_or("no stone state")?;
    for n in 0..6 {
        let input = model.sprint(90.0, n == 0);
        h.send(&[input.into()])?;
        h.wait(TICK)?;
    }
    assert!(model.body.sprinting);
    let ahead = model.body.network_position().x.floor() as i32 - 2;
    let ground = BlockPos::new(ahead, -61, 0);
    let wall = BlockPos::new(ahead, -60, 0);
    let position = model.body.network_position();
    model.region.set_block(wall, block)?;
    let mut input = model.sprint(90.0, false);
    let click = click_block(ground, FACE_UP, stone, position);
    if through_input {
        let ClientPacket::InventoryTransaction(t) = click else {
            return Err("not a transaction".into());
        };
        let TransactionData::UseItem(item) = t.data else {
            return Err("not a use item transaction".into());
        };
        input.input_flags.insert(InputFlag::PerformItemInteraction);
        input.item_interaction = Some(item);
        h.send(&[input.into()])?;
    } else {
        h.send(&[click, input.into()])?;
    }
    h.wait(TICK)?;
    assert_eq!(h.game.block_name(wall), Some("minecraft:stone"));
    for _ in 0..20 {
        let input = model.sprint(90.0, false);
        h.send(&[input.into()])?;
        h.wait(TICK)?;
    }
    assert!(model.body.network_position().x >= wall.x as f32 + 1.0 + 0.29);
    assert!(model.body.horizontal_collision || model.body.velocity.x.abs() < 1e-3);
    assert_eq!(corrections(&h), 0);
    let session = h.session()?;
    let feet = h.game.player_feet(session).ok_or("no player")?;
    assert!((feet.x - model.body.network_position().x).abs() < 1e-3);
    Ok(())
}

#[test]
fn a_placement_flood_is_rate_limited_then_kicked_within_the_tick_budget() -> TestResult {
    let (mut h, model) = joined(Mode::Creative)?;
    let stone = take_stone_from_the_menu(&mut h)?;
    let position = model.body.network_position();
    let mut sent = 0;
    for round in 0..40 {
        if h.closed.is_some() {
            break;
        }
        let clicks: Vec<ClientPacket> = (0..200)
            .map(|n| {
                let x = (round * 200 + n) % 13 - 6;
                let y = -61 + (round * 200 + n) / 13 % 10;
                let face = if n % 10 == 0 { 9 } else { FACE_UP };
                click_block(BlockPos::new(x, y, 3), face, stone, position)
            })
            .collect();
        sent += clicks.len();
        h.send(&clicks)?;
        h.wait(TICK)?;
    }
    h.run_until(|h| h.closed.is_some(), 4000)?;
    let placed = (-6..=6)
        .flat_map(|x| (-60..-50).map(move |y| BlockPos::new(x, y, 3)))
        .filter(|&pos| h.game.block_name(pos) == Some("minecraft:stone"))
        .count();
    assert!(sent >= 1000, "{sent}");
    assert!((10..=80).contains(&placed), "{placed} placed");
    assert!(h.closed.is_some());
    assert!(h.max_tick < Duration::from_millis(35), "{:?}", h.max_tick);
    Ok(())
}

fn recipe_id(h: &Harness, output: &str, count: u16, input: &str) -> AnyResult<u32> {
    use lesslands_proto::packets::crafting::RecipeDescriptor;
    let out = i32::from(item_id(h, output)?);
    let named = |d: &RecipeDescriptor| match d {
        RecipeDescriptor::Default { name, .. } => name == input,
        RecipeDescriptor::ItemTag { tag } => tag == input,
        _ => false,
    };
    h.received
        .iter()
        .find_map(|p| match p {
            ServerPacket::CraftingData(c) => c
                .shaped
                .iter()
                .map(|r| (&r.output, &r.input, r.network_id))
                .chain(
                    c.shapeless
                        .iter()
                        .map(|r| (&r.output, &r.input, r.network_id)),
                )
                .find(|(o, i, _)| {
                    o.first()
                        .is_some_and(|o| o.network_id == out && o.count == count)
                        && i.iter().any(|x| named(&x.descriptor))
                })
                .map(|(_, _, id)| id),
            _ => None,
        })
        .ok_or_else(|| format!("no recipe for {output}").into())
}

fn slot_ref(container_id: u8, slot: u8, stack_network_id: i32) -> SlotRef {
    SlotRef {
        container: FullContainerName::of(container_id),
        slot,
        stack_network_id,
    }
}

fn created_output(request_id: i32) -> SlotRef {
    slot_ref(container::CREATED_OUTPUT, 50, request_id)
}

fn hotbar_id(h: &Harness, slot: u8) -> i32 {
    slot_updates(h, 0, u32::from(slot))
        .last()
        .and_then(|i| i.stack_network_id)
        .unwrap_or(0)
}

fn request(
    h: &mut Harness,
    request_id: i32,
    actions: Vec<StackAction>,
) -> AnyResult<StackResponse> {
    h.send(&[ItemStackRequest {
        requests: vec![StackRequest {
            request_id,
            actions,
            filter_strings: Vec::new(),
            filter_cause: 0,
        }],
    }
    .into()])?;
    h.wait(TICK)?;
    responses(h)
        .into_iter()
        .rev()
        .find(|r| r.request_id == request_id)
        .ok_or_else(|| "no response".into())
}

fn response_count(r: &StackResponse, container_id: u8, slot: u8) -> Option<u8> {
    r.containers
        .as_ref()?
        .iter()
        .filter(|c| c.container.container_id == container_id)
        .flat_map(|c| c.slots.iter())
        .filter(|s| s.slot == slot)
        .map(|s| s.count)
        .next_back()
}

fn opened(h: &Harness) -> Vec<(u8, u8, WireBlockPos)> {
    h.received
        .iter()
        .filter_map(|p| match p {
            ServerPacket::ContainerOpen(o) => Some((o.window_id, o.container_type, o.position)),
            _ => None,
        })
        .collect()
}

fn open_block(h: &mut Harness, model: &ClientModel, pos: BlockPos) -> AnyResult<u8> {
    h.send(&[click_block(pos, FACE_UP, 0, model.body.network_position())])?;
    h.wait(TICK)?;
    let (window, _, at) = opened(h).last().copied().ok_or("nothing opened")?;
    assert_eq!((at.x, at.y, at.z), (pos.x, pos.y, pos.z));
    Ok(window)
}

fn craft_into(
    h: &mut Harness,
    request_id: i32,
    recipe: u32,
    crafts: u8,
    consumed: &[(u8, i32)],
    out: (u8, u8),
) -> AnyResult<StackResponse> {
    let mut actions = vec![
        StackAction::CraftRecipe {
            recipe_network_id: recipe,
            crafts,
        },
        StackAction::CraftResultsDeprecated {
            results: Vec::new(),
            times: crafts,
        },
    ];
    for (slot, id) in consumed {
        actions.push(StackAction::Consume {
            count: crafts,
            source: slot_ref(container::CRAFTING_INPUT, *slot, *id),
        });
    }
    actions.push(StackAction::Place {
        count: out.1,
        source: created_output(request_id),
        destination: slot_ref(container::HOTBAR, out.0, 0),
    });
    request(h, request_id, actions)
}

#[test]
fn logs_become_planks_sticks_a_table_and_a_wooden_pickaxe_crafted_on_it() -> TestResult {
    let (mut h, model) = joined(Mode::Survival)?;
    let name = h.game.players().first().cloned().ok_or("no player")?;
    let crafting_data = h.count(
        |p| matches!(p, ServerPacket::CraftingData(c) if c.shaped.len() > 1000 && c.clear_recipes),
    );
    assert_eq!(crafting_data, 1);
    h.game.give(&name, "oak_log", 3)?;
    h.wait(TICK)?;
    let log = hotbar_id(&h, 0);
    let planks = recipe_id(&h, "minecraft:oak_planks", 4, "minecraft:oak_log")?;
    let sticks = recipe_id(&h, "minecraft:stick", 4, "minecraft:planks")?;
    let table = recipe_id(&h, "minecraft:crafting_table", 1, "minecraft:planks")?;
    let pickaxe = recipe_id(&h, "minecraft:wooden_pickaxe", 1, "minecraft:planks")?;

    let r = request(
        &mut h,
        -1,
        vec![StackAction::Place {
            count: 3,
            source: slot_ref(container::HOTBAR, 0, log),
            destination: slot_ref(container::CRAFTING_INPUT, 28, 0),
        }],
    )?;
    assert_eq!(r.status, status::OK);
    let r = craft_into(&mut h, -3, planks, 3, &[(28, -1)], (1, 12))?;
    assert_eq!(r.status, status::OK, "{r:?}");
    assert_eq!(response_count(&r, container::HOTBAR, 1), Some(12));
    assert_eq!(response_count(&r, container::CRAFTING_INPUT, 28), Some(0));

    let before = responses(&h).len();
    let refused = craft_into(&mut h, -5, planks, 1, &[(28, -1)], (2, 4))?;
    assert_eq!(refused.status, status::ERROR);
    assert_eq!(responses(&h).len(), before + 1);

    let r = request(
        &mut h,
        -7,
        vec![
            StackAction::Place {
                count: 1,
                source: slot_ref(container::HOTBAR, 1, -3),
                destination: slot_ref(container::CRAFTING_INPUT, 28, 0),
            },
            StackAction::Place {
                count: 1,
                source: slot_ref(container::HOTBAR, 1, -7),
                destination: slot_ref(container::CRAFTING_INPUT, 30, 0),
            },
        ],
    )?;
    assert_eq!(r.status, status::OK, "{r:?}");
    let r = craft_into(&mut h, -9, sticks, 1, &[(28, -7), (30, -7)], (2, 4))?;
    assert_eq!(r.status, status::OK, "{r:?}");
    assert_eq!(response_count(&r, container::HOTBAR, 2), Some(4));

    let actions = (28..32)
        .map(|slot| StackAction::Place {
            count: 1,
            source: slot_ref(container::HOTBAR, 1, if slot == 28 { -7 } else { -11 }),
            destination: slot_ref(container::CRAFTING_INPUT, slot, 0),
        })
        .collect();
    let r = request(&mut h, -11, actions)?;
    assert_eq!(r.status, status::OK, "{r:?}");
    assert_eq!(response_count(&r, container::HOTBAR, 1), Some(6));
    let r = craft_into(
        &mut h,
        -15,
        table,
        1,
        &[(28, -11), (29, -11), (30, -11), (31, -11)],
        (0, 1),
    )?;
    assert_eq!(r.status, status::OK, "{r:?}");
    assert_eq!(response_count(&r, container::HOTBAR, 0), Some(1));

    let ground = BlockPos::new(-1, -61, 0);
    let at = BlockPos::new(-1, -60, 0);
    let table_item = item_id(&h, "minecraft:crafting_table")?;
    place_on(&mut h, &model, ground, table_item)?;
    assert_eq!(h.game.block_name(at), Some("minecraft:crafting_table"));
    open_block(&mut h, &model, at)?;
    assert_eq!(opened(&h).last().map(|o| o.1), Some(1));

    let mut actions = Vec::new();
    let mut source = -11;
    for slot in [32, 33, 34] {
        actions.push(StackAction::Place {
            count: 1,
            source: slot_ref(container::HOTBAR, 1, source),
            destination: slot_ref(container::CRAFTING_INPUT, slot, 0),
        });
        source = -17;
    }
    let sticks_id = -9;
    actions.push(StackAction::Place {
        count: 1,
        source: slot_ref(container::HOTBAR, 2, sticks_id),
        destination: slot_ref(container::CRAFTING_INPUT, 36, 0),
    });
    actions.push(StackAction::Place {
        count: 1,
        source: slot_ref(container::HOTBAR, 2, -17),
        destination: slot_ref(container::CRAFTING_INPUT, 39, 0),
    });
    let r = request(&mut h, -17, actions)?;
    assert_eq!(r.status, status::OK, "{r:?}");
    assert_eq!(response_count(&r, container::HOTBAR, 1), Some(3));
    assert_eq!(response_count(&r, container::HOTBAR, 2), Some(2));
    let r = craft_into(
        &mut h,
        -19,
        pickaxe,
        1,
        &[(32, -17), (33, -17), (34, -17), (36, -17), (39, -17)],
        (4, 1),
    )?;
    assert_eq!(r.status, status::OK, "{r:?}");
    assert_eq!(response_count(&r, container::HOTBAR, 4), Some(1));
    for slot in [32, 33, 34, 36, 39] {
        assert_eq!(response_count(&r, container::CRAFTING_INPUT, slot), Some(0));
    }
    h.send(&[drop_request(-21, 4, 1, -19)])?;
    h.wait(TICK)?;
    let pickaxe_item = item_id(&h, "minecraft:wooden_pickaxe")?;
    assert!(
        item_adds(&h)
            .iter()
            .any(|a| a.item.network_id == pickaxe_item)
    );
    Ok(())
}

fn click_air(held_network_id: i16, position: Vec3) -> ClientPacket {
    InventoryTransaction {
        legacy_request_id: 0,
        legacy_set_item_slots: None,
        actions: Vec::new(),
        data: TransactionData::UseItem(Box::new(UseItemTransaction {
            legacy_request_id: 0,
            legacy_set_item_slots: None,
            actions: Vec::new(),
            action_type: UseItemAction::ClickAir,
            trigger_type: TriggerType::PlayerInput,
            block_position: WireBlockPos { x: 0, y: 0, z: 0 },
            block_face: 255,
            hotbar_slot: 0,
            hand: 0,
            held_item: ItemInstance {
                network_id: held_network_id,
                count: 1,
                ..ItemInstance::default()
            },
            position,
            clicked_position: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            block_runtime_id: 0,
            client_prediction: PredictedResult::Success,
            client_cooldown_state: 0,
        })),
    }
    .into()
}

fn food(h: &Harness) -> AnyResult<u8> {
    let session = h.session()?;
    Ok(h.game.player_stats(session).ok_or("no stats")?.food)
}

#[test]
fn eating_bread_takes_its_time_and_restores_hunger() -> TestResult {
    let (mut h, model) = joined(Mode::Survival)?;
    let name = h.game.players().first().cloned().ok_or("no player")?;
    h.game.give(&name, "bread", 3)?;
    h.wait(TICK)?;
    let bread = item_id(&h, "minecraft:bread")?;
    let eye = model.body.network_position();
    assert_eq!(food(&h)?, 20);
    for _ in 0..2 {
        h.send(&[click_air(bread, eye)])?;
        h.wait(Duration::from_secs(2))?;
    }
    assert_eq!(slot_updates(&h, 0, 0).last().map(|i| i.count), Some(3));

    let session = h.session()?;
    for _ in 0..2 {
        h.game.exhaust_player(session, 30.0);
    }
    let hungry = food(&h)?;
    assert!(hungry <= 15, "{hungry}");
    h.send(&[click_air(bread, eye)])?;
    h.wait(Duration::from_millis(500))?;
    h.send(&[click_air(bread, eye)])?;
    h.wait(TICK)?;
    assert_eq!(food(&h)?, hungry, "eaten too soon");
    h.wait(Duration::from_millis(1200))?;
    h.send(&[click_air(bread, eye)])?;
    h.wait(TICK)?;
    assert_eq!(food(&h)?, hungry + 5);
    assert_eq!(slot_updates(&h, 0, 0).last().map(|i| i.count), Some(2));
    let attributes = h.count(|p| {
        matches!(p, ServerPacket::UpdateAttributes(u) if u.attributes.iter().any(|a| a.name == "minecraft:player.hunger" && a.value == f32::from(hungry + 5)))
    });
    assert!(attributes >= 1);
    Ok(())
}

fn furnace_slot(h: &Harness, window: u8, slot: u32) -> Option<ItemInstance> {
    h.received.iter().rev().find_map(|p| match p {
        ServerPacket::InventorySlot(s) if s.window_id == u32::from(window) && s.slot == slot => {
            Some(s.new_item.clone())
        }
        ServerPacket::InventoryContent(c) if c.window_id == u32::from(window) => {
            c.content.get(usize::try_from(slot).ok()?).cloned()
        }
        _ => None,
    })
}

fn place_furnace(h: &mut Harness, model: &ClientModel, name: &str) -> AnyResult<BlockPos> {
    h.game.give(name, "furnace", 1)?;
    h.wait(TICK)?;
    let furnace = item_id(h, "minecraft:furnace")?;
    place_on(h, model, BlockPos::new(1, -61, 0), furnace)?;
    let at = BlockPos::new(1, -60, 0);
    assert_eq!(h.game.block_name(at), Some("minecraft:furnace"));
    Ok(at)
}

fn fill_furnace(
    h: &mut Harness,
    name: &str,
    raw_iron: u32,
    first_slot: u8,
) -> AnyResult<StackResponse> {
    use lesslands_proto::packets::crafting::furnace_container;
    h.game.give(name, "raw_iron", raw_iron)?;
    h.game.give(name, "coal", 1)?;
    h.wait(TICK)?;
    let iron = hotbar_id(h, first_slot);
    let coal = hotbar_id(h, first_slot + 1);
    request(
        h,
        -31,
        vec![
            StackAction::Place {
                count: u8::try_from(raw_iron)?,
                source: slot_ref(container::HOTBAR, first_slot, iron),
                destination: slot_ref(furnace_container::INGREDIENT, 0, 0),
            },
            StackAction::Place {
                count: 1,
                source: slot_ref(container::HOTBAR, first_slot + 1, coal),
                destination: slot_ref(furnace_container::FUEL, 1, 0),
            },
        ],
    )
}

#[test]
fn raw_iron_smelts_with_coal_and_the_ingots_are_taken_out() -> TestResult {
    use lesslands_proto::packets::crafting::furnace_container;
    let (mut h, model) = joined(Mode::Survival)?;
    let name = h.game.players().first().cloned().ok_or("no player")?;
    let at = place_furnace(&mut h, &model, &name)?;
    let window = open_block(&mut h, &model, at)?;
    assert_eq!(opened(&h).last().map(|o| o.1), Some(2));
    let r = fill_furnace(&mut h, &name, 2, 0)?;
    assert_eq!(r.status, status::OK, "{r:?}");
    h.wait(TICK * 2)?;
    assert_eq!(h.game.block_name(at), Some("minecraft:lit_furnace"));
    let data = h.count(|p| matches!(p, ServerPacket::ContainerSetData(d) if d.window_id == window && d.key == 2 && d.value == 1600));
    assert_eq!(data, 1);
    h.wait(TICK * 410)?;
    let ingot = item_id(&h, "minecraft:iron_ingot")?;
    let out = furnace_slot(&h, window, 2).ok_or("no output")?;
    assert_eq!((out.network_id, out.count), (ingot, 2));
    assert_eq!(furnace_slot(&h, window, 0).map(|i| i.count), Some(0));
    assert_eq!(furnace_slot(&h, window, 1).map(|i| i.count), Some(0));
    let cook = h
        .received
        .iter()
        .filter_map(|p| match p {
            ServerPacket::ContainerSetData(d) if d.window_id == window && d.key == 0 => {
                Some(d.value)
            }
            _ => None,
        })
        .max();
    assert_eq!(cook, Some(199));
    let r = request(
        &mut h,
        -33,
        vec![StackAction::Take {
            count: 2,
            source: slot_ref(
                furnace_container::RESULT,
                2,
                out.stack_network_id.unwrap_or(0),
            ),
            destination: slot_ref(container::HOTBAR, 5, 0),
        }],
    )?;
    assert_eq!(r.status, status::OK, "{r:?}");
    assert_eq!(response_count(&r, container::HOTBAR, 5), Some(2));
    assert_eq!(response_count(&r, furnace_container::RESULT, 2), Some(0));
    let r = request(
        &mut h,
        -35,
        vec![StackAction::Place {
            count: 1,
            source: slot_ref(container::HOTBAR, 5, -33),
            destination: slot_ref(furnace_container::RESULT, 2, 0),
        }],
    )?;
    assert_eq!(r.status, status::ERROR);
    h.send(&[lesslands_proto::packets::inventory::ContainerClose {
        window_id: window,
        container_type: 2,
        server_side: false,
    }
    .into()])?;
    h.wait(TICK)?;
    let r = request(
        &mut h,
        -37,
        vec![StackAction::Take {
            count: 1,
            source: slot_ref(container::HOTBAR, 5, -33),
            destination: slot_ref(furnace_container::INGREDIENT, 0, 0),
        }],
    )?;
    assert_eq!(r.status, status::ERROR);
    Ok(())
}

#[test]
fn a_smelting_furnace_survives_a_restart() -> TestResult {
    let dir = TempWorld(
        std::env::temp_dir().join(format!("lesslands-e2e-furnace-{}", std::process::id())),
    );
    let _ = std::fs::remove_dir_all(&dir.0);
    let mut storage = None;
    let (mut h, model) = joined_with(Mode::Survival, stored_source(&dir.0, &mut storage))?;
    let first = storage.ok_or("no storage")?;
    h.game.attach_storage(first.saver(), None, h.now);
    let name = h.game.players().first().cloned().ok_or("no player")?;
    let at = place_furnace(&mut h, &model, &name)?;
    open_block(&mut h, &model, at)?;
    let r = fill_furnace(&mut h, &name, 5, 0)?;
    assert_eq!(r.status, status::OK, "{r:?}");
    h.wait(TICK * 250)?;
    assert_eq!(h.game.block_name(at), Some("minecraft:lit_furnace"));
    h.game.shutdown(h.now);
    drop(h);
    let stats = first.close();
    assert_eq!(stats.failed, 0);

    let mut storage = None;
    let (mut h, model) = joined_with(Mode::Survival, stored_source(&dir.0, &mut storage))?;
    let second = storage.ok_or("no storage")?;
    assert_eq!(h.game.block_name(at), Some("minecraft:lit_furnace"));
    let window = open_block(&mut h, &model, at)?;
    let ingot = item_id(&h, "minecraft:iron_ingot")?;
    let raw = item_id(&h, "minecraft:raw_iron")?;
    let input = furnace_slot(&h, window, 0).ok_or("no input")?;
    let output = furnace_slot(&h, window, 2).ok_or("no output")?;
    assert_eq!(input.network_id, raw);
    assert_eq!(output.network_id, ingot);
    assert!(output.count >= 1);
    assert_eq!(input.count + output.count, 5);
    let lit = h.count(|p| matches!(p, ServerPacket::ContainerSetData(d) if d.window_id == window && d.key == 2 && d.value == 1600));
    assert_eq!(lit, 1);
    drop(h);
    second.close();
    Ok(())
}

#[test]
fn breaking_a_furnace_drops_what_it_holds() -> TestResult {
    let (mut h, mut model) = joined(Mode::Creative)?;
    let name = h.game.players().first().cloned().ok_or("no player")?;
    let at = place_furnace(&mut h, &model, &name)?;
    open_block(&mut h, &model, at)?;
    let r = fill_furnace(&mut h, &name, 3, 1)?;
    assert_eq!(r.status, status::OK, "{r:?}");
    h.wait(TICK * 5)?;
    let before = item_adds(&h).len();
    stand(
        &mut h,
        &mut model,
        &[
            (PlayerAction::START_BREAK, at),
            (PlayerAction::PREDICT_DESTROY_BLOCK, at),
        ],
    )?;
    h.wait(TICK * 2)?;
    assert_eq!(h.game.block_name(at), Some("minecraft:air"));
    let raw = item_id(&h, "minecraft:raw_iron")?;
    let adds = item_adds(&h);
    let dropped: u16 = adds
        .iter()
        .skip(before)
        .filter(|a| a.item.network_id == raw)
        .map(|a| a.item.count)
        .sum();
    assert_eq!(dropped, 3);
    let closed = h.count(|p| matches!(p, ServerPacket::ContainerClose(c) if c.server_side));
    assert_eq!(closed, 1);
    Ok(())
}

fn creative_id(h: &Harness, name: &str) -> AnyResult<u32> {
    let item = item_id(h, name)?;
    h.received
        .iter()
        .find_map(|p| match p {
            ServerPacket::CreativeContent(c) => c
                .items
                .iter()
                .find(|i| i.item.network_id == i32::from(item))
                .map(|i| i.creative_network_id),
            _ => None,
        })
        .ok_or_else(|| format!("{name} is not in the creative menu").into())
}

fn craft_cycle(request_id: i32, log: u32, planks: u32, hostile: Option<u32>) -> StackRequest {
    let mut actions = vec![
        StackAction::CraftCreative {
            creative_item_network_id: log,
            crafts: 1,
        },
        StackAction::Place {
            count: 1,
            source: created_output(request_id),
            destination: slot_ref(container::CRAFTING_INPUT, 28, 0),
        },
        StackAction::CraftRecipe {
            recipe_network_id: planks,
            crafts: 1,
        },
        StackAction::Consume {
            count: 1,
            source: slot_ref(container::CRAFTING_INPUT, 28, request_id),
        },
        StackAction::Destroy {
            count: 4,
            source: created_output(request_id),
        },
    ];
    match hostile.map(|n| n % 4) {
        Some(0) => actions.push(StackAction::CraftRecipe {
            recipe_network_id: u32::MAX,
            crafts: 1,
        }),
        Some(1) => actions.insert(
            2,
            StackAction::Consume {
                count: 1,
                source: slot_ref(container::CRAFTING_INPUT, 28, request_id),
            },
        ),
        Some(2) => actions.push(StackAction::Create { results_slot: 9 }),
        Some(_) => actions.push(StackAction::CraftRecipe {
            recipe_network_id: planks,
            crafts: 0,
        }),
        None => {}
    }
    StackRequest {
        request_id,
        actions,
        filter_strings: Vec::new(),
        filter_cause: 0,
    }
}

#[test]
fn a_craft_request_flood_stays_within_the_tick_budget_and_hostile_crafts_are_kicked() -> TestResult
{
    let (mut h, _) = joined(Mode::Creative)?;
    h.max_busy = Duration::ZERO;
    let log = creative_id(&h, "minecraft:oak_log")?;
    let planks = recipe_id(&h, "minecraft:oak_planks", 4, "minecraft:oak_log")?;
    let mut next = -1;
    let mut sent = 0;
    for _ in 0..60 {
        let packets: Vec<ClientPacket> = (0..5)
            .map(|_| {
                ItemStackRequest {
                    requests: (0..16)
                        .map(|_| {
                            next -= 2;
                            craft_cycle(next, log, planks, None)
                        })
                        .collect(),
                }
                .into()
            })
            .collect();
        sent += 80;
        h.send(&packets)?;
        h.wait(TICK)?;
    }
    let all = responses(&h);
    let ok = all.iter().filter(|r| r.status == status::OK).count();
    assert_eq!(
        ok,
        sent,
        "{:?}",
        all.iter().find(|r| r.status != status::OK)
    );
    assert!(h.closed.is_none());
    assert!(
        h.max_busy < Duration::from_millis(35),
        "{:?} for 80 crafts per tick",
        h.max_busy
    );
    let mut round = 0u32;
    while h.closed.is_none() && round < 200 {
        let requests = (0..16)
            .map(|k| {
                next -= 2;
                craft_cycle(next, log, planks, (k == 0).then_some(round))
            })
            .collect();
        h.send(&[ItemStackRequest { requests }.into()])?;
        h.wait(TICK)?;
        round += 1;
    }
    h.run_until(|h| h.closed.is_some(), 4000)?;
    assert!(round < 50, "{round} rounds before the kick");
    assert!(h.max_busy < Duration::from_millis(35), "{:?}", h.max_busy);
    Ok(())
}

fn place_named(
    h: &mut Harness,
    model: &ClientModel,
    name: &str,
    item: &str,
    ground: BlockPos,
) -> AnyResult<BlockPos> {
    h.game.give(name, item, 1)?;
    h.wait(TICK)?;
    let id = item_id(h, &format!("minecraft:{item}"))?;
    place_on(h, model, ground, id)?;
    let at = BlockPos::new(ground.x, ground.y + 1, ground.z);
    assert_eq!(
        h.game.block_name(at),
        Some(format!("minecraft:{item}").as_str())
    );
    Ok(at)
}

fn container_content(h: &Harness, window: u8) -> Option<Vec<ItemInstance>> {
    h.received.iter().rev().find_map(|p| match p {
        ServerPacket::InventoryContent(c) if c.window_id == u32::from(window) => {
            Some(c.content.clone())
        }
        _ => None,
    })
}

fn lid_events(h: &Harness, pos: BlockPos, open: i32) -> usize {
    use lesslands_proto::packets::block::block_event;
    h.count(|p| {
        matches!(p, ServerPacket::BlockEvent(e)
            if (e.position.x, e.position.y, e.position.z) == (pos.x, pos.y, pos.z)
                && e.event_type == block_event::CHANGE_CHEST_STATE
                && e.event_data == open)
    })
}

fn chest_pair(h: &Harness, pos: BlockPos) -> Option<Option<(i32, i32)>> {
    use lesslands_world::nbt::{self, Encoding, Tag};
    h.received.iter().rev().find_map(|p| match p {
        ServerPacket::BlockActorData(d)
            if (d.position.x, d.position.y, d.position.z) == (pos.x, pos.y, pos.z) =>
        {
            let (_, tag) = nbt::read(&d.nbt, Encoding::NetworkLittleEndian).ok()?;
            let Tag::Compound(fields) = tag else {
                return None;
            };
            let int = |key: &str| {
                fields.iter().find_map(|(k, v)| match v {
                    Tag::Int(i) if &**k == key => Some(*i),
                    _ => None,
                })
            };
            Some(int("pairx").zip(int("pairz")))
        }
        _ => None,
    })
}

fn close_window(h: &mut Harness, window_id: u8) -> TestResult {
    h.send(&[lesslands_proto::packets::inventory::ContainerClose {
        window_id,
        container_type: 0,
        server_side: false,
    }
    .into()])?;
    h.wait(TICK)
}

#[test]
fn a_chest_keeps_its_items_across_a_restart() -> TestResult {
    let dir =
        TempWorld(std::env::temp_dir().join(format!("lesslands-e2e-chest-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    let mut storage = None;
    let (mut h, model) = joined_with(Mode::Survival, stored_source(&dir.0, &mut storage))?;
    let first = storage.ok_or("no storage")?;
    h.game.attach_storage(first.saver(), None, h.now);
    let name = h.game.players().first().cloned().ok_or("no player")?;
    let at = place_named(&mut h, &model, &name, "chest", BlockPos::new(1, -61, 0))?;
    h.game.give(&name, "stone", 10)?;
    h.wait(TICK)?;
    let window = open_block(&mut h, &model, at)?;
    assert_eq!(opened(&h).last().map(|o| o.1), Some(0));
    assert_eq!(container_content(&h, window).map(|c| c.len()), Some(27));
    assert_eq!(lid_events(&h, at, 1), 1);
    assert_eq!(
        h.count(
            |p| matches!(p, ServerPacket::LevelSoundEvent(e) if e.sound == sound_event::CHEST_OPEN)
        ),
        1
    );
    let stone = hotbar_id(&h, 0);
    let r = request(
        &mut h,
        -41,
        vec![StackAction::Place {
            count: 10,
            source: slot_ref(container::HOTBAR, 0, stone),
            destination: slot_ref(container::LEVEL_ENTITY, 5, 0),
        }],
    )?;
    assert_eq!(r.status, status::OK, "{r:?}");
    assert_eq!(response_count(&r, container::LEVEL_ENTITY, 5), Some(10));
    close_window(&mut h, window)?;
    assert_eq!(lid_events(&h, at, 0), 1);
    assert_eq!(h.game.open_chests(), 0);
    h.game.shutdown(h.now);
    drop(h);
    let stats = first.close();
    assert_eq!(stats.failed, 0);

    let mut storage = None;
    let (mut h, model) = joined_with(Mode::Survival, stored_source(&dir.0, &mut storage))?;
    let second = storage.ok_or("no storage")?;
    assert_eq!(h.game.block_name(at), Some("minecraft:chest"));
    let window = open_block(&mut h, &model, at)?;
    let stone = item_id(&h, "minecraft:stone")?;
    let content = container_content(&h, window).ok_or("no content")?;
    assert_eq!(content.len(), 27);
    let held: Vec<(usize, i16, u16)> = content
        .iter()
        .enumerate()
        .filter(|(_, i)| i.count > 0)
        .map(|(n, i)| (n, i.network_id, i.count))
        .collect();
    assert_eq!(held, vec![(5, stone, 10)]);
    drop(h);
    second.close();
    Ok(())
}

#[test]
fn two_chests_side_by_side_open_as_one_and_drop_their_items_when_broken() -> TestResult {
    let (mut h, mut model) = joined(Mode::Creative)?;
    let name = h.game.players().first().cloned().ok_or("no player")?;
    let west = place_named(&mut h, &model, &name, "chest", BlockPos::new(1, -61, 0))?;
    let east = place_named(&mut h, &model, &name, "chest", BlockPos::new(2, -61, 0))?;
    assert_eq!(chest_pair(&h, west), Some(Some((east.x, east.z))));
    assert_eq!(chest_pair(&h, east), Some(Some((west.x, west.z))));
    h.game.give(&name, "stone", 4)?;
    h.wait(TICK)?;
    let stone_slot = (0u8..9)
        .rev()
        .find(|s| {
            slot_updates(&h, 0, u32::from(*s))
                .last()
                .is_some_and(|i| i.count == 4)
        })
        .ok_or("no stone in the hotbar")?;
    let window = open_block(&mut h, &model, east)?;
    assert_eq!(container_content(&h, window).map(|c| c.len()), Some(54));
    assert_eq!(lid_events(&h, west, 1), 1);
    assert_eq!(lid_events(&h, east, 1), 1);
    let stone = hotbar_id(&h, stone_slot);
    let r = request(
        &mut h,
        -51,
        vec![StackAction::Place {
            count: 4,
            source: slot_ref(container::HOTBAR, stone_slot, stone),
            destination: slot_ref(container::LEVEL_ENTITY, 50, 0),
        }],
    )?;
    assert_eq!(r.status, status::OK, "{r:?}");
    let r = request(
        &mut h,
        -53,
        vec![StackAction::Take {
            count: 1,
            source: slot_ref(container::LEVEL_ENTITY, 54, 0),
            destination: slot_ref(container::HOTBAR, 8, 0),
        }],
    )?;
    assert_eq!(r.status, status::ERROR);
    let before = item_adds(&h).len();
    for (n, at) in [west, east].into_iter().enumerate() {
        stand(
            &mut h,
            &mut model,
            &[
                (PlayerAction::START_BREAK, at),
                (PlayerAction::PREDICT_DESTROY_BLOCK, at),
            ],
        )?;
        h.wait(TICK * 2)?;
        assert_eq!(h.game.block_name(at), Some("minecraft:air"));
        if n == 0 {
            assert_eq!(chest_pair(&h, east), Some(None));
            let closed = h.count(|p| matches!(p, ServerPacket::ContainerClose(c) if c.server_side));
            assert_eq!(closed, 1);
        }
    }
    let stone = item_id(&h, "minecraft:stone")?;
    let dropped: u16 = item_adds(&h)
        .iter()
        .skip(before)
        .filter(|a| a.item.network_id == stone)
        .map(|a| a.item.count)
        .sum();
    assert_eq!(dropped, 4);
    assert_eq!(h.game.open_chests(), 0);
    Ok(())
}

#[test]
fn hostile_chest_requests_are_refused_until_the_player_is_kicked() -> TestResult {
    use lesslands_proto::packets::crafting::furnace_container;
    let (mut h, model) = joined(Mode::Survival)?;
    let name = h.game.players().first().cloned().ok_or("no player")?;
    let at = place_named(&mut h, &model, &name, "chest", BlockPos::new(1, -61, 0))?;
    h.game.give(&name, "stone", 3)?;
    h.wait(TICK)?;
    open_block(&mut h, &model, at)?;
    let stone = hotbar_id(&h, 0);
    let hostile = [
        (container::LEVEL_ENTITY, 27u8),
        (container::BARREL, 0),
        (furnace_container::RESULT, 2),
        (container::LEVEL_ENTITY, 255),
        (furnace_container::FUEL, 1),
        (container::LEVEL_ENTITY, 40),
    ];
    for (n, (container_id, slot)) in (0i32..).zip(hostile) {
        if h.closed.is_some() {
            break;
        }
        h.send(&[ItemStackRequest {
            requests: vec![StackRequest {
                request_id: -61 - 2 * n,
                actions: vec![StackAction::Place {
                    count: 1,
                    source: slot_ref(container::HOTBAR, 0, stone),
                    destination: slot_ref(container_id, slot, 0),
                }],
                filter_strings: Vec::new(),
                filter_cause: 0,
            }],
        }
        .into()])?;
        h.wait(Duration::from_millis(300))?;
    }
    h.run_until(|h| h.closed.is_some(), 2000)?;
    assert!(responses(&h).iter().all(|r| r.status == status::ERROR));
    Ok(())
}
