use std::net::{IpAddr, Ipv6Addr};
use std::time::Duration;

use crate::config::{LatencyConfig, RecidivismConfig};
use crate::verdict::{Reason, Verdict};
use crate::window::EventWindow;

#[derive(Debug, Clone)]
pub struct LatencyTracker {
    config: LatencyConfig,
    spikes: EventWindow,
    kicked: bool,
}

impl LatencyTracker {
    pub fn new(config: &LatencyConfig) -> Self {
        Self {
            config: config.sanitized(),
            spikes: EventWindow::new(),
            kicked: false,
        }
    }

    pub fn on_sample(&mut self, now: Duration, round_trip: Duration) -> Verdict {
        if self.kicked {
            return Verdict::Kick(Reason::LatencySpikes);
        }
        if round_trip <= self.config.spike {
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct IpRecord {
    key: IpAddr,
    kicks: u32,
    last_kick: Duration,
    blocked_until: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct Recidivism {
    config: RecidivismConfig,
    records: Vec<IpRecord>,
}

impl Recidivism {
    pub fn new(config: &RecidivismConfig) -> Self {
        let config = config.sanitized();
        Self {
            config,
            records: Vec::with_capacity(config.tracked_ips),
        }
    }

    pub fn on_kick(&mut self, ip: IpAddr, now: Duration, verdict: Verdict) -> Verdict {
        let Verdict::Kick(reason) = verdict else {
            return verdict;
        };
        let key = block_key(ip);
        let config = self.config;
        let record = match self.records.iter().position(|r| r.key == key) {
            Some(i) => self.records.get_mut(i),
            None => self.insert(key, now),
        };
        let Some(record) = record else {
            return verdict;
        };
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

    pub fn blocked_for(&self, ip: IpAddr, now: Duration) -> Option<Duration> {
        let key = block_key(ip);
        self.records
            .iter()
            .find(|r| r.key == key)
            .and_then(|r| r.blocked_until)
            .and_then(|until| until.checked_sub(now))
            .filter(|left| !left.is_zero())
    }

    fn insert(&mut self, key: IpAddr, now: Duration) -> Option<&mut IpRecord> {
        let record = IpRecord {
            key,
            kicks: 0,
            last_kick: now,
            blocked_until: None,
        };
        if self.records.len() < self.config.tracked_ips {
            self.records.push(record);
            return self.records.last_mut();
        }
        let oldest = self
            .records
            .iter_mut()
            .min_by_key(|r| r.blocked_until.unwrap_or(r.last_kick).max(r.last_kick))?;
        *oldest = record;
        Some(oldest)
    }
}

fn block_key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let prefix = u128::from(v6) & !u128::from(u64::MAX);
            IpAddr::V6(Ipv6Addr::from(prefix))
        }
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn kick_after_the_configured_spikes() {
        let mut t = LatencyTracker::new(&LatencyConfig::default());
        let spike = Duration::from_millis(501);
        let mut now = Duration::ZERO;
        for _ in 0..100 {
            now += SECOND;
            assert!(t.on_sample(now, Duration::from_millis(500)).is_accept());
        }
        for _ in 1..crate::config::LATENCY_SPIKES_TO_KICK {
            now += SECOND;
            assert!(t.on_sample(now, spike).is_accept());
        }
        now += SECOND;
        assert_eq!(
            t.on_sample(now, spike),
            Verdict::Kick(Reason::LatencySpikes)
        );
        assert_eq!(
            t.on_sample(now, Duration::ZERO),
            Verdict::Kick(Reason::LatencySpikes)
        );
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
            assert!(t.on_sample(SECOND * i, Duration::from_secs(1)).is_accept());
        }
        assert!(matches!(t.on_sample(SECOND * 5, SECOND), Verdict::Kick(_)));
    }

    #[test]
    fn repeated_kicks_block_the_address() {
        let mut r = Recidivism::new(&RecidivismConfig::default());
        let ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7));
        let kick = Verdict::Kick(Reason::LatencySpikes);
        assert_eq!(r.on_kick(ip, SECOND, kick), kick);
        assert_eq!(r.on_kick(ip, SECOND * 2, kick), kick);
        let blocked = r.on_kick(ip, SECOND * 3, kick);
        assert_eq!(
            blocked,
            Verdict::Block(Reason::LatencySpikes, crate::config::BLOCK_DURATION)
        );
        assert!(r.blocked_for(ip, SECOND * 4).is_some());
        assert!(
            r.blocked_for(ip, SECOND * 3 + crate::config::BLOCK_DURATION)
                .is_none()
        );
        assert!(r.on_kick(ip, SECOND, Verdict::Accept).is_accept());
    }

    #[test]
    fn old_kicks_are_forgotten() {
        let mut r = Recidivism::new(&RecidivismConfig::default());
        let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let kick = Verdict::Kick(Reason::PacketRate);
        let mut now = Duration::ZERO;
        for _ in 0..10 {
            now += crate::config::KICK_MEMORY + SECOND;
            assert_eq!(r.on_kick(ip, now, kick), kick);
        }
    }

    #[test]
    fn ipv6_addresses_are_grouped_by_64_bit_prefix() {
        let mut r = Recidivism::new(&RecidivismConfig::default());
        let kick = Verdict::Kick(Reason::LatencySpikes);
        let base = 0x2001_0db8_0000_0001_0000_0000_0000_0000u128;
        for i in 1..=3u128 {
            let _ = r.on_kick(IpAddr::V6(Ipv6Addr::from(base + i)), SECOND, kick);
        }
        assert!(
            r.blocked_for(IpAddr::V6(Ipv6Addr::from(base + 99)), SECOND)
                .is_some()
        );
        let mapped = IpAddr::V6(Ipv4Addr::new(198, 51, 100, 1).to_ipv6_mapped());
        let _ = r.on_kick(mapped, SECOND, kick);
        let _ = r.on_kick(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)), SECOND, kick);
        let third = r.on_kick(mapped, SECOND, kick);
        assert!(matches!(third, Verdict::Block(..)));
    }

    #[test]
    fn table_is_bounded_and_evicts_the_oldest() {
        let config = RecidivismConfig {
            tracked_ips: 4,
            ..RecidivismConfig::default()
        };
        let mut r = Recidivism::new(&config);
        let kick = Verdict::Kick(Reason::PacketRate);
        for i in 0..1000u32 {
            let ip = IpAddr::V4(Ipv4Addr::from(i));
            let _ = r.on_kick(ip, SECOND * i, kick);
        }
        assert_eq!(r.records.len(), 4);
    }
}
