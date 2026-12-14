use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lesslands_auth::{AuthError, Jwks, Part, VerifiedIdentity, verify_assertion};

use super::cert::{CertificateError, DEFAULT_ROTATION, DtlsIdentity};
use super::demux::{Demux, DemuxLimits, Route};
use super::http::{self, Motd, Request, StatusCode};
use super::identity::{self, ServerIdentity, ServerToken};
use super::limits::{
    AddressKey, DEFAULT_GLOBAL_JOIN_BURST, DEFAULT_GLOBAL_JOINS_PER_SEC, HalfOpenId, JoinLimiter,
    JoinLimits, RateLimit, StrikeLimits, Strikes,
};
use super::peer::{Datagram, Peer, PeerEvent, PeerLimits, PeerSetup, SendError};
use super::proxy::TrustedProxies;
use super::sdp::{Answer, Fingerprint, IceCredentials, MAX_ANSWER_CANDIDATES, Offer, SdpLimits};
use crate::session::{DisconnectReason, NetCommand, NetEvent, SessionId};

pub const DEFAULT_MAX_SESSIONS: usize = 1024;
pub const HOUSEKEEPING_INTERVAL: Duration = Duration::from_secs(1);
pub const DEFAULT_WORK_PER_SEC: Duration = Duration::from_millis(100);
pub const DEFAULT_WORK_BURST: Duration = Duration::from_secs(1);
pub const ENDED_SESSION_MEMORY: usize = 4096;
pub const ENDED_SESSION_TTL: Duration = Duration::from_secs(60);
pub const DEFAULT_MAX_QUEUED_EVENTS: usize = 16_384;
pub const DEFAULT_MAX_QUEUED_EVENT_BYTES: usize = 64 * 1024 * 1024;
pub const DEFAULT_MAX_TOTAL_SEND_QUEUE: usize = 256 * 1024 * 1024;
pub const EVENT_OVERHEAD: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkBudget {
    pub per_sec: Duration,
    pub burst: Duration,
}

impl Default for WorkBudget {
    fn default() -> Self {
        Self {
            per_sec: DEFAULT_WORK_PER_SEC,
            burst: DEFAULT_WORK_BURST,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EndpointConfig {
    pub advertised: Vec<SocketAddr>,
    pub motd: Motd,
    pub sdp: SdpLimits,
    pub join: JoinLimits,
    pub global_joins_per_sec: u32,
    pub global_join_burst: u32,
    pub strikes: StrikeLimits,
    pub demux: DemuxLimits,
    pub peer: PeerLimits,
    pub max_sessions: usize,
    pub certificate_rotation: Duration,
    pub work_budget: Option<WorkBudget>,
    pub trusted_proxies: TrustedProxies,
    pub max_queued_events: usize,
    pub max_queued_event_bytes: usize,
    pub max_total_send_queue: usize,
}

impl EndpointConfig {
    pub fn new(advertised: Vec<SocketAddr>, motd: Motd) -> Self {
        Self {
            advertised,
            motd,
            sdp: SdpLimits::default(),
            join: JoinLimits::default(),
            global_joins_per_sec: DEFAULT_GLOBAL_JOINS_PER_SEC,
            global_join_burst: DEFAULT_GLOBAL_JOIN_BURST,
            strikes: StrikeLimits::default(),
            demux: DemuxLimits::default(),
            peer: PeerLimits::default(),
            max_sessions: DEFAULT_MAX_SESSIONS,
            certificate_rotation: DEFAULT_ROTATION,
            work_budget: Some(WorkBudget::default()),
            trusted_proxies: TrustedProxies::default(),
            max_queued_events: DEFAULT_MAX_QUEUED_EVENTS,
            max_queued_event_bytes: DEFAULT_MAX_QUEUED_EVENT_BYTES,
            max_total_send_queue: DEFAULT_MAX_TOTAL_SEND_QUEUE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointError {
    NoAdvertisedAddress,
    TooManyAdvertisedAddresses,
    Certificate,
}

impl fmt::Display for EndpointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoAdvertisedAddress => "no advertised UDP address",
            Self::TooManyAdvertisedAddresses => "too many advertised UDP addresses",
            Self::Certificate => "DTLS certificate generation failed",
        })
    }
}

impl std::error::Error for EndpointError {}

impl From<CertificateError> for EndpointError {
    fn from(_: CertificateError) -> Self {
        Self::Certificate
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Respond(Vec<u8>),
    Silent,
}

#[derive(Debug)]
struct WorkMeter {
    budget: WorkBudget,
    available: Duration,
    updated: Instant,
}

impl WorkMeter {
    fn new(budget: WorkBudget, now: Instant) -> Self {
        Self {
            budget,
            available: budget.burst,
            updated: now,
        }
    }

    fn charge(&mut self, spent: Duration, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.updated);
        if now > self.updated {
            self.updated = now;
        }
        let refill = self
            .budget
            .per_sec
            .checked_mul(u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX))
            .map_or(self.budget.burst, |d| d / 1000);
        self.available = self.available.saturating_add(refill).min(self.budget.burst);
        match self.available.checked_sub(spent) {
            Some(left) => {
                self.available = left;
                true
            }
            None => {
                self.available = Duration::ZERO;
                false
            }
        }
    }
}

#[derive(Debug)]
struct Session {
    peer: Peer,
    signaling: IpAddr,
    half_open: Option<HalfOpenId>,
    identity: Option<Box<VerifiedIdentity>>,
    connected: bool,
    timer: Option<Instant>,
    work: Option<WorkMeter>,
    queued_send: usize,
}

impl Session {
    fn proven_address(&self) -> IpAddr {
        self.peer
            .remote_address()
            .map_or(self.signaling, |a| a.ip().to_canonical())
    }
}

#[derive(Debug, Default)]
struct EndedSessions {
    addresses: HashMap<SessionId, IpAddr>,
    order: VecDeque<(Instant, SessionId)>,
}

fn verified_a_signature(error: &AuthError) -> bool {
    matches!(
        error,
        AuthError::BadSignature(_)
            | AuthError::WrongIssuer
            | AuthError::WrongAudience
            | AuthError::Expired
            | AuthError::NotYetValid
            | AuthError::IssuedInFuture
            | AuthError::InvalidClientKey
            | AuthError::MalformedJws(Part::Assertion)
            | AuthError::AlgorithmRefused(Part::Assertion)
            | AuthError::CriticalHeader(Part::Assertion)
    )
}

impl EndedSessions {
    fn remember(&mut self, session: SessionId, ip: IpAddr, now: Instant) {
        self.expire(now);
        while self.order.len() >= ENDED_SESSION_MEMORY {
            if let Some((_, old)) = self.order.pop_front() {
                self.addresses.remove(&old);
            }
        }
        if self.addresses.insert(session, ip).is_none() {
            self.order.push_back((now, session));
        }
    }

