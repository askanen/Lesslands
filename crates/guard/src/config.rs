use std::time::Duration;

use crate::window::WINDOW_CAPACITY;

pub const CLIENT_TICK: Duration = Duration::from_millis(50);

pub const PACKETS_PER_SECOND: u32 = 120;
pub const PACKET_BURST: u32 = 240;
pub const CHUNK_REQUESTS_PER_SECOND: u32 = 16;
pub const CHUNK_REQUEST_BURST: u32 = 64;
pub const ACTIONS_PER_TICK: u32 = 32;
pub const INFLATE_BYTES_PER_SECOND: u32 = 1024 * 1024;
pub const INFLATE_BURST_BYTES: u32 = 2 * 1024 * 1024 + 256 * 1024;
pub const MIN_INFLATE_BYTES: u32 = 64 * 1024;
pub const BUDGET_STRIKE_INTERVAL: Duration = Duration::from_millis(250);
pub const BUDGET_STRIKE_WINDOW: Duration = Duration::from_secs(10);
pub const BUDGET_STRIKES_TO_KICK: u32 = 5;

pub const LATENCY_SPIKE: Duration = Duration::from_millis(500);
pub const LATENCY_CEILING: Duration = Duration::from_millis(1500);
pub const LATENCY_WINDOW: Duration = Duration::from_secs(60);
pub const LATENCY_SPIKES_TO_KICK: u32 = 6;
pub const LATENCY_SPIKES_MIN: u32 = 5;
pub const LATENCY_SPIKES_MAX: u32 = 10;

pub const KICKS_TO_BLOCK: u32 = 3;
pub const KICK_MEMORY: Duration = Duration::from_secs(10 * 60);
pub const BLOCK_DURATION: Duration = Duration::from_secs(10 * 60);
pub const TRACKED_ACCOUNTS: usize = 1024;
pub const MAX_TRACKED_ACCOUNTS: usize = 65_536;

pub const MAX_HORIZONTAL_SPEED: f32 = 1.0;
pub const MAX_TELEPORT_DISTANCE: f32 = 8.0;
pub const MAX_ABS_COORDINATE: f32 = 30_000_000.0;
pub const MOVE_VECTOR_LIMIT: f32 = 1.001;
pub const PITCH_LIMIT: f32 = 90.001;
pub const MAX_TICKS_AHEAD: u64 = 20;
pub const MAX_TICK_LAG: u64 = 100;
pub const MAX_TICK_GAP: u64 = 20;
pub const MOVEMENT_STRIKE_WINDOW: Duration = Duration::from_secs(10);
pub const MOVEMENT_STRIKES_TO_KICK: u32 = 10;
pub const CORRECTION_WINDOW: Duration = Duration::from_secs(10);
pub const CORRECTIONS_TO_KICK: u32 = 20;
pub const CORRECTION_GRACE_TICKS: u64 = 4;
pub const MAX_GRACE_TICKS: u64 = 200;
pub const TELEPORT_RESEND: Duration = Duration::from_secs(2);
pub const TELEPORT_TIMEOUT: Duration = Duration::from_secs(10);
pub const BLOCK_REACH: f32 = 8.0;
pub const CREATIVE_BLOCK_REACH: f32 = 14.0;

const MIN_WINDOW: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetConfig {
    pub packets_per_second: u32,
    pub packet_burst: u32,
    pub chunk_requests_per_second: u32,
    pub chunk_request_burst: u32,
    pub actions_per_tick: u32,
    pub inflate_bytes_per_second: u32,
    pub inflate_burst_bytes: u32,
    pub strike_interval: Duration,
    pub strike_window: Duration,
    pub strikes_to_kick: u32,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            packets_per_second: PACKETS_PER_SECOND,
            packet_burst: PACKET_BURST,
            chunk_requests_per_second: CHUNK_REQUESTS_PER_SECOND,
            chunk_request_burst: CHUNK_REQUEST_BURST,
            actions_per_tick: ACTIONS_PER_TICK,
            inflate_bytes_per_second: INFLATE_BYTES_PER_SECOND,
            inflate_burst_bytes: INFLATE_BURST_BYTES,
            strike_interval: BUDGET_STRIKE_INTERVAL,
            strike_window: BUDGET_STRIKE_WINDOW,
            strikes_to_kick: BUDGET_STRIKES_TO_KICK,
        }
    }
}

