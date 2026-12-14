use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn seeded(salt: u64) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        Self((nanos ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15)) | 1)
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        (self.next() % n as u64) as usize
    }

    pub fn fill(&mut self, out: &mut [u8]) {
        for chunk in out.chunks_mut(8) {
            let bytes = self.next().to_le_bytes();
            for (dst, src) in chunk.iter_mut().zip(bytes) {
                *dst = src;
            }
        }
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        let mut out = vec![0; len];
        self.fill(&mut out);
        out
    }

    pub fn hex(&mut self, len: usize) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        (0..len)
            .map(|_| char::from(DIGITS.get(self.below(16)).copied().unwrap_or(b'0')))
            .collect()
    }
}

pub struct Pacer {
    start: Instant,
    interval: Duration,
    sent: u64,
}

impl Pacer {
    pub fn new(per_second: u32) -> Self {
        Self {
            start: Instant::now(),
            interval: Duration::from_secs(1) / per_second.max(1),
            sent: 0,
        }
    }

    pub fn wait(&mut self) {
        let due = self.start
            + self
                .interval
                .saturating_mul(u32::try_from(self.sent).unwrap_or(u32::MAX));
        self.sent += 1;
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Tally(Arc<Mutex<BTreeMap<String, u64>>>);

impl Tally {
    pub fn add(&self, key: impl Into<String>, n: u64) {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = map.entry(key.into()).or_insert(0);
        *slot = slot.saturating_add(n);
    }

    pub fn bump(&self, key: impl Into<String>) {
        self.add(key, 1);
    }

    pub fn print(&self, title: &str) {
        let map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        println!("{title}:");
        if map.is_empty() {
            println!("  (nothing)");
        }
        for (key, n) in map.iter() {
            println!("  {key:<44} {n}");
        }
    }
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_stays_in_range() {
        let mut rng = Rng::seeded(7);
        assert!((0..1000).all(|_| rng.below(10) < 10));
        assert_eq!(rng.below(0), 0);
        assert_eq!(rng.bytes(13).len(), 13);
        assert!(rng.hex(16).chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn tally_adds_up() {
        let t = Tally::default();
        t.bump("a");
        t.add("a", 2);
        let map = t.0.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(map.get("a"), Some(&3));
    }
}
