use std::collections::HashMap;
use std::fmt;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use super::http::StatusCode;

pub const DEFAULT_JOIN_RATE_PER_SEC: u32 = 1;
pub const DEFAULT_JOIN_BURST: u32 = 3;
pub const DEFAULT_HALF_OPEN_PER_IP: u32 = 2;
pub const DEFAULT_HALF_OPEN_TOTAL: usize = 128;
pub const DEFAULT_HALF_OPEN_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_MAX_TRACKED_ADDRESSES: usize = 65_536;
pub const IPV6_PREFIX_BYTES: usize = 8;
pub const PRUNE_INTERVAL: Duration = Duration::from_secs(1);

const MILLI: u64 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinLimits {
    pub rate_per_sec: u32,
    pub burst: u32,
    pub half_open_per_ip: u32,
    pub half_open_total: usize,
    pub half_open_timeout: Duration,
    pub max_tracked_addresses: usize,
}

impl Default for JoinLimits {
    fn default() -> Self {
        Self {
            rate_per_sec: DEFAULT_JOIN_RATE_PER_SEC,
            burst: DEFAULT_JOIN_BURST,
            half_open_per_ip: DEFAULT_HALF_OPEN_PER_IP,
            half_open_total: DEFAULT_HALF_OPEN_TOTAL,
            half_open_timeout: DEFAULT_HALF_OPEN_TIMEOUT,
            max_tracked_addresses: DEFAULT_MAX_TRACKED_ADDRESSES,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AddressKey {
    V4([u8; 4]),
    V6Prefix([u8; IPV6_PREFIX_BYTES]),
}

impl From<IpAddr> for AddressKey {
    fn from(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(v4) => Self::V4(v4.octets()),
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => Self::V4(v4.octets()),
                None => {
                    let mut prefix = [0u8; IPV6_PREFIX_BYTES];
                    prefix
                        .iter_mut()
                        .zip(v6.octets())
                        .for_each(|(dst, src)| *dst = src);
                    Self::V6Prefix(prefix)
                }
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    RateLimited,
    HalfOpenPerAddress,
    HalfOpenTotal,
    TooManyAddresses,
}

impl Refusal {
    pub fn status(self) -> StatusCode {
        match self {
            Self::RateLimited | Self::HalfOpenPerAddress => StatusCode::TooManyRequests,
            Self::HalfOpenTotal | Self::TooManyAddresses => StatusCode::ServiceUnavailable,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::RateLimited => "join rate exceeded for this address",
            Self::HalfOpenPerAddress => "too many half-open peers for this address",
            Self::HalfOpenTotal => "too many half-open peers",
            Self::TooManyAddresses => "too many tracked addresses",
        })
    }
}

impl std::error::Error for Refusal {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HalfOpenId(u64);

#[derive(Debug)]
struct Bucket {
    milli_tokens: u64,
    updated: Instant,
    half_open: u32,
}

#[derive(Debug)]
struct HalfOpen {
    key: AddressKey,
    deadline: Instant,
}

#[derive(Debug)]
pub struct JoinLimiter {
    limits: JoinLimits,
    buckets: HashMap<AddressKey, Bucket>,
    half_open: HashMap<HalfOpenId, HalfOpen>,
    next_id: u64,
    last_prune: Option<Instant>,
}

impl JoinLimiter {
    pub fn new(limits: JoinLimits) -> Self {
        Self {
            limits,
            buckets: HashMap::new(),
            half_open: HashMap::new(),
            next_id: 0,
            last_prune: None,
        }
    }

    pub fn limits(&self) -> &JoinLimits {
        &self.limits
    }

    pub fn half_open_count(&self) -> usize {
        self.half_open.len()
    }

    pub fn tracked_addresses(&self) -> usize {
        self.buckets.len()
    }

    fn capacity(&self) -> u64 {
        u64::from(self.limits.burst).saturating_mul(MILLI)
    }

    fn refill(limits: &JoinLimits, capacity: u64, bucket: &mut Bucket, now: Instant) {
        let elapsed = now.saturating_duration_since(bucket.updated);
        let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        let added = elapsed_ms.saturating_mul(u64::from(limits.rate_per_sec));
        bucket.milli_tokens = bucket.milli_tokens.saturating_add(added).min(capacity);
        if now > bucket.updated {
            bucket.updated = now;
        }
    }

    pub fn begin(&mut self, ip: IpAddr, now: Instant) -> Result<HalfOpenId, Refusal> {
        let key = AddressKey::from(ip);
        if !self.buckets.contains_key(&key)
            && self.buckets.len() >= self.limits.max_tracked_addresses
        {
            self.prune_throttled(now);
            if self.buckets.len() >= self.limits.max_tracked_addresses {
                return Err(Refusal::TooManyAddresses);
            }
        }
        let capacity = self.capacity();
        let limits = self.limits;
        let bucket = self.buckets.entry(key).or_insert(Bucket {
            milli_tokens: capacity,
            updated: now,
            half_open: 0,
        });
        Self::refill(&limits, capacity, bucket, now);
        if bucket.milli_tokens < MILLI {
            return Err(Refusal::RateLimited);
        }
        bucket.milli_tokens = bucket.milli_tokens.saturating_sub(MILLI);
        if bucket.half_open >= limits.half_open_per_ip {
            return Err(Refusal::HalfOpenPerAddress);
        }
        if self.half_open.len() >= limits.half_open_total {
            return Err(Refusal::HalfOpenTotal);
        }
        bucket.half_open = bucket.half_open.saturating_add(1);
        let id = HalfOpenId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        let deadline = now.checked_add(limits.half_open_timeout).unwrap_or(now);
        self.half_open.insert(id, HalfOpen { key, deadline });
        Ok(id)
    }

    pub fn release(&mut self, id: HalfOpenId) -> bool {
        let Some(entry) = self.half_open.remove(&id) else {
            return false;
        };
        if let Some(bucket) = self.buckets.get_mut(&entry.key) {
            bucket.half_open = bucket.half_open.saturating_sub(1);
        }
        true
    }

    pub fn expire(&mut self, now: Instant) -> Vec<HalfOpenId> {
        let expired: Vec<HalfOpenId> = self
            .half_open
            .iter()
            .filter(|(_, h)| h.deadline <= now)
            .map(|(&id, _)| id)
            .collect();
        for &id in &expired {
            self.release(id);
        }
        expired
    }

    pub fn prune(&mut self, now: Instant) {
        let capacity = self.capacity();
        let limits = self.limits;
        self.buckets.retain(|_, bucket| {
            Self::refill(&limits, capacity, bucket, now);
            bucket.half_open > 0 || bucket.milli_tokens < capacity
        });
        self.last_prune = Some(now);
    }

    fn prune_throttled(&mut self, now: Instant) {
        let due = self
            .last_prune
            .is_none_or(|last| now.saturating_duration_since(last) >= PRUNE_INTERVAL);
        if due {
            self.prune(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn v4(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, last))
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn burst_then_rate() -> TestResult {
        let t0 = Instant::now();
        let mut l = JoinLimiter::new(JoinLimits {
            half_open_per_ip: 100,
            ..JoinLimits::default()
        });
        for _ in 0..DEFAULT_JOIN_BURST {
            l.begin(v4(1), t0)?;
        }
        assert_eq!(l.begin(v4(1), t0), Err(Refusal::RateLimited));
        assert_eq!(l.begin(v4(1), t0 + ms(999)), Err(Refusal::RateLimited));
        assert!(l.begin(v4(1), t0 + ms(1999)).is_ok());
        assert_eq!(l.begin(v4(1), t0 + ms(1999)), Err(Refusal::RateLimited));
        assert!(l.begin(v4(1), t0 + ms(2000)).is_ok());
        assert!(l.begin(v4(2), t0).is_ok());
        Ok(())
    }

    #[test]
    fn clock_going_backwards_does_not_refill() -> TestResult {
        let t0 = Instant::now() + Duration::from_secs(60);
        let mut l = JoinLimiter::new(JoinLimits {
            half_open_per_ip: 100,
            ..JoinLimits::default()
        });
        for _ in 0..DEFAULT_JOIN_BURST {
            l.begin(v4(1), t0)?;
        }
        assert_eq!(
            l.begin(v4(1), t0 - Duration::from_secs(30)),
            Err(Refusal::RateLimited)
        );
        assert_eq!(l.begin(v4(1), t0 + ms(500)), Err(Refusal::RateLimited));
        Ok(())
    }

    #[test]
    fn half_open_caps() -> TestResult {
        let t0 = Instant::now();
        let mut l = JoinLimiter::new(JoinLimits {
            burst: 100,
            half_open_total: 3,
            ..JoinLimits::default()
        });
        let a = l.begin(v4(1), t0)?;
        l.begin(v4(1), t0)?;
        assert_eq!(l.begin(v4(1), t0), Err(Refusal::HalfOpenPerAddress));
        l.begin(v4(2), t0)?;
        assert_eq!(l.begin(v4(3), t0), Err(Refusal::HalfOpenTotal));
        assert!(l.release(a));
        assert!(!l.release(a));
        assert!(l.begin(v4(3), t0).is_ok());
        assert_eq!(l.half_open_count(), 3);
        Ok(())
    }

    #[test]
    fn half_open_expire() -> TestResult {
        let t0 = Instant::now();
        let mut l = JoinLimiter::new(JoinLimits::default());
        let a = l.begin(v4(1), t0)?;
        let b = l.begin(v4(2), t0 + ms(500))?;
        assert!(l.expire(t0 + DEFAULT_HALF_OPEN_TIMEOUT - ms(1)).is_empty());
        assert_eq!(l.expire(t0 + DEFAULT_HALF_OPEN_TIMEOUT), vec![a]);
        assert!(!l.release(a));
        assert_eq!(l.half_open_count(), 1);
        assert!(l.release(b));
        Ok(())
    }

    #[test]
    fn ipv6_is_keyed_by_prefix() -> TestResult {
        let t0 = Instant::now();
        let mut l = JoinLimiter::new(JoinLimits {
            half_open_per_ip: 100,
            ..JoinLimits::default()
        });
        for i in 0..DEFAULT_JOIN_BURST {
            let ip = IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 0, 0, 0, i as u16));
            l.begin(ip, t0)?;
        }
        let same_prefix = IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 0xffff, 1, 2, 3));
        assert_eq!(l.begin(same_prefix, t0), Err(Refusal::RateLimited));
        let other_prefix = IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 3, 0, 0, 0, 1));
        assert!(l.begin(other_prefix, t0).is_ok());
        let mapped = IpAddr::V6(Ipv4Addr::new(198, 51, 100, 1).to_ipv6_mapped());
        assert_eq!(AddressKey::from(mapped), AddressKey::from(v4(1)));
        Ok(())
    }

