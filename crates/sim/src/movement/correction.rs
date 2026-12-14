use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::movement::{CorrectPlayerMovePrediction, PredictionType};

use super::aabb::{length, sub, vec3};
use super::constants::PLAYER_HEIGHT_OFFSET;
use super::physics::Body;

pub const POSITION_TOLERANCE: f32 = 0.3;
pub const VELOCITY_TOLERANCE: f32 = 0.5;
pub const MIN_CORRECTION_INTERVAL_TICKS: u64 = 5;
pub const TELEPORT_ACCEPT_DISTANCE: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorrectionConfig {
    pub position_tolerance: f32,
    pub velocity_tolerance: f32,
    pub min_interval_ticks: u64,
    pub teleport_accept_distance: f32,
}

impl Default for CorrectionConfig {
    fn default() -> Self {
        Self {
            position_tolerance: POSITION_TOLERANCE,
            velocity_tolerance: VELOCITY_TOLERANCE,
            min_interval_ticks: MIN_CORRECTION_INTERVAL_TICKS,
            teleport_accept_distance: TELEPORT_ACCEPT_DISTANCE,
        }
    }
}

impl CorrectionConfig {
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let positive = |v: f32, fallback: f32| {
            if v.is_finite() && v > 0.0 {
                v
            } else {
                fallback
            }
        };
        Self {
            position_tolerance: positive(self.position_tolerance, d.position_tolerance),
            velocity_tolerance: positive(self.velocity_tolerance, d.velocity_tolerance),
            min_interval_ticks: self.min_interval_ticks.max(1),
            teleport_accept_distance: positive(
                self.teleport_accept_distance,
                d.teleport_accept_distance,
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Divergence {
    pub position: f32,
    pub velocity: f32,
}

impl Divergence {
    pub fn measure(body: &Body, client_position: Vec3, client_delta: Vec3) -> Self {
        let client_feet = sub(client_position, vec3(0.0, PLAYER_HEIGHT_OFFSET, 0.0));
        Self {
            position: length(sub(client_feet, body.feet())),
            velocity: length(sub(client_delta, body.velocity)),
        }
    }

    pub fn exceeds(&self, config: &CorrectionConfig) -> bool {
        !(self.position <= config.position_tolerance && self.velocity <= config.velocity_tolerance)
    }
}

pub fn correction(body: &Body, pitch: f32, yaw: f32, tick: u64) -> CorrectPlayerMovePrediction {
    CorrectPlayerMovePrediction {
        prediction_type: PredictionType::Player,
        position: body.network_position(),
        delta: body.velocity,
        rotation: Vec2 { x: pitch, y: yaw },
        vehicle_angular_velocity: None,
        on_ground: body.on_ground,
        tick,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movement::aabb::add;
    use crate::movement::constants::SNEAKING_HEIGHT;

    #[test]
    fn the_network_position_ignores_the_pose() {
        let feet = vec3(3.5, -60.0, 7.25);
        let mut body = Body::at_feet(feet);
        let standing = body.network_position();
        assert_eq!(standing, add(feet, vec3(0.0, PLAYER_HEIGHT_OFFSET, 0.0)));
        body.sneaking = true;
        body.bounds.max.y = body.bounds.min.y + SNEAKING_HEIGHT;
        assert_eq!(body.network_position(), standing);
        let divergence = Divergence::measure(&body, standing, body.velocity);
        assert_eq!(divergence.position, 0.0);
        assert_eq!(correction(&body, 0.0, 0.0, 9).position, standing);
    }
}