    fn get(&self, session: SessionId) -> Option<IpAddr> {
        self.addresses.get(&session).copied()
    }

    fn expire(&mut self, now: Instant) {
        while let Some(&(at, session)) = self.order.front() {
            if now.saturating_duration_since(at) < ENDED_SESSION_TTL {
                break;
            }
            self.order.pop_front();
            self.addresses.remove(&session);
        }
    }
}

#[derive(Debug)]
pub struct Endpoint {
    config: EndpointConfig,
    server: ServerIdentity,
    token: Option<ServerToken>,
    assertion: Option<(Fingerprint, u64, String)>,
    dtls: DtlsIdentity,
    jwks: Option<Arc<Jwks>>,
    limiter: JoinLimiter,
    joins: RateLimit,
    strikes: Strikes,
    demux: Demux,
    sessions: HashMap<SessionId, Session>,
    ended: EndedSessions,
    half_open: HashMap<HalfOpenId, SessionId>,
    timers: BinaryHeap<Reverse<(Instant, SessionId)>>,
    events: VecDeque<NetEvent>,
    event_bytes: usize,
    event_backlog: HashMap<SessionId, usize>,
    send_queued: usize,
    transmits: VecDeque<Datagram>,
    next_session: u64,
    connected: usize,
    next_housekeeping: Instant,
}

impl Endpoint {
    pub fn new(
        config: EndpointConfig,
        server: ServerIdentity,
        now: Instant,
    ) -> Result<Self, EndpointError> {
        if config.advertised.is_empty() {
            return Err(EndpointError::NoAdvertisedAddress);
        }
        if config.advertised.len() > MAX_ANSWER_CANDIDATES {
            return Err(EndpointError::TooManyAdvertisedAddresses);
        }
        Ok(Self {
            dtls: DtlsIdentity::generate(now)?,
            limiter: JoinLimiter::new(config.join),
            joins: RateLimit::new(config.global_joins_per_sec, config.global_join_burst),
            strikes: Strikes::new(config.strikes),
            demux: Demux::new(config.demux),
            config,
            server,
            token: None,
            assertion: None,
            jwks: None,
            sessions: HashMap::new(),
            ended: EndedSessions::default(),
            half_open: HashMap::new(),
            timers: BinaryHeap::new(),
            events: VecDeque::new(),
            event_bytes: 0,
            event_backlog: HashMap::new(),
            send_queued: 0,
            transmits: VecDeque::new(),
            next_session: 1,
            connected: 0,
            next_housekeeping: now.checked_add(HOUSEKEEPING_INTERVAL).unwrap_or(now),
        })
    }

