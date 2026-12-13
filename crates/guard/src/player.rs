use std::time::Duration;

use crate::budget::Budgets;
use crate::config::GuardConfig;
use crate::latency::LatencyTracker;
use crate::movement::MovementGuard;

#[derive(Debug, Clone)]
pub struct PlayerGuard {
    pub budgets: Budgets,
    pub latency: LatencyTracker,
    pub movement: MovementGuard,
}

impl PlayerGuard {
    pub fn new(config: &GuardConfig, now: Duration) -> Self {
        Self {
            budgets: Budgets::new(&config.budgets, now),
            latency: LatencyTracker::new(&config.latency),
            movement: MovementGuard::new(&config.movement),
        }
    }
}
