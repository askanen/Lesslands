use std::time::Duration;

use crate::config::BudgetConfig;
use crate::verdict::{Reason, Verdict};
use crate::window::{EventWindow, TokenBucket};

#[derive(Debug, Clone)]
pub struct Budgets {
    config: BudgetConfig,
    packets: TokenBucket,
    chunk_requests: TokenBucket,
    inflate: TokenBucket,
    action_tick: Option<u64>,
    actions: u32,
    strikes: EventWindow,
    last_strike: Option<Duration>,
    kicked: Option<Reason>,
}

impl Budgets {
    pub fn new(config: &BudgetConfig, now: Duration) -> Self {
        let config = config.sanitized();
        Self {
            config,
            packets: TokenBucket::new(config.packets_per_second, config.packet_burst, now),
            chunk_requests: TokenBucket::new(
                config.chunk_requests_per_second,
                config.chunk_request_burst,
                now,
            ),
            inflate: TokenBucket::new(
                config.inflate_bytes_per_second,
                config.inflate_burst_bytes,
                now,
            ),
            action_tick: None,
            actions: 0,
            strikes: EventWindow::new(),
            last_strike: None,
            kicked: None,
        }
    }

    pub fn on_packet(&mut self, now: Duration) -> Verdict {
        if let Some(reason) = self.kicked {
            return Verdict::Kick(reason);
        }
        if self.packets.take(now, 1) {
            Verdict::Accept
        } else {
            self.overrun(now, Reason::PacketRate)
        }
    }

    pub fn on_chunk_requests(&mut self, now: Duration, count: u32) -> Verdict {
        if let Some(reason) = self.kicked {
            return Verdict::Kick(reason);
        }
        if count == 0 || self.chunk_requests.take(now, count) {
            Verdict::Accept
        } else {
            self.overrun(now, Reason::ChunkRequests)
        }
    }

    pub fn on_inflate(&mut self, now: Duration, reserve: u64) -> Verdict {
        if let Some(reason) = self.kicked {
            return Verdict::Kick(reason);
        }
        if self.inflate.available(now) >= reserve {
            Verdict::Accept
        } else {
            self.overrun(now, Reason::InflatedBytes)
        }
    }

    pub fn spend_inflate(&mut self, now: Duration, bytes: u64) {
        self.inflate.spend(now, bytes);
    }

    pub fn on_malformed(&mut self, now: Duration) -> Verdict {
        if let Some(reason) = self.kicked {
            return Verdict::Kick(reason);
        }
        self.overrun(now, Reason::Malformed)
    }

    pub fn on_actions(&mut self, now: Duration, client_tick: u64, count: u32) -> Verdict {
        if let Some(reason) = self.kicked {
            return Verdict::Kick(reason);
        }
        if self.action_tick != Some(client_tick) {
            self.action_tick = Some(client_tick);
            self.actions = 0;
        }
        let total = self.actions.saturating_add(count);
        if total <= self.config.actions_per_tick {
            self.actions = total;
            Verdict::Accept
        } else {
            self.overrun(now, Reason::ActionsPerTick)
        }
    }

    pub fn on_refused_action(&mut self, now: Duration) -> Verdict {
        if let Some(reason) = self.kicked {
            return Verdict::Kick(reason);
        }
        self.overrun(now, Reason::LifeState)
    }