    pub fn set_jwks(&mut self, jwks: Option<Arc<Jwks>>) {
        self.jwks = jwks;
    }

    pub fn sessions(&self) -> usize {
        self.sessions.len()
    }

    pub fn connected(&self) -> usize {
        self.connected
    }

    pub fn dtls_fingerprint(&self) -> Fingerprint {
        self.dtls.fingerprint()
    }

    pub fn is_blocked(&self, ip: IpAddr, now: Instant) -> bool {
        self.strikes.is_blocked(ip.to_canonical(), now)
    }

    pub fn trusted_proxies(&self) -> &TrustedProxies {
        &self.config.trusted_proxies
    }

    pub fn strike(&mut self, ip: IpAddr, now: Instant) {
        let ip = ip.to_canonical();
        if self.config.trusted_proxies.contains(ip) {
            return;
        }
        if self.strikes.strike(ip, now) {
            let key = AddressKey::from(ip);
            let blocked: Vec<SessionId> = self
                .sessions
                .iter()
                .filter(|(_, s)| AddressKey::from(s.proven_address()) == key)
                .map(|(&id, _)| id)
                .collect();
            for id in blocked {
                self.drop_session(id, DisconnectReason::Blocked, now);
            }
        }
    }

    pub fn handle_request(
        &mut self,
        client: IpAddr,
        request: Request,
        now: Instant,
        now_unix: u64,
    ) -> Reply {
        let client = client.to_canonical();
        if self.strikes.is_blocked(client, now) {
            return Reply::Silent;
        }
        match request {
            Request::Status => Reply::Respond(http::status_response(&self.status())),
            Request::Join { offer, .. } => match self.join(client, &offer, now, now_unix) {
                Ok(answer) => Reply::Respond(http::answer_response(&answer)),
                Err(status) => Reply::Respond(http::error_response(status)),
            },
        }
    }

    pub fn handle_unattributed_request(&mut self, request: Request) -> Reply {
        match request {
            Request::Status => Reply::Respond(http::status_response(&self.status())),
            Request::Join { .. } => Reply::Respond(http::error_response(StatusCode::BadRequest)),
        }
    }

    fn status(&self) -> Motd {
        let mut motd = self.config.motd.clone();
        motd.players = u32::try_from(self.connected).unwrap_or(u32::MAX);
        motd
    }

    fn join(
        &mut self,
        client: IpAddr,
        offer: &[u8],
        now: Instant,
        now_unix: u64,
    ) -> Result<String, StatusCode> {
        let half_open = self.limiter.begin(client, now).map_err(|r| r.status())?;
        match self.try_join(client, offer, half_open, now, now_unix) {
            Ok(answer) => Ok(answer),
            Err(status) => {
                self.limiter.release(half_open);
                Err(status)
            }
        }
    }

