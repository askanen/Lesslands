use std::time::Duration;

use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::player_auth_input::{InputFlag, PlayerAuthInput};

use crate::config::{CLIENT_TICK, MovementConfig};
use crate::verdict::{Reason, Verdict};
use crate::window::EventWindow;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveContext {
    pub now: Duration,
    pub server_position: Vec3,
    pub may_fly: bool,
    pub teleport_pending: bool,
}

#[derive(Debug, Clone)]
pub struct MovementGuard {
    config: MovementConfig,
    last_tick: Option<u64>,
    clock: Option<(u64, Duration)>,
    strikes: EventWindow,
    corrections: EventWindow,
    kicked: Option<Reason>,
}

impl MovementGuard {
    pub fn new(config: &MovementConfig) -> Self {
        Self {
            config: config.sanitized(),
            last_tick: None,
            clock: None,
            strikes: EventWindow::new(),
            corrections: EventWindow::new(),
            kicked: None,
        }
    }

    pub fn last_tick(&self) -> Option<u64> {
        self.last_tick
    }

    pub fn check(&mut self, input: &PlayerAuthInput, ctx: &MoveContext) -> Verdict {
        if let Some(reason) = self.kicked {
            return Verdict::Kick(reason);
        }
        if !all_finite(input) {
            self.kicked = Some(Reason::NonFinite);
            return Verdict::Kick(Reason::NonFinite);
        }
        let gap = match self.check_tick(input.tick, ctx.now) {
            Ok(gap) => gap,
            Err(reason) => return self.violation(ctx.now, Verdict::Drop(reason)),
        };
        match self.check_values(input, ctx, gap) {
            Some(reason) => self.violation(ctx.now, Verdict::Rollback(reason)),
            None => Verdict::Accept,
        }
    }

    pub fn on_correction(&mut self, now: Duration) -> Verdict {
        if let Some(reason) = self.kicked {
            return Verdict::Kick(reason);
        }
        let count = self.corrections.record(now, self.config.correction_window);
        if count >= self.config.corrections_to_kick {
            self.kicked = Some(Reason::Corrections);
            return Verdict::Kick(Reason::Corrections);
        }
        Verdict::Accept
    }

    fn violation(&mut self, now: Duration, verdict: Verdict) -> Verdict {
        let count = self.strikes.record(now, self.config.strike_window);
        match verdict.reason() {
            Some(reason) if count >= self.config.strikes_to_kick => {
                self.kicked = Some(reason);
                Verdict::Kick(reason)
            }
            _ => verdict,
        }
    }

    fn check_tick(&mut self, tick: u64, now: Duration) -> Result<u64, Reason> {
        if self.last_tick.is_some_and(|last| tick <= last) {
            return Err(Reason::TickReplayed);
        }
        let (base_tick, base_time) = *self.clock.get_or_insert((tick, now));
        let elapsed = now.saturating_sub(base_time).as_millis() / CLIENT_TICK.as_millis();
        let expected = base_tick.saturating_add(u64::try_from(elapsed).unwrap_or(u64::MAX));
        if tick > expected.saturating_add(self.config.max_ticks_ahead) {
            return Err(Reason::TickAhead);
        }
        if tick.saturating_add(self.config.max_tick_lag) < expected {
            self.clock = Some((tick.saturating_add(self.config.max_tick_lag), now));
        }
        let gap = self
            .last_tick
            .map_or(1, |last| tick.saturating_sub(last))
            .clamp(1, self.config.max_tick_gap);
        self.last_tick = Some(tick);
        Ok(gap)
    }

    fn check_values(&self, input: &PlayerAuthInput, ctx: &MoveContext, gap: u64) -> Option<Reason> {
        let c = &self.config;
        let p = input.position;
        if [p.x, p.y, p.z]
            .iter()
            .any(|v| v.abs() > c.max_abs_coordinate)
            || [input.move_vector, input.raw_move_vector]
                .iter()
                .any(|m| m.x.abs() > c.move_vector_limit || m.y.abs() > c.move_vector_limit)
            || input.pitch.abs() > c.pitch_limit
        {
            return Some(Reason::OutOfRange);
        }
        if !ctx.may_fly && input.input_flags.contains(InputFlag::StartFlying) {
            return Some(Reason::Flight);
        }
        if ctx.teleport_pending {
            return None;
        }
        let s = ctx.server_position;
        let (dx, dy, dz) = (p.x - s.x, p.y - s.y, p.z - s.z);
        if (dx * dx + dy * dy + dz * dz).sqrt() > c.max_teleport_distance {
            return Some(Reason::Teleport);
        }
        if !ctx.may_fly && (dx * dx + dz * dz).sqrt() > c.max_horizontal_speed * gap as f32 {
            return Some(Reason::Speed);
        }
        None
    }
}

