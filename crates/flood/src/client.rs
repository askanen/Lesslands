use std::fmt;
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use lesslands_net::nethernet::cert::DtlsIdentity;
use lesslands_net::nethernet::framing::{self, FramingLimits, Reassembler};
use lesslands_net::nethernet::sdp::{Offer, SdpLimits};
use lesslands_proto::batch::{self, BatchLimits};
use lesslands_proto::compression;
use lesslands_proto::packets::common::Vec3;
use lesslands_proto::packets::login::{DisconnectReason, PlayStatusKind};
use lesslands_proto::packets::resource_packs::PackResponse;
use lesslands_proto::packets::{
    ClientCacheStatus, ClientPacket, Login, NetworkStackLatency, PROTOCOL_VERSION,
    RequestChunkRadius, RequestNetworkSettings, ResourcePackClientResponse, ServerPacket,
    SetLocalPlayerAsInitialised,
};
use lesslands_proto::{EncodeError, Writer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::config::Fingerprint as RtcFingerprint;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, IceCreds, Input, Output, Rtc, RtcConfig};

use crate::authority::{AnyError, Authority, Player};
use crate::http::{self, Reply};
use crate::util::Rng;

pub const MAX_INCOMING: usize = 8 * 1024 * 1024;
pub const SEND_FRAME: usize = 65_536;
pub const MAX_SEND: usize = 4 * 1024 * 1024;
pub const STEP: Duration = Duration::from_millis(20);
pub const MAX_NEW_CHUNKS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    Kicked(String),
    Disconnected(String),
    Refused(String),
    Closed,
    Silent,
}

impl fmt::Display for Ending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Kicked(m) => write!(f, "kicked ({m})"),
            Self::Disconnected(m) => write!(f, "disconnected ({m})"),
            Self::Refused(m) => write!(f, "refused ({m})"),
            Self::Closed => f.write_str("closed without a Disconnect packet"),
            Self::Silent => f.write_str("silenced (server stopped answering)"),
        }
    }
}

#[derive(Debug)]
pub enum JoinError {
    Signaling(Reply),
    Setup(String),
    Stalled(&'static str, Option<Ending>),
}

impl fmt::Display for JoinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Signaling(reply) => write!(f, "join refused: {}", reply.label()),
            Self::Setup(e) => write!(f, "client setup failed: {e}"),
            Self::Stalled(stage, Some(end)) => write!(f, "{stage}: {end}"),
            Self::Stalled(stage, None) => write!(f, "{stage}: no answer"),
        }
    }
}