    fn try_join(
        &mut self,
        client: IpAddr,
        raw_offer: &[u8],
        half_open: HalfOpenId,
        now: Instant,
        now_unix: u64,
    ) -> Result<String, StatusCode> {
        if self.sessions.len() >= self.config.max_sessions {
            return Err(StatusCode::ServiceUnavailable);
        }
        let Ok(offer) = Offer::parse(raw_offer, &self.config.sdp) else {
            self.strike(client, now);
            return Err(StatusCode::BadRequest);
        };
        let jwks = self.jwks.clone().ok_or(StatusCode::ServiceUnavailable)?;
        let Some(assertion) = offer.identity.as_deref() else {
            self.strike(client, now);
            return Err(StatusCode::Forbidden);
        };
        if self.limiter.certificate_account_full(&offer.fingerprint.0) {
            return Err(StatusCode::TooManyRequests);
        }
        if !self.joins.try_take(now) {
            return Err(StatusCode::ServiceUnavailable);
        }
        let payload = identity::fingerprint_payload(&[offer.fingerprint]);
        let verified = match verify_assertion(assertion, payload.as_bytes(), &jwks, now_unix) {
            Ok(v) => v,
            Err(e) => {
                if !verified_a_signature(&e) {
                    self.joins.refund();
                }
                if matches!(e, AuthError::UnknownKeyId) || !e.is_likely_benign() {
                    self.strike(client, now);
                }
                return Err(StatusCode::Forbidden);
            }
        };
        self.limiter
            .bind_account(half_open, verified.xuid, offer.fingerprint.0)
            .map_err(|r| r.status())?;

        if self
            .dtls
            .is_older_than(self.config.certificate_rotation, now)
        {
            self.dtls = DtlsIdentity::generate(now).map_err(|_| StatusCode::InternalServerError)?;
        }
        let ice = IceCredentials::generate().map_err(|_| StatusCode::InternalServerError)?;
        let session = SessionId::from_raw(self.next_session);
        if !self.demux.insert(session, &ice.ufrag) {
            return Err(StatusCode::InternalServerError);
        }
        let created = Peer::new(
            PeerSetup {
                offer: &offer,
                ice: &ice,
                certificate: self.dtls.certificate(),
                local: &self.config.advertised,
                limits: self.config.peer,
            },
            now,
        );
        let answer = created
            .map_err(|_| StatusCode::InternalServerError)
            .and_then(|(peer, candidates)| {
                let identity_line = self.answer_identity(now_unix)?;
                let sdp = Answer {
                    session_id: session.get(),
                    ice: &ice,
                    fingerprint: self.dtls.fingerprint(),
                    identity: &identity_line,
                    mid: &offer.mid,
                    candidates: &candidates,
                }
                .to_sdp()
                .map_err(|_| StatusCode::InternalServerError)?;
                Ok((peer, sdp))
            });
        let (peer, sdp) = match answer {
            Ok(v) => v,
            Err(status) => {
                self.demux.remove(session, &ice.ufrag);
                return Err(status);
            }
        };
        self.next_session = self.next_session.wrapping_add(1).max(1);
        self.half_open.insert(half_open, session);
        let work = self.config.work_budget.map(|b| WorkMeter::new(b, now));
        self.sessions.insert(
            session,
            Session {
                peer,
                signaling: client,
                half_open: Some(half_open),
                identity: Some(Box::new(verified)),
                connected: false,
                timer: None,
                work,
                queued_send: 0,
            },
        );
        self.service(session, now);
        Ok(sdp)
    }

    fn answer_identity(&mut self, now_unix: u64) -> Result<String, StatusCode> {
        let fingerprint = self.dtls.fingerprint();
        let refresh = self
            .token
            .as_ref()
            .is_none_or(|t| t.needs_refresh(now_unix));
        if refresh {
            self.token = Some(
                self.server
                    .issue_token(now_unix)
                    .map_err(|_| StatusCode::InternalServerError)?,
            );
            self.assertion = None;
        }
        let token = self.token.as_ref().ok_or(StatusCode::InternalServerError)?;
        if let Some((fp, expires, line)) = &self.assertion
            && *fp == fingerprint
            && *expires == token.expires_at()
        {
            return Ok(line.clone());
        }
        let line = self
            .server
            .assertion(token, &[fingerprint])
            .map_err(|_| StatusCode::InternalServerError)?;
        self.assertion = Some((fingerprint, token.expires_at(), line.clone()));
        Ok(line)
    }

    pub fn handle_datagram(&mut self, source: SocketAddr, datagram: &[u8], now: Instant) {
        let source = SocketAddr::new(source.ip().to_canonical(), source.port());
        if self.strikes.is_blocked(source.ip(), now) {
            return;
        }
        let Route::Peer(session) = self.demux.route(source, datagram, now) else {
            return;
        };
        let Some(s) = self.sessions.get_mut(&session) else {
            return;
        };
        let started = s.work.as_ref().map(|_| Instant::now());
        let _ = s.peer.handle_input(source, datagram, now);
        let within_budget = match (s.work.as_mut(), started) {
            (Some(meter), Some(started)) => meter.charge(started.elapsed(), now),
            _ => true,
        };
        if !within_budget {
            self.drop_session(session, DisconnectReason::Overloaded, now);
            return;
        }
        self.service(session, now);
    }

