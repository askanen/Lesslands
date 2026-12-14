use std::collections::VecDeque;
use std::fmt;
use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use str0m::channel::{ChannelId, Reliability};
use str0m::config::{DtlsCert, Fingerprint as RtcFingerprint};
use str0m::net::{Protocol, Receive};
use str0m::{
    Candidate as RtcCandidate, CandidateKind as RtcCandidateKind, Event, IceConnectionState,
    IceCreds, Input, Output, Rtc, RtcConfig,
};

use super::framing::{self, FramingLimits, Reassembler};
use super::sdp::{
    Candidate, CandidateKind, FINGERPRINT_ALGORITHM, IceCredentials, MAX_ANSWER_CANDIDATES,
    OUR_MAX_MESSAGE_SIZE, Offer,
};
use super::stun::{self, Class, Kind};
use crate::session::DisconnectReason;

pub const RELIABLE_LABEL: &str = "ReliableDataChannel";
pub const UNRELIABLE_LABEL: &str = "UnreliableDataChannel";
pub const MAX_SEND_FRAME: usize = 65_536;
pub const MAX_DRAIN_STEPS: usize = 65_536;
pub const DEFAULT_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
pub const DEFAULT_MAX_SEND_QUEUE: usize = 8 * 1024 * 1024;
pub const DEFAULT_MAX_EXTRA_SOURCES: usize = 4;
pub const DEFAULT_MAX_MAPPED_ADDRESSES: usize = 4;
pub const DEFAULT_MAX_EARLY_MESSAGES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerLimits {
    pub framing: FramingLimits,
    pub handshake_timeout: Duration,
    pub close_timeout: Duration,
    pub max_send_queue: usize,
    pub max_extra_sources: usize,
    pub max_mapped_addresses: usize,
    pub max_early_messages: usize,
}

impl Default for PeerLimits {
    fn default() -> Self {
        Self {
            framing: FramingLimits::default(),
            handshake_timeout: DEFAULT_HANDSHAKE_TIMEOUT,
            close_timeout: DEFAULT_CLOSE_TIMEOUT,
            max_send_queue: DEFAULT_MAX_SEND_QUEUE,
            max_extra_sources: DEFAULT_MAX_EXTRA_SOURCES,
            max_mapped_addresses: DEFAULT_MAX_MAPPED_ADDRESSES,
            max_early_messages: DEFAULT_MAX_EARLY_MESSAGES,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerError {
    NoLocalAddress,
    TooManyLocalAddresses,
    Setup,
    Panicked,
}

impl fmt::Display for PeerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoLocalAddress => "no usable local address",
            Self::TooManyLocalAddresses => "too many local addresses",
            Self::Setup => "WebRTC setup failed",
            Self::Panicked => "WebRTC stack panicked",
        })
    }
}

impl std::error::Error for PeerError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    Malformed,
    Unroutable,
    OverLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    NotOpen,
    Invalid,
    QueueFull,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datagram {
    pub destination: SocketAddr,
    pub contents: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerEvent {
    Open,
    Message(Vec<u8>),
    Closed(DisconnectReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Handshaking { deadline: Instant },
    Open,
    Draining { deadline: Instant },
    Closed,
}

pub struct PeerSetup<'a> {
    pub offer: &'a Offer,
    pub ice: &'a IceCredentials,
    pub certificate: &'a DtlsCert,
    pub local: &'a [SocketAddr],
    pub limits: PeerLimits,
}

pub struct Peer {
    rtc: Rtc,
    state: State,
    limits: PeerLimits,
    ufrag: String,
    local: Vec<SocketAddr>,
    known_sources: Vec<SocketAddr>,
    extra_sources: Vec<SocketAddr>,
    mapped: Vec<SocketAddr>,
    reliable: Option<ChannelId>,
    unreliable: Option<ChannelId>,
    reassembler: Reassembler,
    send_limits: FramingLimits,
    pending: VecDeque<Vec<u8>>,
    pending_bytes: usize,
    early: VecDeque<Vec<u8>>,
    early_bytes: usize,
    remote: Option<SocketAddr>,
    transmits: VecDeque<Datagram>,
    events: VecDeque<PeerEvent>,
    rtc_timeout: Option<Instant>,
    misbehaved: bool,
}

impl fmt::Debug for Peer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Peer")
            .field("state", &self.state)
            .field("ufrag", &self.ufrag)
            .field("remote", &self.remote)
            .field("pending_bytes", &self.pending_bytes)
            .finish_non_exhaustive()
    }
}

