use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use super::stun::{self, Class, Kind, TransactionId};
use crate::session::SessionId;

pub const DEFAULT_MAX_ADDRESSES_PER_PEER: usize = 4;
pub const DEFAULT_MAX_TRANSACTIONS: usize = 65_536;
pub const DEFAULT_TRANSACTION_TTL: Duration = Duration::from_secs(16);
pub const DEFAULT_MAX_TOMBSTONES: usize = 16_384;
pub const DEFAULT_TOMBSTONE_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DemuxLimits {
    pub max_addresses_per_peer: usize,
    pub max_transactions: usize,
    pub transaction_ttl: Duration,
    pub max_tombstones: usize,
    pub tombstone_ttl: Duration,
}

impl Default for DemuxLimits {
    fn default() -> Self {
        Self {
            max_addresses_per_peer: DEFAULT_MAX_ADDRESSES_PER_PEER,
            max_transactions: DEFAULT_MAX_TRANSACTIONS,
            transaction_ttl: DEFAULT_TRANSACTION_TTL,
            max_tombstones: DEFAULT_MAX_TOMBSTONES,
            tombstone_ttl: DEFAULT_TOMBSTONE_TTL,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Peer(SessionId),
    Ignore,
    Strike,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Tomb {
    Ufrag(String),
    Address(SocketAddr),
}

#[derive(Debug, Clone, Copy)]
struct Transaction {
    session: SessionId,
    destination: SocketAddr,
    expires: Instant,
}

#[derive(Debug)]
pub struct Demux {
    limits: DemuxLimits,
    by_ufrag: HashMap<String, SessionId>,
    by_address: HashMap<SocketAddr, SessionId>,
    addresses: HashMap<SessionId, Vec<SocketAddr>>,
    transactions: HashMap<TransactionId, Transaction>,
    transaction_order: VecDeque<(Instant, TransactionId)>,
    tombs: HashMap<Tomb, Instant>,
    tomb_order: VecDeque<(Instant, Tomb)>,
}

impl Demux {
    pub fn new(limits: DemuxLimits) -> Self {
        Self {
            limits,
            by_ufrag: HashMap::new(),
            by_address: HashMap::new(),
            addresses: HashMap::new(),
            transactions: HashMap::new(),
            transaction_order: VecDeque::new(),
            tombs: HashMap::new(),
            tomb_order: VecDeque::new(),
        }
    }

    pub fn peers(&self) -> usize {
        self.by_ufrag.len()
    }

    pub fn transactions(&self) -> usize {
        self.transactions.len()
    }

    pub fn tombstones(&self) -> usize {
        self.tombs.len()
    }

    pub fn addresses_of(&self, session: SessionId) -> &[SocketAddr] {
        self.addresses.get(&session).map_or(&[], Vec::as_slice)
    }

    pub fn insert(&mut self, session: SessionId, ufrag: &str) -> bool {
        if self.by_ufrag.contains_key(ufrag) {
            return false;
        }
        self.by_ufrag.insert(ufrag.to_string(), session);
        self.tombs.remove(&Tomb::Ufrag(ufrag.to_string()));
        true
    }

    pub fn remove(&mut self, session: SessionId, ufrag: &str, now: Instant) {
        if self.by_ufrag.get(ufrag) == Some(&session) {
            self.by_ufrag.remove(ufrag);
            self.bury(Tomb::Ufrag(ufrag.to_string()), now);
        }
        for address in self.addresses.remove(&session).unwrap_or_default() {
            if self.by_address.get(&address) == Some(&session) {
                self.by_address.remove(&address);
                self.bury(Tomb::Address(address), now);
            }
        }
    }

    pub fn route(&mut self, source: SocketAddr, datagram: &[u8], now: Instant) -> Route {
        self.expire(now);
        if datagram.is_empty() || datagram.len() > stun::MAX_DATAGRAM {
            return Route::Strike;
        }
        let found = match stun::kind(datagram) {
            Kind::Stun => match stun::inspect(datagram) {
                Some(info) if info.class == Class::Request => {
                    let ufrag = info.local_ufrag().and_then(|u| std::str::from_utf8(u).ok());
                    match ufrag {
                        Some(u) => match self.by_ufrag.get(u) {
                            Some(&session) => return Route::Peer(session),
                            None if self.tombs.contains_key(&Tomb::Ufrag(u.to_string())) => {
                                return Route::Ignore;
                            }
                            None => None,
                        },
                        None => None,
                    }
                }
                Some(info) => self
                    .transactions
                    .get(&info.transaction)
                    .filter(|t| t.destination == source)
                    .map(|t| t.session),
                None => None,
            },
            Kind::Dtls => self.by_address.get(&source).copied(),
            Kind::Other => None,
        };
        match found {
            Some(session) => Route::Peer(session),
            None if self.tombs.contains_key(&Tomb::Address(source)) => Route::Ignore,
            None => Route::Strike,
        }
    }

    pub fn on_transmit(
        &mut self,
        session: SessionId,
        destination: SocketAddr,
        datagram: &[u8],
        now: Instant,
    ) {
        match stun::kind(datagram) {
            Kind::Stun => match stun::inspect(datagram).map(|i| (i.class, i.transaction)) {
                Some((Class::Request, transaction)) => {
                    self.record(session, destination, transaction, now);
                }
                Some((Class::Success, _)) => self.register(session, destination),
                _ => {}
            },
            Kind::Dtls => self.register(session, destination),
            Kind::Other => {}
        }
    }

    fn record(
        &mut self,
        session: SessionId,
        destination: SocketAddr,
        transaction: TransactionId,
        now: Instant,
    ) {
        self.expire(now);
        let known = self.transactions.contains_key(&transaction);
        if !known && self.transactions.len() >= self.limits.max_transactions {
            return;
        }
        if self.transaction_order.len() >= self.limits.max_transactions.saturating_mul(2) {
            return;
        }
        let expires = now.checked_add(self.limits.transaction_ttl).unwrap_or(now);
        self.transactions.insert(
            transaction,
            Transaction {
                session,
                destination,
                expires,
            },
        );
        self.transaction_order.push_back((expires, transaction));
    }

    fn register(&mut self, session: SessionId, destination: SocketAddr) {
        if self.by_address.contains_key(&destination) {
            return;
        }
        let owned = self.addresses.entry(session).or_default();
        if owned.len() >= self.limits.max_addresses_per_peer {
            return;
        }
        owned.push(destination);
        self.by_address.insert(destination, session);
        self.tombs.remove(&Tomb::Address(destination));
    }

    fn bury(&mut self, tomb: Tomb, now: Instant) {
        self.expire(now);
        if self.tombs.len() >= self.limits.max_tombstones
            || self.tomb_order.len() >= self.limits.max_tombstones.saturating_mul(2)
        {
            return;
        }
        let expires = now.checked_add(self.limits.tombstone_ttl).unwrap_or(now);
        self.tombs.insert(tomb.clone(), expires);
        self.tomb_order.push_back((expires, tomb));
    }

    fn expire(&mut self, now: Instant) {
        while let Some(&(expires, transaction)) = self.transaction_order.front() {
            if expires > now {
                break;
            }
            self.transaction_order.pop_front();
            if self
                .transactions
                .get(&transaction)
                .is_some_and(|t| t.expires <= now)
            {
                self.transactions.remove(&transaction);
            }
        }
        while let Some((expires, _)) = self.tomb_order.front() {
            if *expires > now {
                break;
            }
            if let Some((_, tomb)) = self.tomb_order.pop_front()
                && self.tombs.get(&tomb).is_some_and(|&e| e <= now)
            {
                self.tombs.remove(&tomb);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nethernet::stun::{HEADER_LEN, MAGIC_COOKIE};

    fn stun(message_type: u16, transaction: u8, username: Option<&[u8]>) -> Vec<u8> {
        let mut body = Vec::new();
        if let Some(u) = username {
            body.extend_from_slice(&0x0006u16.to_be_bytes());
            body.extend_from_slice(&u16::try_from(u.len()).unwrap_or(0).to_be_bytes());
            body.extend_from_slice(u);
            while body.len() % 4 != 0 {
                body.push(0);
            }
        }
        let mut out = message_type.to_be_bytes().to_vec();
        out.extend_from_slice(&u16::try_from(body.len()).unwrap_or(0).to_be_bytes());
        out.extend_from_slice(&MAGIC_COOKIE);
        out.extend_from_slice(&[transaction; 12]);
        out.extend_from_slice(&body);
        assert!(out.len() >= HEADER_LEN);
        out
    }

    fn addr(last: u8, port: u16) -> SocketAddr {
        SocketAddr::from(([198, 51, 100, last], port))
    }

    const A: SessionId = SessionId::from_raw(1);
    const B: SessionId = SessionId::from_raw(2);

    #[test]
    fn routes_requests_by_ufrag() {
        let now = Instant::now();
        let mut d = Demux::new(DemuxLimits::default());
        assert!(d.insert(A, "aaaa"));
        assert!(!d.insert(B, "aaaa"));
        assert!(d.insert(B, "bbbb"));
        let req = stun(0x0001, 1, Some(b"bbbb:client"));
        assert_eq!(d.route(addr(1, 5000), &req, now), Route::Peer(B));
        let unknown = stun(0x0001, 1, Some(b"cccc:client"));
        assert_eq!(d.route(addr(1, 5000), &unknown, now), Route::Strike);
        assert_eq!(
            d.route(addr(1, 5000), &[0x80, 0x60, 0, 0], now),
            Route::Strike
        );
        assert_eq!(d.route(addr(1, 5000), &[], now), Route::Strike);
        assert_eq!(d.route(addr(1, 5000), &[0; 1501], now), Route::Strike);
    }

    #[test]
    fn routes_responses_by_transaction_and_source() {
        let now = Instant::now();
        let mut d = Demux::new(DemuxLimits::default());
        d.insert(A, "aaaa");
        d.on_transmit(
            A,
            addr(1, 5000),
            &stun(0x0001, 9, Some(b"client:aaaa")),
            now,
        );
        let response = stun(0x0101, 9, None);
        assert_eq!(d.route(addr(1, 5000), &response, now), Route::Peer(A));
        assert_eq!(d.route(addr(2, 5000), &response, now), Route::Strike);
        let later = now + DEFAULT_TRANSACTION_TTL;
        assert_eq!(d.route(addr(1, 5000), &response, later), Route::Strike);
        assert_eq!(d.transactions(), 0);
    }

    #[test]
    fn dtls_needs_a_validated_address() {
        let now = Instant::now();
        let mut d = Demux::new(DemuxLimits {
            max_addresses_per_peer: 2,
            ..DemuxLimits::default()
        });
        d.insert(A, "aaaa");
        d.insert(B, "bbbb");
        let record = [22u8, 0xFE, 0xFD, 0, 0];
        assert_eq!(d.route(addr(1, 1), &record, now), Route::Strike);
        d.on_transmit(A, addr(1, 1), &stun(0x0101, 3, None), now);
        d.on_transmit(A, addr(1, 2), &record, now);
        d.on_transmit(A, addr(1, 3), &record, now);
        d.on_transmit(B, addr(1, 1), &record, now);
        assert_eq!(d.route(addr(1, 1), &record, now), Route::Peer(A));
        assert_eq!(d.route(addr(1, 2), &record, now), Route::Peer(A));
        assert_eq!(d.route(addr(1, 3), &record, now), Route::Strike);
        assert_eq!(d.addresses_of(A).len(), 2);
        assert!(d.addresses_of(B).is_empty());
    }

    #[test]
    fn removed_peers_leave_bounded_tombstones() {
        let now = Instant::now();
        let mut d = Demux::new(DemuxLimits {
            max_tombstones: 2,
            ..DemuxLimits::default()
        });
        d.insert(A, "aaaa");
        let record = [23u8, 0xFE, 0xFD];
        d.on_transmit(A, addr(1, 1), &record, now);
        d.on_transmit(A, addr(1, 2), &record, now);
        d.remove(A, "aaaa", now);
        assert_eq!(d.peers(), 0);
        assert_eq!(d.tombstones(), 2);
        let req = stun(0x0001, 1, Some(b"aaaa:client"));
        assert_eq!(d.route(addr(1, 1), &record, now), Route::Ignore);
        assert_eq!(d.route(addr(1, 2), &record, now), Route::Strike);
        assert_eq!(d.route(addr(1, 9), &req, now), Route::Ignore);
        let later = now + DEFAULT_TOMBSTONE_TTL;
        assert_eq!(d.route(addr(1, 1), &record, later), Route::Strike);
        assert_eq!(d.tombstones(), 0);
    }

    #[test]
    fn transaction_table_is_bounded() {
        let now = Instant::now();
        let mut d = Demux::new(DemuxLimits {
            max_transactions: 2,
            ..DemuxLimits::default()
        });
        for t in 0..5u8 {
            d.on_transmit(A, addr(1, 1), &stun(0x0001, t, Some(b"c:a")), now);
        }
        assert_eq!(d.transactions(), 2);
        let later = now + DEFAULT_TRANSACTION_TTL;
        d.on_transmit(A, addr(1, 1), &stun(0x0001, 7, Some(b"c:a")), later);
        assert_eq!(d.transactions(), 1);
    }
}