impl BudgetConfig {
    pub fn sanitized(self) -> Self {
        Self {
            packets_per_second: self.packets_per_second.max(1),
            packet_burst: self.packet_burst.max(1),
            chunk_requests_per_second: self.chunk_requests_per_second.max(1),
            chunk_request_burst: self.chunk_request_burst.max(1),
            actions_per_tick: self.actions_per_tick.max(1),
            inflate_bytes_per_second: self.inflate_bytes_per_second.max(MIN_INFLATE_BYTES),
            inflate_burst_bytes: self.inflate_burst_bytes.max(MIN_INFLATE_BYTES),
            strike_interval: self.strike_interval,
            strike_window: self.strike_window.max(MIN_WINDOW),
            strikes_to_kick: threshold(self.strikes_to_kick),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencyConfig {
    pub spike: Duration,
    pub ceiling: Duration,
    pub window: Duration,
    pub spikes_to_kick: u32,
}

impl Default for LatencyConfig {
    fn default() -> Self {
        Self {
            spike: LATENCY_SPIKE,
            ceiling: LATENCY_CEILING,
            window: LATENCY_WINDOW,
            spikes_to_kick: LATENCY_SPIKES_TO_KICK,
        }
    }
}

impl LatencyConfig {
    pub fn sanitized(self) -> Self {
        Self {
            spike: self.spike.max(MIN_WINDOW),
            ceiling: self.ceiling.max(MIN_WINDOW),
            window: self.window.max(MIN_WINDOW),
            spikes_to_kick: self
                .spikes_to_kick
                .clamp(LATENCY_SPIKES_MIN, LATENCY_SPIKES_MAX),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecidivismConfig {
    pub kicks_to_block: u32,
    pub memory: Duration,
    pub block_duration: Duration,
    pub tracked_accounts: usize,
}

impl Default for RecidivismConfig {
    fn default() -> Self {
        Self {
            kicks_to_block: KICKS_TO_BLOCK,
            memory: KICK_MEMORY,
            block_duration: BLOCK_DURATION,
            tracked_accounts: TRACKED_ACCOUNTS,
        }
    }
}

impl RecidivismConfig {
    pub fn sanitized(self) -> Self {
        Self {
            kicks_to_block: self.kicks_to_block.max(1),
            memory: self.memory.max(MIN_WINDOW),
            block_duration: self.block_duration.max(MIN_WINDOW),
            tracked_accounts: self.tracked_accounts.clamp(1, MAX_TRACKED_ACCOUNTS),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovementConfig {
    pub enforce: bool,
    pub max_horizontal_speed: f32,
    pub max_teleport_distance: f32,
    pub max_abs_coordinate: f32,
    pub move_vector_limit: f32,
    pub pitch_limit: f32,
    pub max_ticks_ahead: u64,
    pub max_tick_lag: u64,
    pub max_tick_gap: u64,
    pub strike_window: Duration,
    pub strikes_to_kick: u32,
    pub correction_window: Duration,
    pub corrections_to_kick: u32,
    pub correction_grace_ticks: u64,
    pub teleport_resend: Duration,
    pub teleport_timeout: Duration,
}

impl Default for MovementConfig {
    fn default() -> Self {
        Self {
            enforce: false,
            max_horizontal_speed: MAX_HORIZONTAL_SPEED,
            max_teleport_distance: MAX_TELEPORT_DISTANCE,
            max_abs_coordinate: MAX_ABS_COORDINATE,
            move_vector_limit: MOVE_VECTOR_LIMIT,
            pitch_limit: PITCH_LIMIT,
            max_ticks_ahead: MAX_TICKS_AHEAD,
            max_tick_lag: MAX_TICK_LAG,
            max_tick_gap: MAX_TICK_GAP,
            strike_window: MOVEMENT_STRIKE_WINDOW,
            strikes_to_kick: MOVEMENT_STRIKES_TO_KICK,
            correction_window: CORRECTION_WINDOW,
            corrections_to_kick: CORRECTIONS_TO_KICK,
            correction_grace_ticks: CORRECTION_GRACE_TICKS,
            teleport_resend: TELEPORT_RESEND,
            teleport_timeout: TELEPORT_TIMEOUT,
        }
    }
}

impl MovementConfig {
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let teleport_resend = self.teleport_resend.max(MIN_WINDOW);
        Self {
            enforce: self.enforce,
            max_horizontal_speed: positive_or(self.max_horizontal_speed, d.max_horizontal_speed),
            max_teleport_distance: positive_or(self.max_teleport_distance, d.max_teleport_distance),
            max_abs_coordinate: positive_or(self.max_abs_coordinate, d.max_abs_coordinate),
            move_vector_limit: positive_or(self.move_vector_limit, d.move_vector_limit),
            pitch_limit: positive_or(self.pitch_limit, d.pitch_limit),
            max_ticks_ahead: self.max_ticks_ahead,
            max_tick_lag: self.max_tick_lag,
            max_tick_gap: self.max_tick_gap.max(1),
            strike_window: self.strike_window.max(MIN_WINDOW),
            strikes_to_kick: threshold(self.strikes_to_kick),
            correction_window: self.correction_window.max(MIN_WINDOW),
            corrections_to_kick: threshold(self.corrections_to_kick),
            correction_grace_ticks: self.correction_grace_ticks.min(MAX_GRACE_TICKS),
            teleport_resend,
            teleport_timeout: self.teleport_timeout.max(teleport_resend),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockConfig {
    pub reach: f32,
    pub creative_reach: f32,
}

impl Default for BlockConfig {
    fn default() -> Self {
        Self {
            reach: BLOCK_REACH,
            creative_reach: CREATIVE_BLOCK_REACH,
        }
    }
}

impl BlockConfig {
    pub fn sanitized(self) -> Self {
        Self {
            reach: positive_or(self.reach, BLOCK_REACH),
            creative_reach: positive_or(self.creative_reach, CREATIVE_BLOCK_REACH),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GuardConfig {
    pub budgets: BudgetConfig,
    pub latency: LatencyConfig,
    pub recidivism: RecidivismConfig,
    pub movement: MovementConfig,
    pub blocks: BlockConfig,
}

impl GuardConfig {
    pub fn sanitized(self) -> Self {
        Self {
            budgets: self.budgets.sanitized(),
            latency: self.latency.sanitized(),
            recidivism: self.recidivism.sanitized(),
            movement: self.movement.sanitized(),
            blocks: self.blocks.sanitized(),
        }
    }
}

fn threshold(n: u32) -> u32 {
    n.clamp(1, WINDOW_CAPACITY as u32)
}

fn positive_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_survive_sanitizing() {
        let config = GuardConfig::default();
        assert_eq!(config.sanitized(), config);
    }

    #[test]
    fn hostile_values_are_brought_back_into_range() {
        let config = GuardConfig {
            budgets: BudgetConfig {
                packets_per_second: 0,
                strikes_to_kick: u32::MAX,
                strike_window: Duration::ZERO,
                ..BudgetConfig::default()
            },
            latency: LatencyConfig {
                spikes_to_kick: 1,
                ..LatencyConfig::default()
            },
            recidivism: RecidivismConfig {
                tracked_accounts: usize::MAX,
                kicks_to_block: 0,
                ..RecidivismConfig::default()
            },
            movement: MovementConfig {
                max_horizontal_speed: f32::NAN,
                pitch_limit: -1.0,
                max_teleport_distance: f32::INFINITY,
                ..MovementConfig::default()
            },
            blocks: BlockConfig {
                reach: f32::NAN,
                creative_reach: -2.0,
            },
        }
        .sanitized();
        assert_eq!(config.blocks, BlockConfig::default());
        assert_eq!(config.budgets.packets_per_second, 1);
        assert_eq!(config.budgets.strikes_to_kick, WINDOW_CAPACITY as u32);
        assert_eq!(config.budgets.strike_window, MIN_WINDOW);
        assert_eq!(config.latency.spikes_to_kick, LATENCY_SPIKES_MIN);
        assert_eq!(config.recidivism.tracked_accounts, MAX_TRACKED_ACCOUNTS);
        assert_eq!(config.recidivism.kicks_to_block, 1);
        assert_eq!(config.movement.max_horizontal_speed, MAX_HORIZONTAL_SPEED);
        assert_eq!(config.movement.pitch_limit, PITCH_LIMIT);
        assert_eq!(config.movement.max_teleport_distance, MAX_TELEPORT_DISTANCE);
    }
}