    #[test]
    fn address_table_is_bounded() -> TestResult {
        let t0 = Instant::now();
        let mut l = JoinLimiter::new(JoinLimits {
            max_tracked_addresses: 4,
            half_open_timeout: Duration::from_secs(1),
            ..JoinLimits::default()
        });
        let ids: Vec<HalfOpenId> = (0..4)
            .map(|i| l.begin(v4(i), t0))
            .collect::<Result<_, _>>()?;
        assert_eq!(l.begin(v4(9), t0), Err(Refusal::TooManyAddresses));
        for id in ids {
            l.release(id);
        }
        assert_eq!(l.begin(v4(9), t0 + ms(500)), Err(Refusal::TooManyAddresses));
        assert!(l.begin(v4(9), t0 + Duration::from_secs(5)).is_ok());
        assert_eq!(l.tracked_addresses(), 1);
        Ok(())
    }

    #[test]
    fn prune_keeps_active_entries() -> TestResult {
        let t0 = Instant::now();
        let mut l = JoinLimiter::new(JoinLimits::default());
        let held = l.begin(v4(1), t0)?;
        let done = l.begin(v4(2), t0)?;
        l.release(done);
        l.prune(t0 + Duration::from_secs(60));
        assert_eq!(l.tracked_addresses(), 1);
        l.release(held);
        l.prune(t0 + Duration::from_secs(61));
        assert_eq!(l.tracked_addresses(), 0);
        Ok(())
    }

    #[test]
    fn refusal_status() {
        assert_eq!(Refusal::RateLimited.status(), StatusCode::TooManyRequests);
        assert_eq!(
            Refusal::HalfOpenTotal.status(),
            StatusCode::ServiceUnavailable
        );
    }

    #[test]
    fn zero_limits_refuse_without_panic() {
        let t0 = Instant::now();
        let mut l = JoinLimiter::new(JoinLimits {
            rate_per_sec: 0,
            burst: 0,
            half_open_per_ip: 0,
            half_open_total: 0,
            half_open_timeout: Duration::MAX,
            max_tracked_addresses: 0,
        });
        assert_eq!(l.begin(v4(1), t0), Err(Refusal::TooManyAddresses));
    }
}