fn setup<E: fmt::Display>(e: E) -> JoinError {
    JoinError::Setup(e.to_string())
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Seen {
    pub settings: bool,
    pub login: bool,
    pub packs: bool,
    pub stack: bool,
    pub abilities: bool,
    pub spawn: bool,
}

pub struct Client {
    socket: UdpSocket,
    local: SocketAddr,
    rtc: Rtc,
    rtc_timeout: Instant,
    reliable: ChannelId,
    opened: usize,
    reassembler: Reassembler,
    compressed: bool,
    threshold: u16,
    replies: Vec<ClientPacket>,
    pub answer_probes: bool,
    pub seen: Seen,
    pub runtime_id: Option<u64>,
    pub position: Option<Vec3>,
    pub ending: Option<Ending>,
    pub messages: u64,
    pub undecodable: u64,
    pub corrections: u64,
    pub probes: u64,
    pub last_message: Instant,
    pub radius_sent: Option<Instant>,
    pub radius_rtts: Vec<Duration>,
    pub chunks: u64,
    pub new_chunks: Vec<(i32, i32)>,
    pub hotbar: [Option<(i32, u16)>; 9],
    pub stack_ok: u64,
    pub stack_refused: u64,
    pub items_seen: u64,
    pub items_taken: u64,
    pub creative_block: Option<(u32, i16)>,
    pub block_updates: u64,
    pub craft: crate::crafting::Book,
}

fn hotbar_entry(item: &lesslands_proto::packets::item::ItemInstance) -> Option<(i32, u16)> {
    (item.network_id != 0 && item.count > 0)
        .then(|| (item.stack_network_id.unwrap_or(0), item.count))
}

fn local_ip(source: IpAddr, target: SocketAddr) -> Result<IpAddr, JoinError> {
    if !source.is_unspecified() {
        return Ok(source);
    }
    let probe = UdpSocket::bind(SocketAddr::new(source, 0)).map_err(setup)?;
    probe.connect(target).map_err(setup)?;
    Ok(probe.local_addr().map_err(setup)?.ip())
}

fn offer_sdp(local: SocketAddr, dtls: &DtlsIdentity, ice: &IceCreds, identity: &str) -> String {
    let family = if local.is_ipv4() { "IP4" } else { "IP6" };
    format!(
        "v=0\r\no=- 4611686018427387904 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
         a=group:BUNDLE 0\r\na=extmap-allow-mixed\r\na=msid-semantic: WMS\r\n\
         a=identity:{identity}\r\n\
         m=application {port} UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN {family} {ip}\r\n\
         a=candidate:1 1 udp 2122260223 {ip} {port} typ host generation 0 network-id 1\r\n\
         a=ice-ufrag:{ufrag}\r\na=ice-pwd:{pwd}\r\na=ice-options:trickle\r\n\
         a=fingerprint:sha-256 {fp}\r\na=setup:actpass\r\na=mid:0\r\n\
         a=sctp-port:5000\r\na=max-message-size:262144\r\n",
        ip = local.ip(),
        port = local.port(),
        ufrag = ice.ufrag,
        pwd = ice.pass,
        fp = dtls.fingerprint().digest_text(),
    )
}

pub fn encode(packets: &[ClientPacket]) -> Result<Vec<u8>, EncodeError> {
    let mut encoded = Vec::with_capacity(packets.len());
    for p in packets {
        let mut w = Writer::new();
        p.encode(&mut w)?;
        encoded.push(w.into_inner());
    }
    batch::join(encoded.iter().map(Vec::as_slice))
}

impl Client {
    pub fn join(
        authority: &Authority,
        player: &Player,
        source: IpAddr,
        signaling: SocketAddr,
        udp_target: SocketAddr,
        rng: &mut Rng,
    ) -> Result<Self, JoinError> {
        let ip = local_ip(source, udp_target)?;
        let socket = UdpSocket::bind(SocketAddr::new(ip, 0)).map_err(setup)?;
        let local = socket.local_addr().map_err(setup)?;
        let now = Instant::now();
        let dtls = DtlsIdentity::generate(now).map_err(setup)?;
        let ice = IceCreds {
            ufrag: rng.hex(16),
            pass: rng.hex(32),
        };
        let identity = authority.assertion(player, &dtls).map_err(setup)?;
        let offer = offer_sdp(local, &dtls, &ice, &identity);
        let reply = http::blocking_exchange(
            source,
            signaling,
            &http::post_join(&offer),
            Duration::from_secs(12),
        );
        let Reply::Status(200, body) = reply else {
            return Err(JoinError::Signaling(reply));
        };
        let answer = Offer::parse(
            body.replace("a=setup:active", "a=setup:actpass").as_bytes(),
            &SdpLimits {
                allow_loopback: true,
                ..SdpLimits::default()
            },
        )
        .map_err(setup)?;
        let remote = answer
            .candidates
            .first()
            .ok_or_else(|| setup("answer without a candidate"))?
            .address;
        let mut rtc = RtcConfig::new()
            .set_local_ice_credentials(ice)
            .set_dtls_cert(dtls.certificate().clone())
            .build(now);
        rtc.add_local_candidate(Candidate::host(local, "udp").map_err(setup)?);
        rtc.add_remote_candidate(Candidate::host(remote, "udp").map_err(setup)?);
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
        api.start_dtls(false).map_err(setup)?;
        api.start_sctp(false).map_err(setup)?;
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
        let mut client = Self {
            socket,
            local,
            rtc,
            rtc_timeout: now,
            reliable,
            opened: 0,
            reassembler: Reassembler::new(
                FramingLimits::new(SEND_FRAME * 4, MAX_INCOMING).map_err(setup)?,
            ),
            compressed: false,
            threshold: 0,
            replies: Vec::new(),
            answer_probes: true,
            seen: Seen::default(),
            runtime_id: None,
            position: None,
            ending: None,
            messages: 0,
            undecodable: 0,
            corrections: 0,
            probes: 0,
            last_message: now,
            radius_sent: None,
            radius_rtts: Vec::new(),
            chunks: 0,
            new_chunks: Vec::new(),
            hotbar: [None; 9],
            stack_ok: 0,
            stack_refused: 0,
            items_seen: 0,
            items_taken: 0,
            creative_block: None,
            block_updates: 0,
            craft: crate::crafting::Book::default(),
        };
        client.wait_for("data channels", Duration::from_secs(10), |c| c.opened >= 2)?;
        Ok(client)
    }

    pub fn alive(&self) -> bool {
        self.ending.is_none()
    }

    fn end(&mut self, ending: Ending) {
        if self.ending.is_none() {
            self.ending = Some(ending);
        }
    }

    fn drain(&mut self) {
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(t)) => {
                    self.rtc_timeout = t;
                    break;
                }
                Ok(Output::Transmit(t)) => {
                    let _ = self.socket.send_to(&t.contents, t.destination);
                }
                Ok(Output::Event(event)) => self.on_event(event),
                Err(_) => {
                    self.end(Ending::Closed);
                    break;
                }
            }
        }
        if !self.replies.is_empty() && self.alive() {
            let replies = std::mem::take(&mut self.replies);
            let _ = self.send(&replies);
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::ChannelOpen(..) => self.opened += 1,
            Event::ChannelData(data) => match self.reassembler.push(&data.data) {
                Ok(Some(message)) => {
                    let message = message.into_owned();
                    self.on_message(&message);
                }
                Ok(None) => {}
                Err(_) => self.undecodable += 1,
            },
            Event::ChannelClose(_) | Event::Closed => self.end(Ending::Closed),
            Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                self.end(Ending::Silent);
            }
            _ => {}
        }
    }

    fn on_message(&mut self, message: &[u8]) {
        self.messages += 1;
        self.last_message = Instant::now();
        let payload = if self.compressed {
            match compression::decompress(message, MAX_INCOMING) {
                Ok(p) => p.into_owned(),
                Err(_) => {
                    self.undecodable += 1;
                    return;
                }
            }
        } else {
            message.to_vec()
        };
        let limits = BatchLimits {
            max_packets: 4096,
            max_packet_len: MAX_INCOMING,
        };
        let Ok(packets) = batch::split(&payload, limits) else {
            self.undecodable += 1;
            return;
        };
        for raw in packets {
            match ServerPacket::decode(raw) {
                Ok((_, packet)) => self.on_packet(packet),
                Err(_) => self.undecodable += 1,
            }
        }
    }

    fn on_packet(&mut self, packet: ServerPacket) {
        match packet {
            ServerPacket::NetworkSettings(s) => {
                self.seen.settings = true;
                self.compressed = true;
                self.threshold = s.compression_threshold;
            }
            ServerPacket::PlayStatus(s) => match s.status {
                PlayStatusKind::LoginSuccess => self.seen.login = true,
                PlayStatusKind::PlayerSpawn => self.seen.spawn = true,
                other => self.end(Ending::Refused(format!("{other:?}"))),
            },
            ServerPacket::ResourcePacksInfo(_) => self.seen.packs = true,
            ServerPacket::ResourcePackStack(_) => self.seen.stack = true,
            ServerPacket::UpdateAbilities(_) => self.seen.abilities = true,
            ServerPacket::StartGame(s) => {
                self.runtime_id = Some(s.entity_runtime_id);
                self.position = Some(s.player_position);
            }
            ServerPacket::Disconnect(d) => {
                let text = d.message.map(|m| m.message).unwrap_or_default();
                if d.reason == DisconnectReason::KICKED {
                    self.end(Ending::Kicked(text));
                } else {
                    self.end(Ending::Disconnected(text));
                }
            }
            ServerPacket::NetworkStackLatency(p) => {
                self.probes += 1;
                if p.needs_response && self.answer_probes {
                    self.replies.push(
                        NetworkStackLatency {
                            timestamp: p.timestamp,
                            needs_response: false,
                        }
                        .into(),
                    );
                }
            }
            ServerPacket::CorrectPlayerMovePrediction(_) => self.corrections += 1,
            ServerPacket::LevelChunk(c) => {
                self.chunks += 1;
                if self.new_chunks.len() < MAX_NEW_CHUNKS {
                    self.new_chunks.push((c.position.x, c.position.z));
                }
            }
            ServerPacket::InventoryContent(c) if c.window_id == 0 => {
                for (slot, item) in self.hotbar.iter_mut().zip(&c.content) {
                    *slot = hotbar_entry(item);
                }
            }
            ServerPacket::InventorySlot(s) if s.window_id == 0 => {
                if let Some(slot) = usize::try_from(s.slot)
                    .ok()
                    .and_then(|i| self.hotbar.get_mut(i))
                {
                    *slot = hotbar_entry(&s.new_item);
                }
            }
            ServerPacket::ItemStackResponse(r) => {
                for response in &r.responses {
                    if response.status != 0 {
                        self.stack_refused += 1;
                        continue;
                    }
                    self.stack_ok += 1;
                    for info in response.containers.iter().flatten() {
                        if !matches!(info.container.container_id, 12 | 28 | 29) {
                            continue;
                        }
                        for slot in &info.slots {
                            if let Some(entry) = self.hotbar.get_mut(usize::from(slot.slot)) {
                                *entry = (slot.count > 0).then(|| {
                                    (slot.stack_network_id.unwrap_or(0), u16::from(slot.count))
                                });
                            }
                        }
                    }
                }
            }
            ServerPacket::AddItemActor(_) => self.items_seen += 1,
            ServerPacket::UpdateBlock(_) => self.block_updates += 1,
            ServerPacket::ItemRegistry(r) => self.craft.items(&r),
            ServerPacket::CraftingData(c) => self.craft.recipes(&c),
            ServerPacket::CreativeContent(c) => {
                self.craft.creative(&c);
                self.creative_block = c
                    .items
                    .iter()
                    .find(|i| i.item.block_runtime_id != 0)
                    .and_then(|i| {
                        Some((
                            i.creative_network_id,
                            i16::try_from(i.item.network_id).ok()?,
                        ))
                    });
            }
            ServerPacket::TakeItemActor(t) if Some(t.taker_runtime_id) == self.runtime_id => {
                self.items_taken += 1;
            }
            ServerPacket::ChunkRadiusUpdated(_) => {
                if let Some(sent) = self.radius_sent.take() {
                    self.radius_rtts.push(sent.elapsed());
                }
            }
            _ => {}
        }
    }

    pub fn step(&mut self, max_wait: Duration) {
        self.drain();
        let now = Instant::now();
        let wait = self.rtc_timeout.saturating_duration_since(now).clamp(
            Duration::from_micros(500),
            max_wait.max(Duration::from_micros(500)),
        );
        let _ = self.socket.set_read_timeout(Some(wait));
        let mut buf = [0u8; 2048];
        match self.socket.recv_from(&mut buf) {
            Ok((len, from)) => {
                if let Some(data) = buf.get(..len)
                    && let Ok(receive) = Receive::new(Protocol::Udp, from, self.local, data)
                    && self
                        .rtc
                        .handle_input(Input::Receive(Instant::now(), receive))
                        .is_err()
                {
                    self.end(Ending::Closed);
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => {}
        }
        if Instant::now() >= self.rtc_timeout
            && self
                .rtc
                .handle_input(Input::Timeout(Instant::now()))
                .is_err()
        {
            self.end(Ending::Closed);
        }
        self.drain();
    }

    pub fn run_for(&mut self, duration: Duration) {
        let until = Instant::now() + duration;
        while Instant::now() < until {
            self.step(until.saturating_duration_since(Instant::now()).min(STEP));
        }
    }

    pub fn wait_for(
        &mut self,
        stage: &'static str,
        limit: Duration,
        done: impl Fn(&Self) -> bool,
    ) -> Result<(), JoinError> {
        let until = Instant::now() + limit;
        while !done(self) {
            if self.ending.is_some() || Instant::now() >= until {
                return Err(JoinError::Stalled(stage, self.ending.clone()));
            }
            self.step(STEP);
        }
        Ok(())
    }

    pub fn wrap(&self, body: Vec<u8>) -> Vec<u8> {
        if self.compressed {
            compression::compress(&body, self.threshold, compression::DEFAULT_LEVEL)
        } else {
            body
        }
    }

    pub fn send(&mut self, packets: &[ClientPacket]) -> Result<(), AnyError> {
        let body = encode(packets)?;
        let message = self.wrap(body);
        self.send_raw(&message)
    }

    pub fn send_raw(&mut self, message: &[u8]) -> Result<(), AnyError> {
        let limits = FramingLimits::new(SEND_FRAME, MAX_SEND)?;
        for fragment in framing::fragments(message, &limits)? {
            let frame = fragment.to_frame();
            let mut written = false;
            for _ in 0..500 {
                if self.ending.is_some() {
                    return Err("session ended".into());
                }
                let Some(mut channel) = self.rtc.channel(self.reliable) else {
                    return Err("channel closed".into());
                };
                written = channel.write(true, &frame)?;
                if written {
                    break;
                }
                self.step(Duration::from_millis(2));
            }
            if !written {
                return Err("channel stayed full".into());
            }
        }
        self.drain();
        Ok(())
    }

    pub fn settings(&mut self) -> Result<(), JoinError> {
        self.send(&[RequestNetworkSettings {
            client_protocol: PROTOCOL_VERSION,
        }
        .into()])
            .map_err(|_| JoinError::Stalled("network settings", None))?;
        self.wait_for("network settings", Duration::from_secs(10), |c| {
            c.seen.settings
        })
    }

    pub fn spawn(&mut self, authority: &Authority, player: &Player) -> Result<(), JoinError> {
        let failed = |stage: &'static str| move |_| JoinError::Stalled(stage, None);
        self.settings()?;
        let request = authority.connection_request(player).map_err(setup)?;
        self.send(&[Login {
            client_protocol: PROTOCOL_VERSION,
            connection_request: request,
        }
        .into()])
            .map_err(failed("login"))?;
        self.wait_for("login", Duration::from_secs(20), |c| c.seen.packs)?;
        self.send(&[
            ClientCacheStatus { enabled: false }.into(),
            ResourcePackClientResponse {
                response: PackResponse::AllPacksDownloaded,
            }
            .into(),
        ])
        .map_err(failed("resource packs"))?;
        self.wait_for("resource packs", Duration::from_secs(10), |c| c.seen.stack)?;
        self.send(&[ResourcePackClientResponse {
            response: PackResponse::Completed,
        }
        .into()])
            .map_err(failed("start game"))?;
        self.wait_for("start game", Duration::from_secs(10), |c| {
            c.seen.abilities && c.runtime_id.is_some()
        })?;
        self.send(&[RequestChunkRadius {
            chunk_radius: 4,
            max_chunk_radius: 4,
        }
        .into()])
            .map_err(failed("chunks"))?;
        self.wait_for("chunks", Duration::from_secs(10), |c| c.seen.spawn)?;
        let runtime_id = self.runtime_id.unwrap_or(0);
        self.send(&[SetLocalPlayerAsInitialised {
            entity_runtime_id: runtime_id,
        }
        .into()])
            .map_err(failed("initialise"))?;
        self.run_for(Duration::from_millis(200));
        match &self.ending {
            Some(end) => Err(JoinError::Stalled("initialise", Some(end.clone()))),
            None => Ok(()),
        }
    }
}
