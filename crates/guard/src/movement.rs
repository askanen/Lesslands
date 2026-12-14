use std::time::Duration;

use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::player_auth_input::{InputFlag, PlayerAuthInput};

use crate::config::{CLIENT_TICK, MovementConfig};
use crate::verdict::{Reason, Verdict};
use crate::window::EventWindow;

pub const DRIFT_TICKS_PER_ALLOWED_TICK: u64 = 1000;
pub const MAX_CATCH_UP_PER_CALL: u64 = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveContext {
    pub now: Duration,
    pub server_position: Vec3,
    pub may_fly: bool,
    pub teleport_pending: bool,
    pub settling: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TickCheck {
    Late,
    Refused(Reason),
}

#[derive(Debug, Clone)]
pub struct MovementGuard {
    config: MovementConfig,
    last_tick: Option<u64>,
    clock: Option<(u64, Duration)>,
    steps: u64,
    label: u64,
    late: u64,
    resync: bool,
    strikes: EventWindow,
    corrections: EventWindow,
    kicked: Option<Reason>,
    suppressed: Option<Reason>,
}

impl MovementGuard {
    pub fn new(config: &MovementConfig) -> Self {
        Self {
            config: config.sanitized(),
            last_tick: None,
            clock: None,
            steps: 0,
            label: 0,
            late: 0,
            resync: false,
            strikes: EventWindow::new(),
            corrections: EventWindow::new(),
            kicked: None,
            suppressed: None,
        }
    }

    pub fn config(&self) -> &MovementConfig {
        &self.config
    }

    pub fn last_tick(&self) -> Option<u64> {
        self.last_tick
    }

    pub fn steps(&self) -> u64 {
        self.steps
    }

    pub fn label(&self) -> u64 {
        self.label
    }

    pub fn take_resync(&mut self) -> bool {
        std::mem::take(&mut self.resync)
    }

    pub fn take_suppressed(&mut self) -> Option<Reason> {
        self.suppressed.take()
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
            Err(TickCheck::Late) => return Verdict::Drop(Reason::TickReplayed),
            Err(TickCheck::Refused(reason)) => {
                return self.violation(ctx.now, Verdict::Drop(reason));
            }
        };
        match self.check_values(input, ctx, gap) {
            Some(reason @ (Reason::Speed | Reason::Teleport)) if ctx.settling => {
                Verdict::Rollback(reason)
            }
            Some(reason) => self.violation(ctx.now, Verdict::Rollback(reason)),
            None => Verdict::Accept,
        }
    }

    pub fn record_step(&mut self, tick: u64) {
        self.steps = self.steps.saturating_add(1);
        self.label = self.label.max(tick);
    }

    pub fn autonomous_steps(&mut self, now: Duration) -> Option<(u64, u64)> {
        let (_, base_time) = self.clock?;
        let behind = elapsed_ticks(now, base_time).saturating_sub(self.steps);
        let due = behind
            .saturating_sub(self.config.max_tick_lag)
            .min(MAX_CATCH_UP_PER_CALL);
        if due == 0 {
            return None;
        }
        let first = self
            .label
            .max(self.last_tick.unwrap_or(0))
            .saturating_add(1);
        self.steps = self.steps.saturating_add(due);
        self.label = first.saturating_add(due - 1);
        Some((first, due))
    }

    pub fn forgive_lag(&mut self, now: Duration) {
        if let Some((_, base_time)) = self.clock {
            self.steps = self.steps.max(elapsed_ticks(now, base_time));
        }
    }

    pub fn on_correction(&mut self, now: Duration) -> Verdict {
        if let Some(reason) = self.kicked {
            return Verdict::Kick(reason);
        }
        let count = self.corrections.record(now, self.config.correction_window);
        if count >= self.config.corrections_to_kick {
            self.corrections.clear();
            return self.kick(Reason::Corrections, Verdict::Accept);
        }
        Verdict::Accept
    }

    pub fn teleport_expired(&mut self) -> Verdict {
        if let Some(reason) = self.kicked {
            return Verdict::Kick(reason);
        }
        self.kick(Reason::Teleport, Verdict::Accept)
    }

    fn kick(&mut self, reason: Reason, otherwise: Verdict) -> Verdict {
        if self.config.enforce {
            self.kicked = Some(reason);
            Verdict::Kick(reason)
        } else {
            self.suppressed = Some(reason);
            otherwise
        }
    }

    fn violation(&mut self, now: Duration, verdict: Verdict) -> Verdict {
        let count = self.strikes.record(now, self.config.strike_window);
        match verdict.reason() {
            Some(reason) if count >= self.config.strikes_to_kick => {
                self.strikes.clear();
                self.kick(reason, verdict)
            }
            _ => verdict,
        }
    }

    fn check_tick(&mut self, tick: u64, now: Duration) -> Result<u64, TickCheck> {
        if self.last_tick.is_some_and(|last| tick <= last) {
            return Err(TickCheck::Refused(Reason::TickReplayed));
        }
        let (base_tick, base_time) = match self.clock {
            Some(clock) => clock,
            None => {
                self.clock = Some((tick, now));
                self.label = tick.saturating_sub(1);
                (tick, now)
            }
        };
        let elapsed = elapsed_ticks(now, base_time);
        let allowed = base_tick
            .saturating_add(elapsed)
            .saturating_add(self.config.max_ticks_ahead)
            .saturating_add(elapsed / DRIFT_TICKS_PER_ALLOWED_TICK);
        if tick > allowed {
            return Err(TickCheck::Refused(Reason::TickAhead));
        }
        if tick <= self.label {
            self.last_tick = Some(tick);
            self.resync = true;
            self.late = self.late.saturating_add(1);
            if self.late > self.config.max_tick_lag {
                self.label = tick;
                self.late = 0;
                self.steps = self.steps.max(elapsed);
            }
            return Err(TickCheck::Late);
        }
        self.late = 0;
        if self.steps >= elapsed.saturating_add(self.config.max_ticks_ahead) {
            self.last_tick = Some(tick);
            self.resync = true;
            return Err(TickCheck::Late);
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
        if ctx.teleport_pending || ctx.may_fly {
            return None;
        }
        let s = ctx.server_position;
        let (dx, dy, dz) = (p.x - s.x, p.y - s.y, p.z - s.z);
        if (dx * dx + dy * dy + dz * dz).sqrt() > c.max_teleport_distance {
            return Some(Reason::Teleport);
        }
        if (dx * dx + dz * dz).sqrt() > c.max_horizontal_speed * gap as f32 {
            return Some(Reason::Speed);
        }
        None
    }
}

fn elapsed_ticks(now: Duration, base: Duration) -> u64 {
    let ticks = now.saturating_sub(base).as_millis() / CLIENT_TICK.as_millis();
    u64::try_from(ticks).unwrap_or(u64::MAX)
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
            item_stack_request: None,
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
            settling: false,
        }
    }

    fn guard() -> MovementGuard {
        MovementGuard::new(&MovementConfig {
            enforce: true,
            ..MovementConfig::default()
        })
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
    fn being_behind_real_time_is_never_punished() {
        let mut g = guard();
        assert!(g.check(&input(1, 0.0), &ctx(0, 0.0)).is_accept());
        let late = ctx(1000, 0.0);
        for tick in 2..=1021 {
            assert!(g.check(&input(tick, 0.0), &late).is_accept(), "tick {tick}");
        }
        assert_eq!(
            g.check(&input(1023, 0.0), &late),
            Verdict::Drop(Reason::TickAhead)
        );
    }

    #[test]
    fn audit_grd01_a_backlog_after_a_stall_is_not_kicked() {
        for stall in [60u64, 125, 131, 140, 400, 2000] {
            let mut g = guard();
            for t in 0..20u64 {
                assert!(g.check(&input(1000 + t, 0.0), &ctx(t, 0.0)).is_accept());
            }
            let arrival = ctx(19 + stall, 0.0);
            for t in 20..20 + stall {
                let v = g.check(&input(1000 + t, 0.0), &arrival);
                assert!(v.is_accept(), "stall {stall}: tick {t}: {v:?}");
            }
        }
    }

    #[test]
    fn slow_clock_drift_is_tolerated() {
        let mut g = guard();
        for step in 0..72_000u64 {
            let now = ctx(step, 0.0).now;
            let tick = 1000 + step + step / 2000;
            let v = g.check(&input(tick, 0.0), &MoveContext { now, ..ctx(0, 0.0) });
            assert!(v.is_accept(), "step {step}: {v:?}");
        }
    }

    #[test]
    fn autonomous_steps_keep_the_body_within_the_lag_allowance() {
        let mut g = guard();
        let lag = MovementConfig::default().max_tick_lag;
        assert_eq!(g.autonomous_steps(Duration::ZERO), None);
        assert!(g.check(&input(500, 0.0), &ctx(0, 0.0)).is_accept());
        g.record_step(500);
        assert_eq!(g.autonomous_steps(ctx(lag, 0.0).now), None);
        assert_eq!(g.autonomous_steps(ctx(lag + 2, 0.0).now), Some((501, 1)));
        assert_eq!(g.steps(), 2);
        assert_eq!(g.label(), 501);
        let far = ctx(lag + 1000, 0.0).now;
        let mut total = 0;
        while let Some((_, n)) = g.autonomous_steps(far) {
            assert!(n <= MAX_CATCH_UP_PER_CALL);
            total += n;
        }
        assert_eq!(g.steps(), 2 + total);
        assert_eq!(g.steps() + lag, 1000 + lag);
        assert_eq!(
            g.check(&input(510, 0.0), &ctx(lag + 1000, 0.0)),
            Verdict::Drop(Reason::TickReplayed)
        );
        assert!(g.take_resync());
        assert!(!g.take_resync());
        assert_eq!(g.strikes.count(far, Duration::from_secs(60)), 0);
        g.forgive_lag(ctx(lag + 2000, 0.0).now);
        assert_eq!(g.autonomous_steps(ctx(lag + 2000, 0.0).now), None);
    }

    #[test]
    fn a_client_whose_ticks_stay_behind_is_relabelled() {
        let mut g = guard();
        let lag = MovementConfig::default().max_tick_lag;
        assert!(g.check(&input(1, 0.0), &ctx(0, 0.0)).is_accept());
        g.record_step(1);
        let mut now = 400u64;
        while g.autonomous_steps(ctx(now, 0.0).now).is_some() {}
        let mut tick = 2u64;
        let mut dropped = 0;
        for _ in 0..400 {
            now += 1;
            while g.autonomous_steps(ctx(now, 0.0).now).is_some() {}
            let v = g.check(&input(tick, 0.0), &ctx(now, 0.0));
            assert!(
                matches!(v, Verdict::Accept | Verdict::Drop(Reason::TickReplayed)),
                "tick {tick}: {v:?}"
            );
            if v.is_accept() {
                g.record_step(tick);
            } else {
                dropped += 1;
            }
            tick += 1;
        }
        assert_eq!(dropped, lag + 1);
        assert_eq!(g.label(), tick - 1);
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
        let far = MoveContext {
            may_fly: true,
            ..ctx(2, -500.0)
        };
        assert!(g.check(&input(2, 0.0), &far).is_accept());
    }

    #[test]
    fn steps_beyond_real_time_are_dropped_without_a_strike() {
        let mut g = guard();
        for tick in 1..=20u64 {
            assert!(g.check(&input(tick, 0.0), &ctx(0, 0.0)).is_accept());
            g.record_step(tick);
        }
        assert_eq!(
            g.check(&input(21, 0.0), &ctx(0, 0.0)),
            Verdict::Drop(Reason::TickReplayed)
        );
        assert!(g.take_resync());
        assert!(g.check(&input(22, 0.0), &ctx(1, 0.0)).is_accept());
        assert_eq!(g.strikes.count(Duration::ZERO, Duration::from_secs(60)), 0);
    }

    #[test]
    fn settling_inputs_are_rolled_back_without_a_strike() {
        let mut g = guard();
        for tick in 1..=50u64 {
            let settling = MoveContext {
                settling: true,
                ..ctx(tick, 0.0)
            };
            assert_eq!(
                g.check(&input(tick, 1.5), &settling),
                Verdict::Rollback(Reason::Speed)
            );
        }
        assert_eq!(
            g.check(&input(51, 1.5), &ctx(51, 0.0)),
            Verdict::Rollback(Reason::Speed)
        );
    }

    #[test]
    fn log_mode_replaces_movement_kicks_with_a_report() {
        let mut g = MovementGuard::new(&MovementConfig::default());
        let limit = u64::from(MovementConfig::default().strikes_to_kick);
        let mut reports = 0;
        for tick in 1..=limit * 3 {
            let mut fly = input(tick, 0.0);
            fly.input_flags.insert(InputFlag::StartFlying);
            assert_eq!(
                g.check(&fly, &ctx(tick, 0.0)),
                Verdict::Rollback(Reason::Flight)
            );
            if let Some(reason) = g.take_suppressed() {
                assert_eq!(reason, Reason::Flight);
                reports += 1;
            }
        }
        assert_eq!(reports, 3);
        for i in 1..=u32::try_from(limit * 4).unwrap_or(0) {
            assert!(g.on_correction(TICK * i).is_accept());
        }
        assert_eq!(g.take_suppressed(), Some(Reason::Corrections));
        assert!(g.teleport_expired().is_accept());
        assert_eq!(g.take_suppressed(), Some(Reason::Teleport));
        let mut bad = input(1000, 0.0);
        bad.position.x = f32::NAN;
        assert_eq!(
            g.check(&bad, &ctx(100, 0.0)),
            Verdict::Kick(Reason::NonFinite)
        );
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
