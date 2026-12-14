use std::collections::HashMap;
use std::time::Duration;

use crate::config::{LatencyConfig, RecidivismConfig};
use crate::verdict::{Reason, Verdict};
use crate::window::EventWindow;

pub const BASELINE_SAMPLES: usize = 16;
pub const MIN_BASELINE: usize = 3;

#[derive(Debug, Clone)]
pub struct LatencyTracker {
    config: LatencyConfig,
    spikes: EventWindow,
    samples: [Duration; BASELINE_SAMPLES],
    next: usize,
    len: usize,
    kicked: bool,
}

impl LatencyTracker {
    pub fn new(config: &LatencyConfig) -> Self {
        Self {
            config: config.sanitized(),
            spikes: EventWindow::new(),
            samples: [Duration::ZERO; BASELINE_SAMPLES],
            next: 0,
            len: 0,
            kicked: false,
        }
    }

    pub fn on_sample(&mut self, now: Duration, round_trip: Duration) -> Verdict {
        if self.kicked {
            return Verdict::Kick(Reason::LatencySpikes);
        }
        let spike = round_trip > self.config.ceiling
            || self
                .median()
                .is_some_and(|median| round_trip > median.saturating_add(self.config.spike));
        self.remember(round_trip);
        if !spike {
            return Verdict::Accept;
        }
        if self.spikes.record(now, self.config.window) >= self.config.spikes_to_kick {
            self.kicked = true;
            return Verdict::Kick(Reason::LatencySpikes);
        }
        Verdict::Accept
    }

    pub fn spikes(&self, now: Duration) -> u32 {
        self.spikes.count(now, self.config.window)
    }

    pub fn median(&self) -> Option<Duration> {
        if self.len < MIN_BASELINE {
            return None;
        }
        let mut sorted = self.samples;
        let recent = sorted.get_mut(..self.len)?;
        recent.sort_unstable();
        recent.get(recent.len() / 2).copied()
    }

    fn remember(&mut self, round_trip: Duration) {
        if let Some(slot) = self.samples.get_mut(self.next) {
            *slot = round_trip;
        }
        self.next = (self.next + 1) % BASELINE_SAMPLES;
        self.len = (self.len + 1).min(BASELINE_SAMPLES);
    }
}

