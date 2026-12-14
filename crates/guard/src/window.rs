use std::time::Duration;

pub const WINDOW_CAPACITY: usize = 32;

const NANOS_PER_SECOND: u128 = 1_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventWindow {
    times: [Duration; WINDOW_CAPACITY],
    next: usize,
    len: usize,
}

impl Default for EventWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl EventWindow {
    pub const fn new() -> Self {
        Self {
            times: [Duration::ZERO; WINDOW_CAPACITY],
            next: 0,
            len: 0,
        }
    }

    pub fn record(&mut self, now: Duration, window: Duration) -> u32 {
        if let Some(slot) = self.times.get_mut(self.next) {
            *slot = now;
        }
        self.next = (self.next + 1) % WINDOW_CAPACITY;
        self.len = (self.len + 1).min(WINDOW_CAPACITY);
        self.count(now, window)
    }

    pub fn count(&self, now: Duration, window: Duration) -> u32 {
        let mut n = 0;
        for i in 0..self.len {
            let index = (self.next + WINDOW_CAPACITY - 1 - i) % WINDOW_CAPACITY;
            if self
                .times
                .get(index)
                .is_some_and(|&t| now.saturating_sub(t) <= window)
            {
                n += 1;
            }
        }
        n
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenBucket {
    scaled_tokens: u128,
    last: Duration,
    per_second: u32,
    burst: u32,
}

impl TokenBucket {
    pub fn new(per_second: u32, burst: u32, now: Duration) -> Self {
        Self {
            scaled_tokens: u128::from(burst).saturating_mul(NANOS_PER_SECOND),
            last: now,
            per_second,
            burst,
        }
    }

    fn refill(&mut self, now: Duration) {
        let elapsed = now.saturating_sub(self.last).as_nanos();
        self.last = self.last.max(now);
        let cap = u128::from(self.burst).saturating_mul(NANOS_PER_SECOND);
        let added = elapsed.saturating_mul(u128::from(self.per_second));
        self.scaled_tokens = self.scaled_tokens.saturating_add(added).min(cap);
    }

    pub fn available(&mut self, now: Duration) -> u64 {
        self.refill(now);
        u64::try_from(self.scaled_tokens / NANOS_PER_SECOND).unwrap_or(u64::MAX)
    }

    pub fn spend(&mut self, now: Duration, count: u64) {
        self.refill(now);
        let cost = u128::from(count).saturating_mul(NANOS_PER_SECOND);
        self.scaled_tokens = self.scaled_tokens.saturating_sub(cost);
    }

    pub fn take(&mut self, now: Duration, count: u32) -> bool {
        self.refill(now);
        let cost = u128::from(count).saturating_mul(NANOS_PER_SECOND);
        if self.scaled_tokens >= cost {
            self.scaled_tokens -= cost;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn window_counts_only_recent_events() {
        let mut w = EventWindow::new();
        let window = Duration::from_secs(1);
        assert_eq!(w.record(Duration::ZERO, window), 1);
        assert_eq!(w.record(500 * MS, window), 2);
        assert_eq!(w.record(1200 * MS, window), 2);
        assert_eq!(w.count(3000 * MS, window), 0);
        w.clear();
        assert_eq!(w.count(1200 * MS, window), 0);
    }

    #[test]
    fn window_keeps_the_last_events_only() {
        let mut w = EventWindow::new();
        let window = Duration::from_secs(60);
        for i in 0..(WINDOW_CAPACITY as u64 * 3) {
            w.record(Duration::from_millis(i), window);
        }
        assert_eq!(
            w.count(Duration::from_secs(1), window),
            WINDOW_CAPACITY as u32
        );
    }

    #[test]
    fn window_tolerates_a_clock_going_back() {
        let mut w = EventWindow::new();
        w.record(Duration::from_secs(10), Duration::from_secs(1));
        assert_eq!(w.count(Duration::ZERO, Duration::from_secs(1)), 1);
    }

    #[test]
    fn bucket_refills_at_its_rate_up_to_its_burst() {
        let mut b = TokenBucket::new(10, 3, Duration::ZERO);
        assert!(b.take(Duration::ZERO, 3));
        assert!(!b.take(Duration::ZERO, 1));
        assert!(!b.take(99 * MS, 1));
        assert!(b.take(100 * MS, 1));
        assert!(b.take(Duration::from_secs(100), 3));
        assert!(!b.take(Duration::from_secs(100), 1));
        assert!(!b.take(Duration::from_secs(50), 1));
        assert!(!b.take(Duration::MAX, u32::MAX));
        assert!(b.take(Duration::MAX, 3));
    }

    #[test]
    fn bucket_reports_and_spends_whole_tokens() {
        let mut b = TokenBucket::new(1000, 4096, Duration::ZERO);
        assert_eq!(b.available(Duration::ZERO), 4096);
        b.spend(Duration::ZERO, 4000);
        assert_eq!(b.available(Duration::ZERO), 96);
        b.spend(Duration::ZERO, u64::MAX);
        assert_eq!(b.available(Duration::ZERO), 0);
        assert_eq!(b.available(Duration::from_millis(1500)), 1500);
        assert_eq!(b.available(Duration::from_secs(60)), 4096);
    }

    #[test]
    fn bucket_does_not_lose_sub_millisecond_refills() {
        let mut b = TokenBucket::new(1000, 1, Duration::ZERO);
        assert!(b.take(Duration::ZERO, 1));
        let mut now = Duration::ZERO;
        let mut taken = 0;
        for _ in 0..10_000 {
            now += Duration::from_micros(100);
            if b.take(now, 1) {
                taken += 1;
            }
        }
        assert_eq!(taken, 1000);
    }
}
