#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::time::Duration;

use lesslands_guard::{GuardConfig, MoveContext, PlayerGuard, Reason, Verdict};
use lesslands_proto::packets::common::Vec3;
use lesslands_proto::packets::movement::CorrectPlayerMovePrediction;
use lesslands_proto::packets::player_auth_input::{InputFlag, PlayerAuthInput};

use crate::movement::aabb::{length, sub, vec3};
use crate::movement::constants::{MAX_AXIS_VELOCITY, PLAYER_HEIGHT_OFFSET};
use crate::movement::correction::{self, CorrectionConfig, Divergence};
use crate::movement::history::{RewindHistory, Snapshot};
use crate::movement::physics::{self, Body, Controls, StepOutcome};
use crate::movement::world::BlockQuery;
use crate::survival::{Motion, MotionTracker};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlayerConfig {
    pub guard: GuardConfig,
    pub correction: CorrectionConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputContext {
    pub now: Duration,
    pub server_tick: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rotation {
    pub pitch: f32,
    pub yaw: f32,
    pub head_yaw: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LastInput {
    pub tick: u64,
    pub controls: Controls,
}

#[must_use]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputOutcome {
    pub verdict: Verdict,
    pub correction: Option<CorrectPlayerMovePrediction>,
}

impl InputOutcome {
    const fn of(verdict: Verdict) -> Self {
        Self {
            verdict,
            correction: None,
        }
    }
}

#[must_use]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickOutcome {
    pub verdict: Verdict,
    pub teleport: Option<Vec3>,
    pub simulated: u64,
}

pub const UNMEASURED_ROUND_TRIP: Duration = Duration::from_millis(500);
pub const MAX_SETTLING_ROUND_TRIP: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingTeleport {
    since: Option<Duration>,
    sent: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct Player {
    body: Body,
    rotation: Rotation,
    last_input: Option<LastInput>,
    history: RewindHistory,
    guard: PlayerGuard,
    config: CorrectionConfig,
    may_fly: bool,
    flying: bool,
    pending_teleport: Option<Vec3>,
    teleport_clock: PendingTeleport,
    last_correction: Option<u64>,
    episode: Option<u64>,
    force_correction: bool,
    motion: MotionTracker,
    frozen: bool,
}

impl Player {
    pub fn new(feet: Vec3, config: &PlayerConfig, now: Duration) -> Self {
        Self {
            body: Body::at_feet(feet),
            rotation: Rotation::default(),
            last_input: None,
            history: RewindHistory::new(),
            guard: PlayerGuard::new(&config.guard, now),
            config: config.correction.sanitized(),
            may_fly: false,
            flying: false,
            pending_teleport: Some(feet),
            teleport_clock: PendingTeleport {
                since: None,
                sent: None,
            },
            last_correction: None,
            episode: None,
            force_correction: false,
            motion: MotionTracker::default(),
            frozen: false,
        }
    }

    pub fn body(&self) -> &Body {
        &self.body
    }

    pub fn feet(&self) -> Vec3 {
        self.body.feet()
    }

    pub fn network_position(&self) -> Vec3 {
        self.body.network_position()
    }

    pub fn on_ground(&self) -> bool {
        self.body.on_ground
    }

    pub fn rotation(&self) -> Rotation {
        self.rotation
    }

    pub fn set_rotation(&mut self, rotation: Rotation) {
        if rotation.pitch.is_finite() && rotation.yaw.is_finite() && rotation.head_yaw.is_finite() {
            self.rotation = rotation;
        }
    }

    pub fn last_input(&self) -> Option<&LastInput> {
        self.last_input.as_ref()
    }

    pub fn history(&self) -> &RewindHistory {
        &self.history
    }

    pub fn guard(&self) -> &PlayerGuard {
        &self.guard
    }

    pub fn guard_mut(&mut self) -> &mut PlayerGuard {
        &mut self.guard
    }

    pub fn teleport_pending(&self) -> bool {
        self.pending_teleport.is_some()
    }

    pub fn may_fly(&self) -> bool {
        self.may_fly
    }

    pub fn set_may_fly(&mut self, may_fly: bool) {
        self.may_fly = may_fly;
        self.flying &= may_fly;
    }

    pub fn is_flying(&self) -> bool {
        self.flying
    }

    pub fn is_frozen(&self) -> bool {
        self.frozen
    }

    pub fn freeze(&mut self) {
        self.frozen = true;
        self.motion.reset();
    }

    pub fn respawn(&mut self, feet: Vec3) {
        self.frozen = false;
        self.teleport(feet);
    }

    pub fn take_motion(&mut self) -> Motion {
        self.motion.take()
    }

    pub fn fall_distance(&self) -> f32 {
        self.motion.fall_distance(self.body.feet().y)
    }

    fn simulate<W: BlockQuery + ?Sized>(&mut self, controls: &Controls, world: &W) -> StepOutcome {
        let before = self.body;
        let outcome = physics::step(&mut self.body, controls, world);
        self.motion.record(&before, &self.body, world);
        outcome
    }

    pub fn teleport(&mut self, feet: Vec3) {
        self.motion.reset();
        self.body = Body::at_feet(feet);
        self.flying = false;
        self.pending_teleport = Some(feet);
        self.teleport_clock = PendingTeleport {
            since: None,
            sent: None,
        };
        self.history.clear();
        self.force_correction = false;
        self.episode = None;
    }

    pub fn rollback(&mut self) {
        self.force_correction = true;
    }

    pub fn rewind_to(&mut self, tick: u64) -> bool {
        match self.history.truncate_after(tick) {
            Some(snapshot) => {
                self.body = snapshot.body;
                self.force_correction = true;
                true
            }
            None => false,
        }
    }

    pub fn on_server_tick<W: BlockQuery + ?Sized>(
        &mut self,
        ctx: InputContext,
        world: &W,
    ) -> TickOutcome {
        let mut outcome = TickOutcome {
            verdict: Verdict::Accept,
            teleport: None,
            simulated: 0,
        };
        if self.frozen {
            self.guard.movement.forgive_lag(ctx.now);
            return outcome;
        }
        if self.pending_teleport.is_some() {
            self.watch_teleport(ctx.now, &mut outcome);
            return outcome;
        }
        if self.flying {
            self.guard.movement.forgive_lag(ctx.now);
            return outcome;
        }
        if let Some((first, count)) = self.guard.movement.autonomous_steps(ctx.now) {
            let controls = Controls {
                yaw: self.rotation.yaw,
                ..Controls::default()
            };
            for tick in first..first.saturating_add(count) {
                let _ = self.simulate(&controls, world);
                self.remember(tick, ctx.server_tick);
            }
            outcome.simulated = count;
        }
        outcome
    }

    fn watch_teleport(&mut self, now: Duration, outcome: &mut TickOutcome) {
        let config = *self.guard.movement.config();
        let since = *self.teleport_clock.since.get_or_insert(now);
        let sent = *self.teleport_clock.sent.get_or_insert(now);
        if now.saturating_sub(since) >= config.teleport_timeout {
            outcome.verdict = self.guard.movement.teleport_expired();
            self.pending_teleport = None;
            self.guard.movement.forgive_lag(now);
            self.force_correction = true;
            return;
        }
        if now.saturating_sub(sent) >= config.teleport_resend {
            self.teleport_clock.sent = Some(now);
            outcome.teleport = Some(self.body.network_position());
        }
    }

    pub fn handle_input<W: BlockQuery + ?Sized>(
        &mut self,
        input: &PlayerAuthInput,
        ctx: InputContext,
        world: &W,
    ) -> InputOutcome {
        if self.frozen {
            return InputOutcome::of(Verdict::Drop(Reason::LifeState));
        }
        let settling = self.settling(input.tick);
        let move_ctx = MoveContext {
            now: ctx.now,
            server_position: self.body.network_position(),
            may_fly: self.may_fly,
            teleport_pending: self.pending_teleport.is_some(),
            settling,
        };
        let mut verdict = self.guard.movement.check(input, &move_ctx);
        let actions = action_count(input);
        if verdict.is_accept() && actions > 0 {
            verdict = self.guard.budgets.on_actions(ctx.now, input.tick, actions);
        }
        match verdict {
            Verdict::Accept => self.accept(input, ctx, world, None),
            Verdict::Rollback(Reason::OutOfRange | Reason::Flight) => {
                self.guard.movement.record_step(input.tick);
                self.force_correction = true;
                self.remember(input.tick, ctx.server_tick);
                let (correction, _) = self.correct(input.tick, ctx, false);
                InputOutcome {
                    verdict,
                    correction,
                }
            }
            Verdict::Rollback(_) => self.accept(input, ctx, world, Some(verdict)),
            Verdict::Drop(Reason::TickReplayed) if self.guard.movement.take_resync() => {
                let (correction, _) = self.correct(input.tick, ctx, false);
                InputOutcome {
                    verdict,
                    correction,
                }
            }
            _ => InputOutcome::of(verdict),
        }
    }

    fn settling(&self, tick: u64) -> bool {
        let Some(label) = self.episode else {
            return false;
        };
        let round_trip = self
            .guard
            .latency
            .median()
            .unwrap_or(UNMEASURED_ROUND_TRIP)
            .min(MAX_SETTLING_ROUND_TRIP);
        let rtt_ticks = u64::try_from(round_trip.as_millis() / 50).unwrap_or(u64::MAX);
        let grace = rtt_ticks.saturating_add(self.guard.movement.config().correction_grace_ticks);
        tick <= label.saturating_add(grace)
    }

    fn accept<W: BlockQuery + ?Sized>(
        &mut self,
        input: &PlayerAuthInput,
        ctx: InputContext,
        world: &W,
        refused: Option<Verdict>,
    ) -> InputOutcome {
        self.guard.movement.record_step(input.tick);
        self.rotation = Rotation {
            pitch: input.pitch,
            yaw: input.yaw,
            head_yaw: input.head_yaw,
        };
        let controls = Controls::from_input(input);
        self.last_input = Some(LastInput {
            tick: input.tick,
            controls,
        });
        let verdict = refused.unwrap_or(Verdict::Accept);
        let flags = input.input_flags;
        if self.pending_teleport.is_some() {
            let close = length(sub(input.position, self.body.network_position()))
                <= self.config.teleport_accept_distance;
            if close || flags.contains(InputFlag::HandledTeleport) {
                self.pending_teleport = None;
                self.guard.movement.forgive_lag(ctx.now);
            }
            self.remember(input.tick, ctx.server_tick);
            return InputOutcome::of(verdict);
        }
        if flags.contains(InputFlag::StopFlying) || !self.may_fly {
            self.flying = false;
        } else if flags.contains(InputFlag::StartFlying) {
            self.flying = true;
        }
        if self.flying {
            self.follow_client(input);
            self.remember(input.tick, ctx.server_tick);
            return InputOutcome::of(verdict);
        }
        let outcome = self.simulate(&controls, world);
        self.remember(input.tick, ctx.server_tick);
        let divergence = Divergence::measure(&self.body, input.position, input.delta);
        let settling = self.settling(input.tick);
        if !divergence.exceeds(&self.config) {
            if self.episode.is_some_and(|label| input.tick > label) {
                self.episode = None;
            }
            if !self.force_correction {
                return InputOutcome::of(verdict);
            }
        }
        if settling && !self.force_correction {
            return InputOutcome::of(verdict);
        }
        let strike = refused.is_none() && outcome == StepOutcome::Moved && !self.force_correction;
        let (correction, struck) = self.correct(input.tick, ctx, strike);
        InputOutcome {
            verdict: verdict.worst(struck),
            correction,
        }
    }

    fn follow_client(&mut self, input: &PlayerAuthInput) {
        self.motion.reset_fall();
        let feet = sub(input.position, vec3(0.0, PLAYER_HEIGHT_OFFSET, 0.0));
        let clamp = |v: f32| v.clamp(-MAX_AXIS_VELOCITY, MAX_AXIS_VELOCITY);
        self.body = Body {
            velocity: vec3(
                clamp(input.delta.x),
                clamp(input.delta.y),
                clamp(input.delta.z),
            ),
            sprinting: self.body.sprinting,
            ..Body::at_feet(feet)
        };
    }

    fn remember(&mut self, tick: u64, server_tick: u64) {
        self.history.push(Snapshot {
            tick,
            server_tick,
            body: self.body,
        });
    }

    fn correct(
        &mut self,
        tick: u64,
        ctx: InputContext,
        strike: bool,
    ) -> (Option<CorrectPlayerMovePrediction>, Verdict) {
        let due = self.last_correction.is_none_or(|last| {
            ctx.server_tick.saturating_sub(last) >= self.config.min_interval_ticks
        });
        if !due {
            return (None, Verdict::Accept);
        }
        self.last_correction = Some(ctx.server_tick);
        self.force_correction = false;
        self.episode = Some(tick);
        let verdict = if strike {
            self.guard.movement.on_correction(ctx.now)
        } else {
            Verdict::Accept
        };
        let correction =
            correction::correction(&self.body, self.rotation.pitch, self.rotation.yaw, tick);
        (Some(correction), verdict)
    }
}

fn action_count(input: &PlayerAuthInput) -> u32 {
    let blocks = input.block_actions.as_ref().map_or(0, Vec::len);
    let item = usize::from(input.item_interaction.is_some());
    u32::try_from(blocks.saturating_add(item)).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_guard::Reason;
    use lesslands_proto::packets::common::{BlockPos as WireBlockPos, Vec2};
    use lesslands_proto::packets::player_auth_input::{PlayerAction, PlayerBlockAction};

    use crate::movement::aabb::add;
    use crate::movement::testkit::{
        ClientModel, SURFACE, TestResult, TestWorld, base_input, flat, input_for, script, walk,
    };
    use crate::movement::world::{Shape, WorldView};

    const SPAWN: Vec3 = vec3(0.5, SURFACE, 0.5);
    const FIRST_TICK: u64 = 1000;

    fn ctx(step: u64) -> InputContext {
        InputContext {
            now: Duration::from_millis(50 * step),
            server_tick: step,
        }
    }

    pub(crate) fn enforcing() -> PlayerConfig {
        let mut config = PlayerConfig::default();
        config.guard.movement.enforce = true;
        config
    }

    fn measured(player: &mut Player, round_trip: Duration) {
        for i in 0..3u64 {
            let _ = player
                .guard_mut()
                .latency
                .on_sample(Duration::from_secs(i), round_trip);
        }
    }

    fn joined<W: BlockQuery + ?Sized>(world: &W, feet: Vec3) -> (Player, ClientModel) {
        joined_with(world, feet, &enforcing())
    }

    fn joined_with<W: BlockQuery + ?Sized>(
        world: &W,
        feet: Vec3,
        config: &PlayerConfig,
    ) -> (Player, ClientModel) {
        let mut player = Player::new(feet, config, Duration::ZERO);
        let mut client = ClientModel::new(feet, FIRST_TICK);
        let ack = client.acknowledge_spawn();
        assert_eq!(
            player.handle_input(&ack, ctx(0), world),
            InputOutcome::of(Verdict::Accept)
        );
        assert!(!player.teleport_pending());
        (player, client)
    }

    fn jitter(t: u64, amount: f32) -> f32 {
        let phase = (t.wrapping_mul(2_654_435_761) % 1000) as f32 / 1000.0;
        (phase * 2.0 - 1.0) * amount
    }

    fn replay<W: BlockQuery + ?Sized>(
        world: &W,
        ticks: u64,
        noise: f32,
    ) -> (Player, ClientModel, usize, f32) {
        let (mut player, mut client) = joined(world, SPAWN);
        let mut corrections = 0;
        let mut highest = f32::MIN;
        for t in 0..ticks {
            let mut input = client.next(&script(t), world);
            input.position.x += jitter(t, noise);
            input.position.z += jitter(t + 7, noise);
            let out = player.handle_input(&input, ctx(t + 1), world);
            assert_eq!(out.verdict, Verdict::Accept, "tick {t}");
            corrections += usize::from(out.correction.is_some());
            if player.on_ground() {
                highest = highest.max(player.feet().y);
            }
        }
        (player, client, corrections, highest)
    }

    #[test]
    fn honest_client_replay_needs_no_correction() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (player, client, corrections, _) = replay(&view, 260, 0.0);
        assert_eq!(corrections, 0);
        assert_eq!(player.feet(), client.body.feet());
        assert_eq!(player.body().velocity, client.body.velocity);
        assert_eq!(player.history().len(), 40);
        assert_eq!(player.history().latest().map(|s| s.tick), Some(client.tick));
        assert_eq!(player.last_input().map(|i| i.tick), Some(client.tick));
        assert!(player.feet().x > 1.0);
        Ok(())
    }

    #[test]
    fn honest_client_with_float_noise_needs_no_correction() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (_, _, corrections, _) = replay(&view, 260, 0.05);
        assert_eq!(corrections, 0);
        Ok(())
    }

    #[test]
    fn honest_client_stepping_onto_slabs_needs_no_correction() {
        let mut world = TestWorld::flat();
        world.floor_top = -60;
        for x in 3..12 {
            for z in -20..20 {
                world.set(x, -60, z, TestWorld::slab());
            }
        }
        let (_, _, corrections, highest) = replay(&world, 260, 0.0);
        assert_eq!(corrections, 0);
        assert_eq!(highest, SURFACE + 0.5);
    }

    #[test]
    fn speed_hack_is_corrected_then_kicked() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        measured(&mut player, Duration::from_millis(40));
        let mut corrections = 0;
        let mut last = Verdict::Accept;
        for t in 1..600u64 {
            client.next(&walk(0.0), &view);
            client.body.bounds = client.body.bounds.offset(vec3(0.0, 0.0, 0.08));
            let input = input_for(&client.body, &walk(0.0), client.tick);
            let out = player.handle_input(&input, ctx(t), &view);
            if let Some(c) = out.correction {
                corrections += 1;
                assert!(c.position.z < input.position.z);
                client.body = Body {
                    velocity: c.delta,
                    on_ground: c.on_ground,
                    ..Body::at_feet(sub(c.position, vec3(0.0, PLAYER_HEIGHT_OFFSET, 0.0)))
                };
            }
            last = out.verdict;
            if matches!(last, Verdict::Kick(_)) {
                break;
            }
        }
        assert!(corrections >= 10, "{corrections} corrections");
        assert_eq!(last, Verdict::Kick(Reason::Corrections));
        Ok(())
    }

    #[test]
    fn blatant_speed_is_rolled_back_with_a_correction() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        let before = player.feet();
        client.body.bounds = client.body.bounds.offset(vec3(0.0, 0.0, 3.0));
        let input = client.next(&walk(0.0), &view);
        let out = player.handle_input(&input, ctx(1), &view);
        assert_eq!(out.verdict, Verdict::Rollback(Reason::Speed));
        let correction = out.correction.ok_or("no correction")?;
        assert_eq!(correction.tick, input.tick);
        assert_eq!(correction.position, player.network_position());
        let moved = length(sub(player.feet(), before));
        assert!(moved > 0.0 && moved < 0.5, "moved {moved}");
        assert_eq!(player.guard().movement.steps(), 2);
        Ok(())
    }

    #[test]
    fn hovering_is_corrected_downwards_then_kicked() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        measured(&mut player, Duration::from_millis(40));
        let hover = add(client.body.network_position(), vec3(0.0, 1.2, 0.0));
        let mut corrections = 0;
        let mut last = Verdict::Accept;
        for t in 1..600u64 {
            client.tick += 1;
            let mut input = base_input(hover, client.tick);
            input.raw_move_vector = Vec2 { x: 0.0, y: 0.0 };
            let out = player.handle_input(&input, ctx(t), &view);
            if let Some(c) = out.correction {
                corrections += 1;
                assert!(c.position.y < hover.y);
            }
            last = out.verdict;
            if matches!(last, Verdict::Kick(_)) {
                break;
            }
        }
        assert!(corrections >= 10);
        assert_eq!(last, Verdict::Kick(Reason::Corrections));
        assert_eq!(player.feet().y, SURFACE);
        Ok(())
    }

    #[test]
    fn flying_without_the_ability_is_refused() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        let mut input = client.next(&Controls::default(), &view);
        input.input_flags.insert(InputFlag::StartFlying);
        let out = player.handle_input(&input, ctx(1), &view);
        assert_eq!(out.verdict, Verdict::Rollback(Reason::Flight));
        assert!(out.correction.is_some());

        player.set_may_fly(true);
        let mut input = client.next(&Controls::default(), &view);
        input.input_flags.insert(InputFlag::StartFlying);
        input.position.y += 0.5;
        let out = player.handle_input(&input, ctx(10), &view);
        assert_eq!(out, InputOutcome::of(Verdict::Accept));
        assert_eq!(player.network_position(), input.position);
        Ok(())
    }

    #[test]
    fn non_finite_input_kicks_without_touching_the_state() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        let before = *player.body();
        let mut input = client.next(&walk(0.0), &view);
        input.position.x = f32::NAN;
        let out = player.handle_input(&input, ctx(1), &view);
        assert_eq!(out, InputOutcome::of(Verdict::Kick(Reason::NonFinite)));
        assert_eq!(player.body(), &before);
        let mut input = client.next(&walk(0.0), &view);
        input.delta.y = f32::INFINITY;
        let out = player.handle_input(&input, ctx(2), &view);
        assert_eq!(out.verdict, Verdict::Kick(Reason::NonFinite));
        Ok(())
    }

    #[test]
    fn replayed_input_is_dropped_silently() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        let input = client.next(&walk(0.0), &view);
        assert!(
            player
                .handle_input(&input, ctx(1), &view)
                .verdict
                .is_accept()
        );
        let after = player.feet();
        let out = player.handle_input(&input, ctx(2), &view);
        assert_eq!(out, InputOutcome::of(Verdict::Drop(Reason::TickReplayed)));
        assert_eq!(player.feet(), after);
        Ok(())
    }

    #[test]
    fn corrections_wait_for_the_client_to_settle() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        let mut sent = Vec::new();
        for t in 1..=20u64 {
            let mut input = client.next(&Controls::default(), &view);
            input.position.y += 0.5;
            if player
                .handle_input(&input, ctx(t), &view)
                .correction
                .is_some()
            {
                sent.push(t);
            }
        }
        assert_eq!(sent, vec![1, 16]);
        Ok(())
    }

    #[test]
    fn corrections_are_rate_limited() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        measured(&mut player, Duration::from_millis(40));
        let mut sent = Vec::new();
        for t in 1..=20u64 {
            let mut input = client.next(&Controls::default(), &view);
            input.position.y += 0.5;
            if player
                .handle_input(&input, ctx(t), &view)
                .correction
                .is_some()
            {
                sent.push(t);
            }
        }
        assert_eq!(sent, vec![1, 6, 11, 16]);
        Ok(())
    }

    #[test]
    fn rewind_restores_history_and_forces_a_correction() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        for t in 1..=30 {
            let input = client.next(&walk(0.0), &view);
            assert!(
                player
                    .handle_input(&input, ctx(t), &view)
                    .correction
                    .is_none()
            );
        }
        let target = client.tick - 10;
        let saved = player
            .history()
            .get(target)
            .map(|s| s.body)
            .ok_or("missing")?;
        assert!(player.rewind_to(target));
        assert_eq!(player.body(), &saved);
        assert!(!player.rewind_to(target + 5));
        assert!(!player.rewind_to(1));
        client.body = saved;
        let input = client.next(&walk(0.0), &view);
        let out = player.handle_input(&input, ctx(31), &view);
        assert_eq!(out.verdict, Verdict::Accept);
        assert_eq!(out.correction.map(|c| c.tick), Some(input.tick));
        player.rollback();
        let input = client.next(&walk(0.0), &view);
        let out = player.handle_input(&input, ctx(40), &view);
        assert!(out.correction.is_some());
        Ok(())
    }

    #[test]
    fn teleport_waits_for_the_client() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        let target = vec3(20.5, SURFACE, 20.5);
        player.teleport(target);
        assert!(player.teleport_pending());
        assert!(player.history().is_empty());
        for t in 1..5 {
            let input = client.next(&walk(0.0), &view);
            assert_eq!(
                player.handle_input(&input, ctx(t), &view),
                InputOutcome::of(Verdict::Accept)
            );
            assert_eq!(player.feet(), target);
        }
        client.body = Body::at_feet(target);
        let ack = client.acknowledge_spawn();
        assert!(player.handle_input(&ack, ctx(5), &view).verdict.is_accept());
        assert!(!player.teleport_pending());
        let input = client.next(&walk(0.0), &view);
        assert_eq!(
            player.handle_input(&input, ctx(6), &view),
            InputOutcome::of(Verdict::Accept)
        );
        Ok(())
    }

    #[test]
    fn too_many_actions_roll_back() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        let mut input = client.next(&Controls::default(), &view);
        let action = PlayerBlockAction {
            action: PlayerAction::START_BREAK,
            position: WireBlockPos { x: 0, y: -61, z: 0 },
            face: 1,
        };
        input.block_actions = Some(vec![action; 40]);
        let out = player.handle_input(&input, ctx(1), &view);
        assert_eq!(out.verdict, Verdict::Rollback(Reason::ActionsPerTick));
        assert!(out.correction.is_none());
        assert_eq!(player.last_input().map(|i| i.tick), Some(input.tick));
        Ok(())
    }

    #[test]
    fn actions_are_counted_per_client_tick() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined(&view, SPAWN);
        let action = PlayerBlockAction {
            action: PlayerAction::CONTINUE_DESTROY_BLOCK,
            position: WireBlockPos { x: 0, y: -61, z: 0 },
            face: 1,
        };
        let backlog: Vec<PlayerAuthInput> = (0..60)
            .map(|_| {
                let mut input = client.next(&Controls::default(), &view);
                input.block_actions = Some(vec![action]);
                input
            })
            .collect();
        for input in &backlog {
            let out = player.handle_input(input, ctx(60), &view);
            assert_eq!(out.verdict, Verdict::Accept, "tick {}", input.tick);
        }
        Ok(())
    }

    #[test]
    fn log_mode_reports_instead_of_kicking() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let (mut player, mut client) = joined_with(&view, SPAWN, &PlayerConfig::default());
        measured(&mut player, Duration::from_millis(40));
        let hover = add(client.body.network_position(), vec3(0.0, 1.2, 0.0));
        let mut corrections = 0;
        let mut reports = 0;
        for t in 1..600u64 {
            client.tick += 1;
            let input = base_input(hover, client.tick);
            let out = player.handle_input(&input, ctx(t), &view);
            assert!(!matches!(out.verdict, Verdict::Kick(_)), "tick {t}");
            corrections += usize::from(out.correction.is_some());
            if player.guard_mut().movement.take_suppressed().is_some() {
                reports += 1;
            }
        }
        assert!(corrections >= 100);
        assert!(reports >= 1);
        assert_eq!(player.feet().y, SURFACE);
        Ok(())
    }

    #[test]
    fn unknown_ground_is_not_simulated_into() {
        let mut world = TestWorld::flat();
        world.floor_top = -60;
        world.loaded = 2;
        world.set(0, -61, 0, Shape::Full);
        let mut player = Player::new(SPAWN, &PlayerConfig::default(), Duration::ZERO);
        let mut input = base_input(add(SPAWN, vec3(0.0, PLAYER_HEIGHT_OFFSET, 0.0)), 1);
        input.input_flags.insert(InputFlag::HandledTeleport);
        assert!(
            player
                .handle_input(&input, ctx(0), &world)
                .verdict
                .is_accept()
        );
        player.teleport(vec3(2.5, SURFACE, 0.5));
        let mut input = base_input(
            add(
                vec3(2.5, SURFACE, 0.5),
                vec3(0.0, PLAYER_HEIGHT_OFFSET, 0.0),
            ),
            2,
        );
        input.input_flags.insert(InputFlag::HandledTeleport);
        assert!(
            player
                .handle_input(&input, ctx(1), &world)
                .verdict
                .is_accept()
        );
        let mut client = Body::at_feet(vec3(2.5, SURFACE, 0.5));
        client.on_ground = true;
        for t in 3..40u64 {
            let input = input_for(&client, &walk(-90.0), t);
            let out = player.handle_input(&input, ctx(t), &world);
            assert!(!matches!(out.verdict, Verdict::Kick(_)));
        }
        assert!(player.feet().x < 3.0);
    }

    #[test]
    #[ignore = "benchmark: cargo test --release -p lesslands-sim -- --ignored --nocapture"]
    fn bench_movement_tick() -> TestResult {
        let flat = flat()?;
        let view = WorldView::new(&flat.region, &flat.solids);
        let mut client = ClientModel::new(SPAWN, FIRST_TICK);
        let ack = client.acknowledge_spawn();
        let trace: Vec<PlayerAuthInput> =
            (0..260).map(|t| client.next(&script(t), &view)).collect();
        let rounds = 2_000u64;
        let mut ticks = 0u64;
        let mut elapsed = Duration::ZERO;
        for _ in 0..rounds {
            let mut player = Player::new(SPAWN, &PlayerConfig::default(), Duration::ZERO);
            let _ = player.handle_input(&ack, ctx(0), &view);
            let start = std::time::Instant::now();
            for (i, input) in trace.iter().enumerate() {
                let out =
                    player.handle_input(std::hint::black_box(input), ctx(i as u64 + 1), &view);
                std::hint::black_box(out.correction);
            }
            elapsed += start.elapsed();
            ticks += trace.len() as u64;
        }
        println!(
            "movement tick (guard + physics + reconcile): {:.0} ns per player tick over {ticks} ticks",
            elapsed.as_nanos() as f64 / ticks as f64
        );
        Ok(())
    }
}