pub const fn counts_toward_a_block(reason: Reason) -> bool {
    !matches!(
        reason,
        Reason::LatencySpikes | Reason::Corrections | Reason::TickAhead | Reason::TickReplayed
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Record {
    kicks: u32,
    last_kick: Duration,
    blocked_until: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct Recidivism {
    config: RecidivismConfig,
    records: HashMap<u64, Record>,
}

impl Recidivism {
    pub fn new(config: &RecidivismConfig) -> Self {
        let config = config.sanitized();
        Self {
            config,
            records: HashMap::new(),
        }
    }

    pub fn on_kick(&mut self, xuid: u64, now: Duration, verdict: Verdict) -> Verdict {
        let Verdict::Kick(reason) = verdict else {
            return verdict;
        };
        if !counts_toward_a_block(reason) {
            return verdict;
        }
        let config = self.config;
        if !self.records.contains_key(&xuid) && self.records.len() >= config.tracked_accounts {
            self.evict_oldest();
        }
        let record = self.records.entry(xuid).or_insert(Record {
            kicks: 0,
            last_kick: now,
            blocked_until: None,
        });
        if now.saturating_sub(record.last_kick) > config.memory {
            record.kicks = 0;
        }
        record.kicks = record.kicks.saturating_add(1);
        record.last_kick = now;
        if record.kicks >= config.kicks_to_block {
            record.kicks = 0;
            record.blocked_until = Some(now.saturating_add(config.block_duration));
            return Verdict::Block(reason, config.block_duration);
        }
        verdict
    }

    #[cfg(test)]
    pub(crate) fn tracked(&self) -> usize {
        self.records.len()
    }

    pub fn blocked_for(&self, xuid: u64, now: Duration) -> Option<Duration> {
        self.records
            .get(&xuid)
            .and_then(|r| r.blocked_until)
            .and_then(|until| until.checked_sub(now))
            .filter(|left| !left.is_zero())
    }

    fn evict_oldest(&mut self) {
        let oldest = self
            .records
            .iter()
            .min_by_key(|(_, r)| r.blocked_until.unwrap_or(r.last_kick).max(r.last_kick))
            .map(|(xuid, _)| *xuid);
        if let Some(xuid) = oldest {
            self.records.remove(&xuid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);
    const XUID: u64 = 2_535_400_000_000_001;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn kick_after_the_configured_spikes() {
        let mut t = LatencyTracker::new(&LatencyConfig::default());
        let mut now = Duration::ZERO;
        for _ in 0..100 {
            now += SECOND;
            assert!(t.on_sample(now, ms(40)).is_accept());
        }
        for _ in 1..crate::config::LATENCY_SPIKES_TO_KICK {
            now += SECOND;
            assert!(t.on_sample(now, ms(541)).is_accept());
        }
        now += SECOND;
        assert_eq!(
            t.on_sample(now, ms(541)),
            Verdict::Kick(Reason::LatencySpikes)
        );
        assert_eq!(
            t.on_sample(now, Duration::ZERO),
            Verdict::Kick(Reason::LatencySpikes)
        );
    }

    #[test]
    fn a_steady_high_round_trip_is_not_a_spike() {
        let mut t = LatencyTracker::new(&LatencyConfig::default());
        let mut now = Duration::ZERO;
        for i in 0..300u64 {
            now += 2 * SECOND;
            let rtt = ms(600 + (i * 37) % 300);
            assert!(t.on_sample(now, rtt).is_accept(), "sample {i}");
        }
        assert_eq!(t.spikes(now), 0);
        assert_eq!(t.median().map(|m| m >= ms(600)), Some(true));
    }

    #[test]
    fn spikes_are_measured_against_the_players_own_median() {
        let mut t = LatencyTracker::new(&LatencyConfig::default());
        let mut now = Duration::ZERO;
        for _ in 0..10 {
            now += 2 * SECOND;
            assert!(t.on_sample(now, ms(700)).is_accept());
        }
        now += 2 * SECOND;
        assert!(t.on_sample(now, ms(1150)).is_accept());
        assert_eq!(t.spikes(now), 0);
        now += 2 * SECOND;
        assert!(t.on_sample(now, ms(1250)).is_accept());
        assert_eq!(t.spikes(now), 1);
    }

    #[test]
    fn the_absolute_ceiling_counts_even_without_a_baseline() {
        let mut t = LatencyTracker::new(&LatencyConfig::default());
        assert!(t.on_sample(SECOND, ms(1400)).is_accept());
        assert_eq!(t.spikes(SECOND), 0);
        assert!(t.on_sample(2 * SECOND, ms(1501)).is_accept());
        assert_eq!(t.spikes(2 * SECOND), 1);
        let mut high = LatencyTracker::new(&LatencyConfig::default());
        let mut now = Duration::ZERO;
        for _ in 0..10 {
            now += 2 * SECOND;
            let _ = high.on_sample(now, ms(1400));
        }
        assert_eq!(high.spikes(now), 0);
        now += 2 * SECOND;
        let _ = high.on_sample(now, ms(1600));
        assert_eq!(high.spikes(now), 1);
    }

    #[test]
    fn spikes_outside_the_window_are_forgotten() {
        let mut t = LatencyTracker::new(&LatencyConfig::default());
        let mut now = Duration::ZERO;
        for _ in 0..50 {
            now += Duration::from_secs(20);
            assert!(t.on_sample(now, Duration::from_secs(2)).is_accept());
        }
        assert_eq!(t.spikes(now), 4);
    }

    #[test]
    fn configured_spike_count_is_clamped_to_the_decision_range() {
        let mut t = LatencyTracker::new(&LatencyConfig {
            spikes_to_kick: 1,
            ..LatencyConfig::default()
        });
        for i in 1..5u32 {
            assert!(t.on_sample(SECOND * i, Duration::from_secs(2)).is_accept());
        }
        assert!(matches!(
            t.on_sample(SECOND * 5, Duration::from_secs(2)),
            Verdict::Kick(_)
        ));
    }

    #[test]
    fn repeated_kicks_block_the_account() {
        let mut r = Recidivism::new(&RecidivismConfig::default());
        let kick = Verdict::Kick(Reason::PacketRate);
        assert_eq!(r.on_kick(XUID, SECOND, kick), kick);
        assert_eq!(r.on_kick(XUID, SECOND * 2, kick), kick);
        let blocked = r.on_kick(XUID, SECOND * 3, kick);
        assert_eq!(
            blocked,
            Verdict::Block(Reason::PacketRate, crate::config::BLOCK_DURATION)
        );
        assert!(r.blocked_for(XUID, SECOND * 4).is_some());
        assert!(r.blocked_for(XUID + 1, SECOND * 4).is_none());
        assert!(
            r.blocked_for(XUID, SECOND * 3 + crate::config::BLOCK_DURATION)
                .is_none()
        );
        assert!(r.on_kick(XUID, SECOND, Verdict::Accept).is_accept());
    }

    #[test]
    fn self_inflicted_kicks_never_count() {
        let mut r = Recidivism::new(&RecidivismConfig::default());
        for reason in [
            Reason::LatencySpikes,
            Reason::Corrections,
            Reason::TickAhead,
            Reason::TickReplayed,
        ] {
            for i in 0..10u32 {
                let kick = Verdict::Kick(reason);
                assert_eq!(r.on_kick(XUID, SECOND * i, kick), kick);
            }
        }
        assert_eq!(r.tracked(), 0);
        assert!(r.blocked_for(XUID, SECOND).is_none());
    }

    #[test]
    fn durations_follow_the_configuration() {
        let config = RecidivismConfig {
            kicks_to_block: 2,
            memory: Duration::from_secs(30),
            block_duration: Duration::from_secs(90),
            ..RecidivismConfig::default()
        };
        let mut r = Recidivism::new(&config);
        let kick = Verdict::Kick(Reason::Malformed);
        assert_eq!(r.on_kick(XUID, SECOND, kick), kick);
        assert_eq!(r.on_kick(XUID, SECOND * 40, kick), kick);
        assert_eq!(
            r.on_kick(XUID, SECOND * 50, kick),
            Verdict::Block(Reason::Malformed, Duration::from_secs(90))
        );
        assert!(r.blocked_for(XUID, SECOND * 139).is_some());
        assert!(r.blocked_for(XUID, SECOND * 140).is_none());
    }

    #[test]
    fn old_kicks_are_forgotten() {
        let mut r = Recidivism::new(&RecidivismConfig::default());
        let kick = Verdict::Kick(Reason::PacketRate);
        let mut now = Duration::ZERO;
        for _ in 0..10 {
            now += crate::config::KICK_MEMORY + SECOND;
            assert_eq!(r.on_kick(XUID, now, kick), kick);
        }
    }

    #[test]
    fn table_is_bounded_and_evicts_the_oldest() {
        let config = RecidivismConfig {
            tracked_accounts: 4,
            ..RecidivismConfig::default()
        };
        let mut r = Recidivism::new(&config);
        let kick = Verdict::Kick(Reason::PacketRate);
        for i in 0..1000u32 {
            let _ = r.on_kick(u64::from(i), SECOND * i, kick);
        }
        assert_eq!(r.tracked(), 4);
    }
}