    fn overrun(&mut self, now: Duration, reason: Reason) -> Verdict {
        let debounced = self
            .last_strike
            .is_some_and(|t| now.saturating_sub(t) < self.config.strike_interval);
        if !debounced {
            self.last_strike = Some(now);
            if self.strikes.record(now, self.config.strike_window) >= self.config.strikes_to_kick {
                self.kicked = Some(reason);
                return Verdict::Kick(reason);
            }
        }
        Verdict::Rollback(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = Duration::from_millis(50);

    fn unreachable_verdict(v: Verdict) {
        assert!(v.is_accept(), "unexpected verdict {v:?}");
    }

    #[test]
    fn flood_is_dropped_then_kicked() {
        let config = BudgetConfig::default();
        let mut b = Budgets::new(&config, Duration::ZERO);
        let mut now = Duration::ZERO;
        let mut accepted = 0;
        let mut first_refusal = None;
        let mut kicked_at = None;
        for i in 0..10_000u32 {
            if i % 50 == 0 {
                now += TICK;
            }
            match b.on_packet(now) {
                Verdict::Accept => accepted += 1,
                Verdict::Rollback(Reason::PacketRate) => {
                    first_refusal.get_or_insert(i);
                }
                Verdict::Kick(Reason::PacketRate) => {
                    kicked_at = Some(now);
                    break;
                }
                other => unreachable_verdict(other),
            }
        }
        assert!(first_refusal.is_some_and(|i| i >= config.packet_burst));
        assert!(accepted > config.packet_burst);
        assert!(kicked_at.is_some_and(|t| t <= Duration::from_secs(2)));
        assert_eq!(
            b.on_packet(now + Duration::from_secs(60)),
            Verdict::Kick(Reason::PacketRate)
        );
    }

    #[test]
    fn honest_rate_and_catch_up_bursts_pass() {
        let mut b = Budgets::new(&BudgetConfig::default(), Duration::ZERO);
        let mut now = Duration::ZERO;
        for _ in 0..2000 {
            now += TICK;
            for _ in 0..3 {
                assert!(b.on_packet(now).is_accept());
            }
        }
        now += Duration::from_secs(3);
        for _ in 0..180 {
            assert!(b.on_packet(now).is_accept());
        }
    }

    #[test]
    fn a_single_overrun_is_not_kicked() {
        let mut b = Budgets::new(&BudgetConfig::default(), Duration::ZERO);
        for _ in 0..crate::config::PACKET_BURST + 100 {
            let _ = b.on_packet(Duration::ZERO);
        }
        assert_eq!(
            b.on_packet(Duration::ZERO),
            Verdict::Rollback(Reason::PacketRate)
        );
        assert!(b.on_packet(Duration::from_secs(5)).is_accept());
    }

    #[test]
    fn inflating_is_paid_for_up_front_and_refills() {
        let config = BudgetConfig::default();
        let burst = u64::from(config.inflate_burst_bytes);
        let mut b = Budgets::new(&config, Duration::ZERO);
        assert!(b.on_inflate(Duration::ZERO, burst).is_accept());
        b.spend_inflate(Duration::ZERO, burst);
        assert_eq!(
            b.on_inflate(Duration::ZERO, 1024),
            Verdict::Rollback(Reason::InflatedBytes)
        );
        assert!(
            b.on_inflate(Duration::from_secs(1), 1024 * 1024)
                .is_accept()
        );
        assert!(b.on_inflate(Duration::from_secs(60), burst).is_accept());
        assert_eq!(
            b.on_inflate(Duration::from_secs(60), burst + 1),
            Verdict::Rollback(Reason::InflatedBytes)
        );
    }

    #[test]
    fn malformed_packets_strike_and_kick() {
        let mut b = Budgets::new(&BudgetConfig::default(), Duration::ZERO);
        assert_eq!(
            b.on_malformed(Duration::ZERO),
            Verdict::Rollback(Reason::Malformed)
        );
        assert_eq!(
            b.on_malformed(Duration::from_millis(10)),
            Verdict::Rollback(Reason::Malformed)
        );
        let mut verdict = Verdict::Accept;
        for i in 1..20u64 {
            verdict = b.on_malformed(Duration::from_millis(300 * i));
            if matches!(verdict, Verdict::Kick(_)) {
                break;
            }
        }
        assert_eq!(verdict, Verdict::Kick(Reason::Malformed));
    }

    #[test]
    fn actions_are_counted_per_client_tick() {
        let mut b = Budgets::new(&BudgetConfig::default(), Duration::ZERO);
        assert!(b.on_actions(Duration::ZERO, 1, 30).is_accept());
        assert!(b.on_actions(Duration::ZERO, 1, 2).is_accept());
        assert_eq!(
            b.on_actions(Duration::ZERO, 1, 1),
            Verdict::Rollback(Reason::ActionsPerTick)
        );
        assert!(b.on_actions(TICK, 2, 32).is_accept());
        assert_eq!(
            b.on_actions(TICK, 3, u32::MAX),
            Verdict::Rollback(Reason::ActionsPerTick)
        );
    }

    #[test]
    fn repeated_action_overruns_kick() {
        let mut b = Budgets::new(&BudgetConfig::default(), Duration::ZERO);
        let mut verdict = Verdict::Accept;
        for tick in 0..200u64 {
            let now = TICK * tick as u32;
            verdict = b.on_actions(now, tick, 100);
            if matches!(verdict, Verdict::Kick(_)) {
                break;
            }
        }
        assert_eq!(verdict, Verdict::Kick(Reason::ActionsPerTick));
    }

    #[test]
    fn refused_life_actions_strike_then_kick() {
        let mut b = Budgets::new(&BudgetConfig::default(), Duration::ZERO);
        assert_eq!(
            b.on_refused_action(Duration::ZERO),
            Verdict::Rollback(Reason::LifeState)
        );
        assert_eq!(
            b.on_refused_action(TICK),
            Verdict::Rollback(Reason::LifeState)
        );
        let mut verdict = Verdict::Accept;
        for step in 1..=10u32 {
            verdict = b.on_refused_action(Duration::from_millis(300) * step);
            if matches!(verdict, Verdict::Kick(_)) {
                break;
            }
        }
        assert_eq!(verdict, Verdict::Kick(Reason::LifeState));
        assert_eq!(
            b.on_packet(Duration::from_secs(5)),
            Verdict::Kick(Reason::LifeState)
        );
    }

    #[test]
    fn chunk_requests_have_their_own_budget() {
        let mut b = Budgets::new(&BudgetConfig::default(), Duration::ZERO);
        assert!(b.on_chunk_requests(Duration::ZERO, 64).is_accept());
        assert_eq!(
            b.on_chunk_requests(Duration::ZERO, 1),
            Verdict::Rollback(Reason::ChunkRequests)
        );
        assert!(b.on_chunk_requests(Duration::ZERO, 0).is_accept());
        assert!(b.on_packet(Duration::ZERO).is_accept());
        assert!(b.on_chunk_requests(Duration::from_secs(1), 16).is_accept());
    }
}
