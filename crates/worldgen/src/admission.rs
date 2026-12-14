use std::collections::HashMap;
use std::time::Duration;

use lesslands_world::{RequesterId, SourceBusy, Ticket};

use crate::settings::{MAX_REQUESTERS, Settings};

const NANOS_PER_SECOND: u128 = 1_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bucket {
    scaled: u128,
    last: Duration,
}

impl Bucket {
    fn full(burst: u32, now: Duration) -> Self {
        Self {
            scaled: u128::from(burst).saturating_mul(NANOS_PER_SECOND),
            last: now,
        }
    }

    fn take(&mut self, now: Duration, rate: u32, burst: u32) -> bool {
        let elapsed = now.saturating_sub(self.last).as_nanos();
        self.last = self.last.max(now);
        let cap = u128::from(burst).saturating_mul(NANOS_PER_SECOND);
        self.scaled = self
            .scaled
            .saturating_add(elapsed.saturating_mul(u128::from(rate)))
            .min(cap);
        if self.scaled >= NANOS_PER_SECOND {
            self.scaled -= NANOS_PER_SECOND;
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Account {
    bucket: Bucket,
    in_flight: u32,
}

#[derive(Debug, Clone)]
pub struct Admission {
    rate: u32,
    burst: u32,
    in_flight: u32,
    queue: usize,
    requesters: usize,
    accounts: HashMap<RequesterId, Account>,
    tickets: HashMap<Ticket, RequesterId>,
}

impl Admission {
    pub fn new(settings: &Settings) -> Self {
        let s = settings.sanitized();
        Self {
            rate: s.per_player_rate,
            burst: s.per_player_burst,
            in_flight: s.per_player_in_flight,
            queue: s.queue,
            requesters: MAX_REQUESTERS,
            accounts: HashMap::new(),
            tickets: HashMap::new(),
        }
    }

    pub fn with_requester_cap(mut self, cap: usize) -> Self {
        self.requesters = cap.clamp(1, MAX_REQUESTERS);
        self
    }

    pub fn admit(
        &mut self,
        requester: RequesterId,
        ticket: Ticket,
        now: Duration,
    ) -> Result<(), SourceBusy> {
        if self.tickets.contains_key(&ticket) {
            return Err(SourceBusy::Queue);
        }
        if self.tickets.len() >= self.queue {
            return Err(SourceBusy::Queue);
        }
        if !self.accounts.contains_key(&requester) && self.accounts.len() >= self.requesters {
            return Err(SourceBusy::Requesters);
        }
        let (rate, burst, limit) = (self.rate, self.burst, self.in_flight);
        let account = self.accounts.entry(requester).or_insert(Account {
            bucket: Bucket::full(burst, now),
            in_flight: 0,
        });
        if account.in_flight >= limit {
            return Err(SourceBusy::InFlight);
        }
        if !account.bucket.take(now, rate, burst) {
            return Err(SourceBusy::Rate);
        }
        account.in_flight += 1;
        self.tickets.insert(ticket, requester);
        Ok(())
    }

    pub fn settle(&mut self, ticket: Ticket) -> bool {
        let Some(requester) = self.tickets.remove(&ticket) else {
            return false;
        };
        if let Some(account) = self.accounts.get_mut(&requester) {
            account.in_flight = account.in_flight.saturating_sub(1);
        }
        true
    }

    pub fn release(&mut self, requester: RequesterId) -> bool {
        let known = self.accounts.remove(&requester).is_some();
        let before = self.tickets.len();
        self.tickets.retain(|_, owner| *owner != requester);
        known || self.tickets.len() != before
    }

    pub fn alive(&self) -> usize {
        self.tickets.len()
    }

    pub fn is_alive(&self, ticket: Ticket) -> bool {
        self.tickets.contains_key(&ticket)
    }

    pub fn in_flight(&self, requester: RequesterId) -> u32 {
        self.accounts.get(&requester).map_or(0, |a| a.in_flight)
    }

    pub fn requesters(&self) -> usize {
        self.accounts.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(rate: u32, burst: u32, in_flight: u32, queue: usize) -> Settings {
        Settings {
            per_player_rate: rate,
            per_player_burst: burst,
            per_player_in_flight: in_flight,
            queue,
            ..Settings::default()
        }
    }

    #[test]
    fn burst_then_rate() {
        let mut a = Admission::new(&settings(32, 64, 1000, 10_000));
        let p = RequesterId(1);
        let t0 = Duration::from_secs(5);
        for n in 0..64 {
            assert_eq!(a.admit(p, Ticket(n), t0), Ok(()));
        }
        assert_eq!(a.admit(p, Ticket(64), t0), Err(SourceBusy::Rate));
        let mut granted = 0;
        for ms in 1..=1000u64 {
            if a.admit(p, Ticket(1000 + ms), t0 + Duration::from_millis(ms))
                .is_ok()
            {
                granted += 1;
            }
        }
        assert_eq!(granted, 32);
        assert_eq!(a.in_flight(p), 96);
    }

    #[test]
    fn in_flight_and_queue_limits() {
        let mut a = Admission::new(&settings(1000, 1000, 16, 20));
        let now = Duration::ZERO;
        let (p, q) = (RequesterId(1), RequesterId(2));
        for n in 0..16 {
            assert_eq!(a.admit(p, Ticket(n), now), Ok(()));
        }
        assert_eq!(a.admit(p, Ticket(16), now), Err(SourceBusy::InFlight));
        assert!(a.settle(Ticket(3)));
        assert!(!a.settle(Ticket(3)));
        assert_eq!(a.admit(p, Ticket(17), now), Ok(()));
        for n in 100..104 {
            assert_eq!(a.admit(q, Ticket(n), now), Ok(()));
        }
        assert_eq!(a.admit(q, Ticket(200), now), Err(SourceBusy::Queue));
        assert_eq!(a.alive(), 20);
        assert!(a.release(p));
        assert_eq!(a.alive(), 4);
        assert!(!a.release(p));
        assert_eq!(a.admit(q, Ticket(100), now), Err(SourceBusy::Queue));
    }

    #[test]
    fn requesters_are_capped() {
        let mut a = Admission::new(&settings(10, 10, 10, 100)).with_requester_cap(2);
        let now = Duration::ZERO;
        assert_eq!(a.admit(RequesterId(1), Ticket(1), now), Ok(()));
        assert_eq!(a.admit(RequesterId(2), Ticket(2), now), Ok(()));
        assert_eq!(
            a.admit(RequesterId(3), Ticket(3), now),
            Err(SourceBusy::Requesters)
        );
        assert!(a.release(RequesterId(1)));
        assert_eq!(a.admit(RequesterId(3), Ticket(3), now), Ok(()));
        assert_eq!(a.requesters(), 2);
    }
}