impl Peer {
    pub fn new(setup: PeerSetup<'_>, now: Instant) -> Result<(Self, Vec<Candidate>), PeerError> {
        if setup.local.is_empty() {
            return Err(PeerError::NoLocalAddress);
        }
        if setup.local.len() > MAX_ANSWER_CANDIDATES {
            return Err(PeerError::TooManyLocalAddresses);
        }
        catch_unwind(AssertUnwindSafe(|| Self::build(setup, now)))
            .unwrap_or(Err(PeerError::Panicked))
    }

    fn build(setup: PeerSetup<'_>, now: Instant) -> Result<(Self, Vec<Candidate>), PeerError> {
        let offer = setup.offer;
        let rtc = RtcConfig::new()
            .set_local_ice_credentials(IceCreds {
                ufrag: setup.ice.ufrag.clone(),
                pass: setup.ice.pwd.clone(),
            })
            .set_dtls_cert(setup.certificate.clone())
            .set_sctp_max_message_size(OUR_MAX_MESSAGE_SIZE)
            .build(now);
        let max_frame = usize::try_from(offer.max_message_size)
            .unwrap_or(MAX_SEND_FRAME)
            .min(MAX_SEND_FRAME);
        let send_limits = FramingLimits::new(max_frame, setup.limits.framing.max_message())
            .map_err(|_| PeerError::Setup)?;
        let mut peer = Self {
            rtc,
            state: State::Handshaking {
                deadline: now
                    .checked_add(setup.limits.handshake_timeout)
                    .unwrap_or(now),
            },
            limits: setup.limits,
            ufrag: setup.ice.ufrag.clone(),
            local: Vec::with_capacity(setup.local.len()),
            known_sources: offer.candidates.iter().map(|c| c.address).collect(),
            extra_sources: Vec::new(),
            mapped: Vec::new(),
            reliable: None,
            unreliable: None,
            reassembler: Reassembler::new(setup.limits.framing),
            send_limits,
            pending: VecDeque::new(),
            pending_bytes: 0,
            early: VecDeque::new(),
            early_bytes: 0,
            remote: None,
            transmits: VecDeque::new(),
            events: VecDeque::new(),
            rtc_timeout: None,
            misbehaved: false,
        };

        let mut answer = Vec::with_capacity(setup.local.len());
        for &address in setup.local {
            let Ok(candidate) = RtcCandidate::host(address, "udp") else {
                continue;
            };
            let Some(added) = peer.rtc.add_local_candidate(candidate) else {
                continue;
            };
            let priority = added.prio();
            peer.local.push(address);
            let foundation = answer.len().saturating_add(1).to_string();
            answer.push(Candidate {
                foundation,
                priority,
                address,
                kind: CandidateKind::Host,
                related: None,
            });
        }
        if answer.is_empty() {
            return Err(PeerError::NoLocalAddress);
        }
        for c in &offer.candidates {
            let kind = match c.kind {
                CandidateKind::Host => RtcCandidateKind::Host,
                CandidateKind::ServerReflexive => RtcCandidateKind::ServerReflexive,
                CandidateKind::PeerReflexive => RtcCandidateKind::PeerReflexive,
            };
            peer.rtc.add_remote_candidate(RtcCandidate::from_parts(
                c.foundation.clone(),
                1,
                Protocol::Udp,
                c.priority,
                c.address,
                kind,
                c.related,
                None,
                None,
            ));
        }
        let mut api = peer.rtc.direct_api();
        api.set_ice_controlling(false);
        api.set_remote_ice_credentials(IceCreds {
            ufrag: offer.ice_ufrag.clone(),
            pass: offer.ice_pwd.clone(),
        });
        api.set_remote_fingerprint(RtcFingerprint {
            hash_func: FINGERPRINT_ALGORITHM.to_string(),
            bytes: offer.fingerprint.0.to_vec(),
        });
        api.start_dtls(true).map_err(|_| PeerError::Setup)?;
        api.start_sctp(true).map_err(|_| PeerError::Setup)?;
        peer.drain(now);
        if peer.state == State::Closed {
            return Err(PeerError::Setup);
        }
        Ok((peer, answer))
    }

