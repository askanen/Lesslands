use std::fmt;
use std::time::Duration;

pub const WINDOW: usize = 1200;
pub const REPORT_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct Ring {
    samples: [u32; WINDOW],
    next: usize,
    len: usize,
}

impl Default for Ring {
    fn default() -> Self {
        Self {
            samples: [0; WINDOW],
            next: 0,
            len: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub p50: Duration,
    pub p99: Duration,
    pub max: Duration,
    pub count: usize,
}

impl Ring {
    pub fn push(&mut self, sample: Duration) {
        let micros = u32::try_from(sample.as_micros()).unwrap_or(u32::MAX);
        if let Some(slot) = self.samples.get_mut(self.next) {
            *slot = micros;
        }
        self.next = (self.next + 1) % WINDOW;
        self.len = (self.len + 1).min(WINDOW);
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn summary(&self) -> Option<Summary> {
        let mut sorted = self.samples;
        let window = sorted.get_mut(..self.len)?;
        window.sort_unstable();
        let at = |percent: usize| {
            let rank = (window.len() * percent).div_ceil(100).max(1) - 1;
            window
                .get(rank)
                .map_or(Duration::ZERO, |&us| Duration::from_micros(u64::from(us)))
        };
        let max = *window.last()?;
        Some(Summary {
            p50: at(50),
            p99: at(99),
            max: Duration::from_micros(u64::from(max)),
            count: window.len(),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct TickStats {
    tick: Ring,
    busy: Ring,
    late: Ring,
}

impl TickStats {
    pub fn record(&mut self, tick: Duration, busy: Duration, late: Duration) {
        self.tick.push(tick);
        self.busy.push(busy);
        self.late.push(late);
    }

    pub fn report(&self) -> Option<Report> {
        Some(Report {
            tick: self.tick.summary()?,
            busy: self.busy.summary()?,
            late: self.late.summary()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub tick: Summary,
    pub busy: Summary,
    pub late: Summary,
}

struct Ms(Duration);

impl fmt::Display for Ms {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.2} ms", self.0.as_secs_f64() * 1000.0)
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (t, b, l) = (&self.tick, &self.busy, &self.late);
        write!(
            f,
            "tick p50 {} p99 {} max {} over {} ticks; busy p50 {} p99 {} max {}; late p99 {} max {}",
            Ms(t.p50),
            Ms(t.p99),
            Ms(t.max),
            t.count,
            Ms(b.p50),
            Ms(b.p99),
            Ms(b.max),
            Ms(l.p99),
            Ms(l.max),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn empty_ring_has_no_summary() {
        assert_eq!(Ring::default().summary(), None);
        assert_eq!(TickStats::default().report(), None);
    }

    #[test]
    fn percentiles_over_a_partial_window() -> Result<(), &'static str> {
        let mut ring = Ring::default();
        for n in (1..=100).rev() {
            ring.push(ms(n));
        }
        let s = ring.summary().ok_or("summary")?;
        assert_eq!(
            (s.p50, s.p99, s.max, s.count),
            (ms(50), ms(99), ms(100), 100)
        );
        Ok(())
    }

    #[test]
    fn the_window_keeps_only_recent_samples() -> Result<(), &'static str> {
        let mut ring = Ring::default();
        ring.push(ms(500));
        for _ in 0..WINDOW {
            ring.push(ms(1));
        }
        let s = ring.summary().ok_or("summary")?;
        assert_eq!((s.max, s.count), (ms(1), WINDOW));
        ring.push(Duration::MAX);
        assert_eq!(
            ring.summary().map(|s| s.max),
            Some(Duration::from_micros(u64::from(u32::MAX)))
        );
        Ok(())
    }

    #[test]
    fn report_line_starts_with_the_tick_summary() -> Result<(), &'static str> {
        let mut stats = TickStats::default();
        stats.record(ms(2), ms(3), Duration::from_micros(10));
        let line = stats.report().ok_or("report")?.to_string();
        assert!(
            line.starts_with(
                "tick p50 2.00 ms p99 2.00 ms max 2.00 ms over 1 ticks; busy p50 3.00 ms"
            ),
            "{line}"
        );
        Ok(())
    }
}