    pub fn handle_command(&mut self, command: NetCommand, now: Instant) {
        match command {
            NetCommand::Send { session, message } => {
                let Some(s) = self.sessions.get_mut(&session) else {
                    return;
                };
                if !s.connected {
                    return;
                }
                match s.peer.send(&message, now) {
                    Ok(()) | Err(SendError::NotOpen) => {
                        self.service(session, now);
                        self.enforce_send_limit(now);
                    }
                    Err(SendError::QueueFull | SendError::Invalid) => {
                        self.close_session(session, None, DisconnectReason::Overloaded, now);
                    }
                }
            }
            NetCommand::Disconnect { session, farewell } => {
                self.close_session(session, farewell, DisconnectReason::Requested, now);
            }
            NetCommand::Silence { session } => {
                self.drop_session(session, DisconnectReason::Silenced, now);
            }
            NetCommand::Strike { session } => {
                let ip = self
                    .sessions
                    .get(&session)
                    .map(Session::proven_address)
                    .or_else(|| self.ended.get(session));
                if let Some(ip) = ip {
                    self.strike(ip, now);
                }
            }
        }
    }

    pub fn shutdown(&mut self, now: Instant) {
        let ids: Vec<SessionId> = self.sessions.keys().copied().collect();
        for id in ids {
            self.close_session(id, None, DisconnectReason::Shutdown, now);
        }
    }

    pub fn handle_timeout(&mut self, now: Instant) {
        let mut due = Vec::new();
        while let Some(&Reverse((at, session))) = self.timers.peek() {
            if at > now {
                break;
            }
            self.timers.pop();
            if let Some(s) = self.sessions.get_mut(&session)
                && s.timer == Some(at)
            {
                s.timer = None;
                due.push(session);
            }
        }
        for session in due {
            if let Some(s) = self.sessions.get_mut(&session) {
                s.peer.handle_timeout(now);
                self.service(session, now);
            }
        }
        for expired in self.limiter.expire(now) {
            if let Some(session) = self.half_open.remove(&expired) {
                if let Some(s) = self.sessions.get_mut(&session) {
                    s.half_open = None;
                }
                self.drop_session(session, DisconnectReason::TimedOut, now);
            }
        }
        if now >= self.next_housekeeping {
            self.next_housekeeping = now.checked_add(HOUSEKEEPING_INTERVAL).unwrap_or(now);
            self.limiter.prune(now);
            self.strikes.prune(now);
            let stale =
                self.timers.len() > self.sessions.len().saturating_mul(4).saturating_add(64);
            if stale {
                self.timers = self
                    .sessions
                    .iter()
                    .filter_map(|(&id, s)| s.timer.map(|t| Reverse((t, id))))
                    .collect();
            }
        }
    }

    pub fn poll_timeout(&self) -> Instant {
        self.timers
            .peek()
            .map_or(self.next_housekeeping, |Reverse((at, _))| {
                (*at).min(self.next_housekeeping)
            })
    }

    pub fn poll_transmit(&mut self) -> Option<Datagram> {
        self.transmits.pop_front()
    }

    pub fn poll_event(&mut self) -> Option<NetEvent> {
        let event = self.events.pop_front()?;
        if let NetEvent::Message { session, message } = &event {
            let size = message.len().saturating_add(EVENT_OVERHEAD);
            self.event_bytes = self.event_bytes.saturating_sub(size);
            if let Some(backlog) = self.event_backlog.get_mut(session) {
                *backlog = backlog.saturating_sub(size);
                if *backlog == 0 {
                    self.event_backlog.remove(session);
                }
            }
        }
        Some(event)
    }

    pub fn has_events(&self) -> bool {
        !self.events.is_empty()
    }

    pub fn queued_events(&self) -> usize {
        self.events.len()
    }

    pub fn queued_send_bytes(&self) -> usize {
        self.send_queued
    }

    fn enforce_event_limits(&mut self, now: Instant) {
        while self.events.len() > self.config.max_queued_events
            || self.event_bytes > self.config.max_queued_event_bytes
        {
            let Some(victim) = self
                .event_backlog
                .iter()
                .max_by_key(|(_, bytes)| **bytes)
                .map(|(id, _)| *id)
            else {
                break;
            };
            self.events
                .retain(|e| !matches!(e, NetEvent::Message { session, .. } if *session == victim));
            let freed = self.event_backlog.remove(&victim).unwrap_or(0);
            self.event_bytes = self.event_bytes.saturating_sub(freed);
            self.drop_session(victim, DisconnectReason::Overloaded, now);
        }
    }