    pub fn local_ufrag(&self) -> &str {
        &self.ufrag
    }

    pub fn remote_address(&self) -> Option<SocketAddr> {
        self.remote
    }

    pub fn is_open(&self) -> bool {
        self.state == State::Open
    }

    pub fn is_closed(&self) -> bool {
        self.state == State::Closed
    }

    pub fn is_finished(&self) -> bool {
        self.state == State::Closed && self.transmits.is_empty() && self.events.is_empty()
    }

    pub fn queued_bytes(&self) -> usize {
        self.pending_bytes
    }

    pub fn misbehaved(&self) -> bool {
        self.misbehaved
    }

    pub fn handle_input(
        &mut self,
        source: SocketAddr,
        datagram: &[u8],
        now: Instant,
    ) -> Result<(), Rejected> {
        if self.state == State::Closed {
            return Ok(());
        }
        if datagram.len() > stun::MAX_DATAGRAM {
            return Err(Rejected::Malformed);
        }
        match stun::kind(datagram) {
            Kind::Stun => {
                let info = stun::inspect(datagram).ok_or(Rejected::Malformed)?;
                match info.class {
                    Class::Request => {
                        if info.local_ufrag() != Some(self.ufrag.as_bytes()) {
                            return Err(Rejected::Unroutable);
                        }
                        if !self.admit_source(source) {
                            return Err(Rejected::OverLimit);
                        }
                    }
                    Class::Success | Class::Error => {
                        if let Some(mapped) = info.mapped
                            && !self.admit_mapped(mapped)
                        {
                            return Err(Rejected::OverLimit);
                        }
                    }
                }
            }
            Kind::Dtls => {}
            Kind::Other => return Err(Rejected::Malformed),
        }
        let destination = self.local_for(source).ok_or(Rejected::Unroutable)?;
        let receive = Receive::new(Protocol::Udp, source, destination, datagram)
            .map_err(|_| Rejected::Malformed)?;
        self.guarded(|peer| {
            if peer.rtc.handle_input(Input::Receive(now, receive)).is_err() {
                peer.finish(DisconnectReason::ProtocolError);
                return;
            }
            peer.drain(now);
            peer.after_mutation(now);
        });
        Ok(())
    }

    pub fn handle_timeout(&mut self, now: Instant) {
        if self.state == State::Closed {
            return;
        }
        self.guarded(|peer| {
            if peer.rtc.handle_input(Input::Timeout(now)).is_err() {
                peer.finish(DisconnectReason::ProtocolError);
                return;
            }
            peer.drain(now);
            peer.after_mutation(now);
        });
    }

    pub fn send(&mut self, message: &[u8], now: Instant) -> Result<(), SendError> {
        if self.state != State::Open {
            return Err(SendError::NotOpen);
        }
        self.enqueue(message)?;
        self.guarded(|peer| peer.after_mutation(now));
        Ok(())
    }

    pub fn close(&mut self, farewell: Option<&[u8]>, now: Instant) {
        match self.state {
            State::Closed | State::Draining { .. } => return,
            State::Open => {
                if let Some(message) = farewell {
                    let _ = self.enqueue(message);
                }
            }
            State::Handshaking { .. } => {}
        }
        self.events.clear();
        self.state = State::Draining {
            deadline: now.checked_add(self.limits.close_timeout).unwrap_or(now),
        };
        self.guarded(|peer| peer.after_mutation(now));
    }

    pub fn abort(&mut self) {
        self.state = State::Closed;
        self.rtc.disconnect();
        self.transmits.clear();
        self.events.clear();
        self.pending.clear();
        self.pending_bytes = 0;
    }