fn finite2(v: Vec2) -> bool {
    v.x.is_finite() && v.y.is_finite()
}

fn finite3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

pub fn all_finite(input: &PlayerAuthInput) -> bool {
    [
        input.pitch,
        input.yaw,
        input.head_yaw,
        input.interact_pitch,
        input.interact_yaw,
    ]
    .iter()
    .all(|v| v.is_finite())
        && finite3(input.position)
        && finite3(input.delta)
        && finite3(input.camera_orientation)
        && finite2(input.move_vector)
        && finite2(input.analogue_move_vector)
        && finite2(input.raw_move_vector)
        && input.vehicle_rotation.is_none_or(finite2)
        && input
            .item_interaction
            .as_ref()
            .is_none_or(|t| finite3(t.position) && finite3(t.clicked_position))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_proto::packets::player_auth_input::{
        InputFlags, InputMode, InteractionModel, PlayMode,
    };

    const TICK: Duration = CLIENT_TICK;

    fn input(tick: u64, x: f32) -> PlayerAuthInput {
        PlayerAuthInput {
            pitch: 0.0,
            yaw: 0.0,
            position: Vec3 { x, y: 1.62, z: 0.0 },
            move_vector: Vec2::default(),
            head_yaw: 0.0,
            input_flags: InputFlags::default(),
            input_mode: InputMode::Mouse,
            play_mode: PlayMode::Normal,
            interaction_model: InteractionModel::Crosshair,
            interact_pitch: 0.0,
            interact_yaw: 0.0,
            tick,
            delta: Vec3::default(),
            item_interaction: None,
            block_actions: None,
            vehicle_rotation: None,
            client_predicted_vehicle: None,
            analogue_move_vector: Vec2::default(),
            camera_orientation: Vec3::default(),
            raw_move_vector: Vec2::default(),
        }
    }

    fn ctx(tick: u64, server_x: f32) -> MoveContext {
        MoveContext {
            now: TICK * tick as u32,
            server_position: Vec3 {
                x: server_x,
                y: 1.62,
                z: 0.0,
            },
            may_fly: false,
            teleport_pending: false,
        }
    }

    fn guard() -> MovementGuard {
        MovementGuard::new(&MovementConfig::default())
    }

    #[test]
    fn honest_walk_is_accepted() {
        let mut g = guard();
        for tick in 1..400u64 {
            let x = tick as f32 * 0.28;
            let server_x = x - 0.28;
            assert!(g.check(&input(tick, x), &ctx(tick, server_x)).is_accept());
        }
    }

    #[test]
    fn non_finite_values_kick_for_good() {
        let mut g = guard();
        let mut bad = input(1, 0.0);
        bad.delta.y = f32::NAN;
        assert_eq!(
            g.check(&bad, &ctx(1, 0.0)),
            Verdict::Kick(Reason::NonFinite)
        );
        assert_eq!(
            g.check(&input(2, 0.0), &ctx(2, 0.0)),
            Verdict::Kick(Reason::NonFinite)
        );
        for field in 0..4 {
            let mut g = guard();
            let mut bad = input(1, 0.0);
            match field {
                0 => bad.position.x = f32::INFINITY,
                1 => bad.yaw = f32::NEG_INFINITY,
                2 => bad.raw_move_vector.y = f32::NAN,
                _ => {
                    bad.vehicle_rotation = Some(Vec2 {
                        x: f32::NAN,
                        y: 0.0,
                    })
                }
            }
            assert_eq!(
                g.check(&bad, &ctx(1, 0.0)),
                Verdict::Kick(Reason::NonFinite)
            );
        }
    }

    #[test]
    fn replayed_and_early_ticks_are_dropped() {
        let mut g = guard();
        assert!(g.check(&input(100, 0.0), &ctx(1, 0.0)).is_accept());
        assert_eq!(
            g.check(&input(100, 0.0), &ctx(2, 0.0)),
            Verdict::Drop(Reason::TickReplayed)
        );
        assert_eq!(
            g.check(&input(50, 0.0), &ctx(2, 0.0)),
            Verdict::Drop(Reason::TickReplayed)
        );
        assert!(g.check(&input(121, 0.0), &ctx(2, 0.0)).is_accept());
        assert_eq!(
            g.check(&input(200, 0.0), &ctx(3, 0.0)),
            Verdict::Drop(Reason::TickAhead)
        );
        assert_eq!(g.last_tick(), Some(121));
    }

    #[test]
    fn timer_hack_is_kicked() {
        let mut g = guard();
        let mut verdict = Verdict::Accept;
        for i in 0..400u64 {
            let now_tick = i / 2;
            verdict = g.check(&input(i + 1, 0.0), &ctx(now_tick, 0.0));
            if matches!(verdict, Verdict::Kick(_)) {
                break;
            }
        }
        assert_eq!(verdict, Verdict::Kick(Reason::TickAhead));
    }

    #[test]
    fn lag_gives_bounded_credit() {
        let mut g = guard();
        assert!(g.check(&input(1, 0.0), &ctx(0, 0.0)).is_accept());
        let late = ctx(1000, 0.0);
        assert!(g.check(&input(2, 0.0), &late).is_accept());
        let allowed =
            2 + MovementConfig::default().max_tick_lag + MovementConfig::default().max_ticks_ahead;
        for tick in 3..=allowed {
            assert!(g.check(&input(tick, 0.0), &late).is_accept(), "tick {tick}");
        }
        assert_eq!(
            g.check(&input(allowed + 1, 0.0), &late),
            Verdict::Drop(Reason::TickAhead)
        );
    }

    #[test]
    fn speed_teleport_and_range_are_rolled_back() {
        let mut g = guard();
        assert_eq!(
            g.check(&input(1, 1.5), &ctx(1, 0.0)),
            Verdict::Rollback(Reason::Speed)
        );
        assert_eq!(
            g.check(&input(2, 20.0), &ctx(2, 0.0)),
            Verdict::Rollback(Reason::Teleport)
        );
        assert!(g.check(&input(5, 2.5), &ctx(5, 0.0)).is_accept());
        let mut far = input(6, 0.0);
        far.position.y = 1.0e9;
        assert_eq!(
            g.check(&far, &ctx(6, 0.0)),
            Verdict::Rollback(Reason::OutOfRange)
        );
        let mut stick = input(7, 0.0);
        stick.raw_move_vector.x = 1.5;
        assert_eq!(
            g.check(&stick, &ctx(7, 0.0)),
            Verdict::Rollback(Reason::OutOfRange)
        );
        let mut look = input(8, 0.0);
        look.pitch = 91.0;
        assert_eq!(
            g.check(&look, &ctx(8, 0.0)),
            Verdict::Rollback(Reason::OutOfRange)
        );
        let mut tp = input(9, 500.0);
        tp.input_flags.insert(InputFlag::HandledTeleport);
        let pending = MoveContext {
            teleport_pending: true,
            ..ctx(9, 0.0)
        };
        assert!(g.check(&tp, &pending).is_accept());
    }

    #[test]
    fn flying_without_the_ability_is_rolled_back_then_kicked() {
        let mut g = guard();
        let mut verdict = Verdict::Accept;
        for tick in 1..=MovementConfig::default().strikes_to_kick as u64 {
            let mut fly = input(tick, 0.0);
            fly.input_flags.insert(InputFlag::StartFlying);
            verdict = g.check(&fly, &ctx(tick, 0.0));
            if tick == 1 {
                assert_eq!(verdict, Verdict::Rollback(Reason::Flight));
            }
        }
        assert_eq!(verdict, Verdict::Kick(Reason::Flight));
        let mut g = guard();
        let mut fly = input(1, 0.0);
        fly.input_flags.insert(InputFlag::StartFlying);
        let allowed = MoveContext {
            may_fly: true,
            ..ctx(1, 0.0)
        };
        assert!(g.check(&fly, &allowed).is_accept());
    }

    #[test]
    fn repeated_corrections_kick() {
        let mut g = guard();
        let limit = MovementConfig::default().corrections_to_kick;
        for i in 1..limit {
            assert!(g.on_correction(TICK * (i * 5)).is_accept());
        }
        assert_eq!(
            g.on_correction(TICK * (limit * 5)),
            Verdict::Kick(Reason::Corrections)
        );
        assert_eq!(
            g.check(&input(1, 0.0), &ctx(1, 0.0)),
            Verdict::Kick(Reason::Corrections)
        );
    }
}
