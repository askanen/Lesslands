pub const DEFAULT_RATE: u32 = 32;
pub const DEFAULT_BURST: u32 = 64;
pub const DEFAULT_IN_FLIGHT: u32 = 16;
pub const DEFAULT_QUEUE: usize = 4096;
pub const DEFAULT_RADIUS_LIMIT: u32 = 1_875_000;
pub const DEFAULT_CACHE_MIB: u32 = 64;
pub const DEFAULT_OUTBOX: usize = 1024;

pub const MAX_THREADS: usize = 256;
pub const MAX_RATE: u32 = 10_000;
pub const MAX_IN_FLIGHT: u32 = 4096;
pub const MAX_QUEUE: usize = 1 << 20;
pub const MAX_RADIUS_LIMIT: u32 = 1_875_000;
pub const MAX_CACHE_MIB: u32 = 64 * 1024;
pub const MAX_OUTBOX: usize = 1 << 16;
pub const MAX_REQUESTERS: usize = 16_384;
pub const MIB: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub threads: usize,
    pub cache_bytes: usize,
    pub per_player_rate: u32,
    pub per_player_burst: u32,
    pub per_player_in_flight: u32,
    pub queue: usize,
    pub radius_limit: u32,
    pub outbox: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            threads: 0,
            cache_bytes: DEFAULT_CACHE_MIB as usize * MIB,
            per_player_rate: DEFAULT_RATE,
            per_player_burst: DEFAULT_BURST,
            per_player_in_flight: DEFAULT_IN_FLIGHT,
            queue: DEFAULT_QUEUE,
            radius_limit: DEFAULT_RADIUS_LIMIT,
            outbox: DEFAULT_OUTBOX,
        }
    }
}

pub fn auto_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 4)
        .max(1)
}

impl Settings {
    pub fn sanitized(self) -> Self {
        Self {
            threads: self.threads.min(MAX_THREADS),
            cache_bytes: self.cache_bytes.min(MAX_CACHE_MIB as usize * MIB),
            per_player_rate: self.per_player_rate.clamp(1, MAX_RATE),
            per_player_burst: self.per_player_burst.clamp(1, MAX_RATE),
            per_player_in_flight: self.per_player_in_flight.clamp(1, MAX_IN_FLIGHT),
            queue: self.queue.clamp(1, MAX_QUEUE),
            radius_limit: self.radius_limit.clamp(1, MAX_RADIUS_LIMIT),
            outbox: self.outbox.clamp(1, MAX_OUTBOX),
        }
    }

    pub fn resolved_threads(&self) -> usize {
        match self.threads {
            0 => auto_threads(),
            n => n.min(MAX_THREADS),
        }
    }

    pub fn max_running(&self) -> usize {
        self.resolved_threads().saturating_mul(2).max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitized_keeps_every_limit_positive_and_bounded() {
        let wild = Settings {
            threads: usize::MAX,
            cache_bytes: usize::MAX,
            per_player_rate: 0,
            per_player_burst: u32::MAX,
            per_player_in_flight: 0,
            queue: 0,
            radius_limit: u32::MAX,
            outbox: 0,
        }
        .sanitized();
        assert_eq!(wild.threads, MAX_THREADS);
        assert_eq!(wild.per_player_rate, 1);
        assert_eq!(wild.per_player_burst, MAX_RATE);
        assert_eq!(wild.per_player_in_flight, 1);
        assert_eq!(wild.queue, 1);
        assert_eq!(wild.radius_limit, MAX_RADIUS_LIMIT);
        assert_eq!(wild.outbox, 1);
        assert_eq!(Settings::default().sanitized(), Settings::default());
        assert!(Settings::default().resolved_threads() >= 1);
        assert_eq!(
            Settings {
                threads: 3,
                ..Settings::default()
            }
            .max_running(),
            6
        );
    }
}