    pub fn poll_transmit(&mut self) -> Option<Datagram> {
        self.transmits.pop_front()
    }

    pub fn poll_event(&mut self) -> Option<PeerEvent> {
        self.events.pop_front()
    }

    pub fn poll_timeout(&self) -> Option<Instant> {
        let deadline = match self.state {
            State::Closed => return None,
            State::Open => None,
            State::Handshaking { deadline } | State::Draining { deadline } => Some(deadline),
        };
        match (self.rtc_timeout, deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn guarded(&mut self, f: impl FnOnce(&mut Self)) {
        if catch_unwind(AssertUnwindSafe(|| f(self))).is_err() {
            self.transmits.clear();
            self.finish(DisconnectReason::ProtocolError);
        }
    }

    fn admit_source(&mut self, source: SocketAddr) -> bool {
        if self.known_sources.contains(&source) || self.extra_sources.contains(&source) {
            return true;
        }
        if self.extra_sources.len() >= self.limits.max_extra_sources {
            return false;
        }
        self.extra_sources.push(source);
        true
    }

    fn admit_mapped(&mut self, mapped: SocketAddr) -> bool {
        if self.mapped.contains(&mapped) {
            return true;
        }
        if self.mapped.len() >= self.limits.max_mapped_addresses {
            return false;
        }
        self.mapped.push(mapped);
        true
    }

    fn local_for(&self, source: SocketAddr) -> Option<SocketAddr> {
        self.local
            .iter()
            .copied()
            .find(|l| l.is_ipv4() == source.is_ipv4())
    }

    fn enqueue(&mut self, message: &[u8]) -> Result<(), SendError> {
        let frames =
            framing::fragments(message, &self.send_limits).map_err(|_| SendError::Invalid)?;
        let total = frames.len().saturating_add(message.len());
        if self.pending_bytes.saturating_add(total) > self.limits.max_send_queue {
            return Err(SendError::QueueFull);
        }
        for fragment in frames {
            self.pending.push_back(fragment.to_frame());
        }
        self.pending_bytes = self.pending_bytes.saturating_add(total);
        Ok(())
    }

    fn after_mutation(&mut self, now: Instant) {
        self.flush(now);
        match self.state {
            State::Handshaking { deadline } if now >= deadline => {
                self.finish(DisconnectReason::TimedOut);
            }
            State::Draining { deadline } => {
                let flushed = self.pending.is_empty()
                    && self
                        .reliable
                        .and_then(|id| self.rtc.channel(id))
                        .is_none_or(|mut channel| channel.buffered_amount() == 0);
                if flushed || now >= deadline {
                    if self.rtc.close().is_ok() {
                        self.drain(now);
                    }
                    self.rtc.disconnect();
                    self.state = State::Closed;
                    self.events.clear();
                }
            }
            _ => {}
        }
    }

    fn flush(&mut self, now: Instant) {
        if !matches!(self.state, State::Open | State::Draining { .. }) {
            return;
        }
        let Some(id) = self.reliable else {
            return;
        };
        while let Some(frame) = self.pending.front() {
            let Some(mut channel) = self.rtc.channel(id) else {
                self.pending.clear();
                self.pending_bytes = 0;
                return;
            };
            let len = frame.len();
            match channel.write(true, frame) {
                Ok(true) => {
                    self.pending.pop_front();
                    self.pending_bytes = self.pending_bytes.saturating_sub(len);
                    self.drain(now);
                    if self.state == State::Closed {
                        return;
                    }
                }
                Ok(false) => return,
                Err(_) => {
                    self.finish(DisconnectReason::ProtocolError);
                    return;
                }
            }
        }
    }

    fn drain(&mut self, now: Instant) {
        for _ in 0..MAX_DRAIN_STEPS {
            if self.state == State::Closed {
                return;
            }
            match self.rtc.poll_output() {
                Ok(Output::Timeout(t)) => {
                    self.rtc_timeout = Some(t);
                    return;
                }
                Ok(Output::Transmit(t)) => {
                    let contents: Vec<u8> = t.contents.into();
                    if stun::kind(&contents) == Kind::Dtls {
                        self.remote = Some(t.destination);
                    }
                    self.transmits.push_back(Datagram {
                        destination: t.destination,
                        contents,
                    });
                }
                Ok(Output::Event(event)) => self.on_event(event, now),
                Err(_) => {
                    self.finish(DisconnectReason::ProtocolError);
                    return;
                }
            }
        }
        self.finish(DisconnectReason::Overloaded);
    }

    fn on_event(&mut self, event: Event, now: Instant) {
        let draining = matches!(self.state, State::Draining { .. });
        match event {
            Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                self.finish(DisconnectReason::TimedOut);
            }
            Event::Closed => self.finish(DisconnectReason::Closed),
            Event::ChannelOpen(id, label) if !draining => self.on_channel_open(id, &label, now),
            Event::ChannelData(data) if !draining => self.on_channel_data(data.id, &data.data),
            Event::ChannelClose(id) if Some(id) == self.reliable || Some(id) == self.unreliable => {
                self.finish(DisconnectReason::Closed);
            }
            _ => {}
        }
    }

    fn on_channel_open(&mut self, id: ChannelId, label: &str, now: Instant) {
        let config = self.rtc.channel(id).and_then(|c| c.config().cloned());
        let Some(config) = config else {
            self.finish(DisconnectReason::ProtocolError);
            return;
        };
        let accepted = config.protocol.is_empty()
            && config.negotiated.is_none()
            && match label {
                RELIABLE_LABEL => {
                    self.reliable.is_none()
                        && config.ordered
                        && config.reliability == Reliability::Reliable
                }
                UNRELIABLE_LABEL => {
                    self.unreliable.is_none()
                        && !config.ordered
                        && config.reliability == Reliability::MaxRetransmits { retransmits: 0 }
                }
                _ => false,
            };
        if !accepted {
            self.violation();
            return;
        }
        if label == RELIABLE_LABEL {
            self.reliable = Some(id);
        } else {
            self.unreliable = Some(id);
        }
        if self.reliable.is_some()
            && self.unreliable.is_some()
            && matches!(self.state, State::Handshaking { .. })
        {
            self.state = State::Open;
            self.events.push_back(PeerEvent::Open);
            self.early_bytes = 0;
            while let Some(message) = self.early.pop_front() {
                self.events.push_back(PeerEvent::Message(message));
            }
            self.flush(now);
        }
    }

    fn on_channel_data(&mut self, id: ChannelId, data: &[u8]) {
        let message = if Some(id) == self.reliable {
            match self.reassembler.push(data) {
                Ok(Some(message)) => message.into_owned(),
                Ok(None) => return,
                Err(_) => {
                    self.violation();
                    return;
                }
            }
        } else if Some(id) == self.unreliable {
            match framing::unreliable_payload(data, &self.limits.framing) {
                Ok(payload) => payload.to_vec(),
                Err(_) => {
                    self.violation();
                    return;
                }
            }
        } else {
            return;
        };
        match self.state {
            State::Open => self.events.push_back(PeerEvent::Message(message)),
            State::Handshaking { .. } => {
                let bytes = self.early_bytes.saturating_add(message.len());
                if self.early.len() >= self.limits.max_early_messages
                    || bytes > self.limits.framing.max_message()
                {
                    self.violation();
                    return;
                }
                self.early_bytes = bytes;
                self.early.push_back(message);
            }
            State::Draining { .. } | State::Closed => {}
        }
    }

    fn violation(&mut self) {
        if self.state != State::Closed {
            self.misbehaved = true;
        }
        self.finish(DisconnectReason::ProtocolError);
    }

    fn finish(&mut self, reason: DisconnectReason) {
        if self.state == State::Closed {
            return;
        }
        let report = !matches!(self.state, State::Draining { .. });
        self.state = State::Closed;
        self.rtc.disconnect();
        self.pending.clear();
        self.pending_bytes = 0;
        self.early.clear();
        if report {
            self.events.push_back(PeerEvent::Closed(reason));
        }
    }
}