    fn enforce_send_limit(&mut self, now: Instant) {
        while self.send_queued > self.config.max_total_send_queue {
            let Some(victim) = self
                .sessions
                .iter()
                .filter(|(_, s)| s.queued_send > 0)
                .max_by_key(|(_, s)| s.queued_send)
                .map(|(id, _)| *id)
            else {
                break;
            };
            self.drop_session(victim, DisconnectReason::Overloaded, now);
        }
    }

    fn close_session(
        &mut self,
        session: SessionId,
        farewell: Option<Vec<u8>>,
        reason: DisconnectReason,
        now: Instant,
    ) {
        let Some(s) = self.sessions.get_mut(&session) else {
            return;
        };
        if s.connected {
            s.connected = false;
            self.connected = self.connected.saturating_sub(1);
            self.events
                .push_back(NetEvent::Disconnected { session, reason });
        }
        s.peer.close(farewell.as_deref(), now);
        self.service(session, now);
    }

    fn drop_session(&mut self, session: SessionId, reason: DisconnectReason, now: Instant) {
        let Some(s) = self.sessions.get_mut(&session) else {
            return;
        };
        if s.connected {
            s.connected = false;
            self.connected = self.connected.saturating_sub(1);
            self.events
                .push_back(NetEvent::Disconnected { session, reason });
        }
        s.peer.abort();
        self.remove(session, now);
    }

    fn remove(&mut self, session: SessionId, now: Instant) {
        let Some(s) = self.sessions.remove(&session) else {
            return;
        };
        self.ended.remember(session, s.proven_address(), now);
        self.send_queued = self.send_queued.saturating_sub(s.queued_send);
        if let Some(id) = s.half_open {
            self.limiter.release(id);
            self.half_open.remove(&id);
        }
        if s.connected {
            self.connected = self.connected.saturating_sub(1);
            self.events.push_back(NetEvent::Disconnected {
                session,
                reason: DisconnectReason::Closed,
            });
        }
        self.demux.remove(session, s.peer.local_ufrag());
    }

    fn service(&mut self, session: SessionId, now: Instant) {
        let mut protocol_error = None;
        {
            let Some(s) = self.sessions.get_mut(&session) else {
                return;
            };
            while let Some(datagram) = s.peer.poll_transmit() {
                self.demux
                    .on_transmit(session, datagram.destination, &datagram.contents, now);
                self.transmits.push_back(datagram);
            }
            while let Some(event) = s.peer.poll_event() {
                match event {
                    PeerEvent::Open => {
                        if let Some(id) = s.half_open.take() {
                            self.limiter.release(id);
                            self.half_open.remove(&id);
                        }
                        let Some(identity) = s.identity.take() else {
                            continue;
                        };
                        s.connected = true;
                        self.connected = self.connected.saturating_add(1);
                        let address = s
                            .peer
                            .remote_address()
                            .unwrap_or_else(|| SocketAddr::new(s.signaling, 0));
                        self.events.push_back(NetEvent::Connected {
                            session,
                            address,
                            identity,
                        });
                    }
                    PeerEvent::Message(message) => {
                        if s.connected {
                            let size = message.len().saturating_add(EVENT_OVERHEAD);
                            self.event_bytes = self.event_bytes.saturating_add(size);
                            let backlog = self.event_backlog.entry(session).or_insert(0);
                            *backlog = backlog.saturating_add(size);
                            self.events
                                .push_back(NetEvent::Message { session, message });
                        }
                    }
                    PeerEvent::Closed(reason) => {
                        if reason == DisconnectReason::ProtocolError && s.peer.misbehaved() {
                            protocol_error = Some(s.proven_address());
                        }
                        if s.connected {
                            s.connected = false;
                            self.connected = self.connected.saturating_sub(1);
                            self.events
                                .push_back(NetEvent::Disconnected { session, reason });
                        }
                    }
                }
            }
            let queued = s.peer.queued_bytes();
            self.send_queued = self
                .send_queued
                .saturating_sub(s.queued_send)
                .saturating_add(queued);
            s.queued_send = queued;
            if !s.peer.is_finished() {
                let next = s.peer.poll_timeout();
                if next != s.timer {
                    s.timer = next;
                    if let Some(at) = next {
                        self.timers.push(Reverse((at, session)));
                    }
                }
            }
        }
        if self
            .sessions
            .get(&session)
            .is_some_and(|s| s.peer.is_finished())
        {
            self.remove(session, now);
        }
        if let Some(ip) = protocol_error {
            self.strike(ip, now);
        }
        self.enforce_event_limits(now);
    }
}
