use std::time::Instant;

use lesslands_guard::{Reason, Verdict};
use lesslands_proto::packets::ServerPacket;
use lesslands_proto::packets::block::{LevelEvent, UpdateBlock, level_event, update_flags};
use lesslands_proto::packets::common::{BlockPos as WireBlockPos, Vec3};
use lesslands_proto::packets::player_auth_input::{PlayerAction, PlayerAuthInput};
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::breaking::{PROGRESS_EPSILON, crack_speed};
use lesslands_world::{
    BreakConditions, BreakInfo, StateId, break_info, break_ticks_with, damage_per_tick_with,
};

use super::{Game, Mode, Session, Stage, codec};

pub const SLACK_TICKS: f64 = 1.0;
pub const MAX_PROGRESS_GAP: u64 = 20;
pub const REFUSAL_REPORT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);
pub const WATER: &[&str] = &["minecraft:water", "minecraft:flowing_water"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Breaking {
    pub pos: BlockPos,
    pub state: StateId,
    pub info: Option<BreakInfo>,
    pub progress: f64,
    pub damage: f64,
    pub last_tick: u64,
}

impl Breaking {
    pub fn advance(&mut self, tick: u64, damage: f64) -> bool {
        let gap = tick.saturating_sub(self.last_tick).min(MAX_PROGRESS_GAP);
        self.last_tick = self.last_tick.max(tick);
        self.progress += damage * gap as f64;
        let changed = (damage - self.damage).abs() > PROGRESS_EPSILON;
        self.damage = damage;
        changed
    }

    pub fn complete(&self) -> bool {
        self.info.is_none() || self.progress + SLACK_TICKS * self.damage >= 1.0 - PROGRESS_EPSILON
    }

    fn cracking(&self) -> bool {
        self.info.is_some() && self.damage < 1.0 - PROGRESS_EPSILON
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    OutOfReach,
    Unbreakable,
    TooFast,
    NotStarted,
    Changed,
    NotLoaded,
    Budget,
}

fn wire(pos: BlockPos) -> WireBlockPos {
    WireBlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    }
}

fn local(pos: WireBlockPos) -> BlockPos {
    BlockPos::new(pos.x, pos.y, pos.z)
}

fn corner(pos: BlockPos) -> Vec3 {
    Vec3 {
        x: pos.x as f32,
        y: pos.y as f32,
        z: pos.z as f32,
    }
}

pub fn within_reach(eye: Vec3, pos: BlockPos, reach: f32) -> bool {
    let dx = f64::from(eye.x) - (f64::from(pos.x) + 0.5);
    let dy = f64::from(eye.y) - (f64::from(pos.y) + 0.5);
    let dz = f64::from(eye.z) - (f64::from(pos.z) + 0.5);
    let reach = f64::from(reach);
    dx * dx + dy * dy + dz * dz <= reach * reach
}

fn actions_allowed(verdict: Verdict) -> bool {
    match verdict {
        Verdict::Accept => true,
        Verdict::Rollback(reason) => reason != Reason::ActionsPerTick,
        _ => false,
    }
}

impl Game {
    pub(super) fn block_actions(
        &mut self,
        s: &mut Session,
        p: &PlayerAuthInput,
        verdict: Verdict,
        now: Instant,
    ) {
        let allowed = s.stage == Stage::Playing && actions_allowed(verdict);
        if !allowed {
            self.refuse_actions(s, p, now);
            return;
        }
        self.advance_breaking(s, p.tick);
        let Some(actions) = &p.block_actions else {
            return;
        };
        for action in actions {
            let pos = local(action.position);
            match action.action {
                PlayerAction::START_BREAK => self.start_break(s, pos, p.tick, now),
                PlayerAction::CONTINUE_DESTROY_BLOCK => {
                    let same = s
                        .view
                        .as_ref()
                        .and_then(|v| v.breaking)
                        .is_some_and(|b| b.pos == pos);
                    if !same {
                        self.start_break(s, pos, p.tick, now);
                    }
                }
                PlayerAction::ABORT_BREAK => self.abort_break(s),
                PlayerAction::PREDICT_DESTROY_BLOCK => self.finish_break(s, pos, true, now),
                PlayerAction::STOP_BREAK => {
                    let done = s
                        .view
                        .as_ref()
                        .and_then(|v| v.breaking)
                        .is_some_and(|b| b.complete());
                    if done {
                        let pos = s.view.as_ref().and_then(|v| v.breaking).map(|b| b.pos);
                        if let Some(pos) = pos {
                            self.finish_break(s, pos, false, now);
                        }
                    } else {
                        self.abort_break(s);
                    }
                }
                _ => {}
            }
        }
    }

    fn refuse_actions(&mut self, s: &mut Session, p: &PlayerAuthInput, now: Instant) {
        let Some(actions) = &p.block_actions else {
            return;
        };
        self.abort_break(s);
        for action in actions {
            if action.action == PlayerAction::PREDICT_DESTROY_BLOCK {
                self.refuse(s, local(action.position), Refusal::Budget, now);
            }
        }
    }

    fn conditions(&self, s: &Session) -> BreakConditions {
        let Some(view) = s.view.as_ref() else {
            return BreakConditions::default();
        };
        let eye = view.player.network_position();
        let head = BlockPos::new(
            eye.x.floor() as i32,
            eye.y.floor() as i32,
            eye.z.floor() as i32,
        );
        let underwater = self
            .region
            .block(head)
            .and_then(|id| self.states.state(id))
            .is_some_and(|state| WATER.contains(&&*state.name));
        BreakConditions {
            on_ground: view.player.on_ground(),
            underwater,
            flying: false,
        }
    }

    fn advance_breaking(&mut self, s: &mut Session, tick: u64) {
        let conditions = self.conditions(s);
        let tool = self.held_tool(s);
        let Some(breaking) = s.view.as_mut().and_then(|v| v.breaking.as_mut()) else {
            return;
        };
        let Some(info) = breaking.info else {
            return;
        };
        let damage = damage_per_tick_with(info, conditions, tool.as_ref());
        if breaking.advance(tick, damage) && breaking.cracking() {
            let pos = breaking.pos;
            let speed = crack_speed(break_ticks_with(info, conditions, tool.as_ref()));
            self.crack(s, pos, level_event::UPDATE_BLOCK_CRACKING, speed);
        }
    }

    pub(super) fn reach(&self) -> f32 {
        match self.setup.game_mode {
            Mode::Survival => self.setup.guard.blocks.reach,
            Mode::Creative => self.setup.guard.blocks.creative_reach,
        }
    }

    fn in_reach(&self, s: &Session, pos: BlockPos) -> bool {
        s.view
            .as_ref()
            .is_some_and(|v| within_reach(v.player.network_position(), pos, self.reach()))
    }

    fn start_break(&mut self, s: &mut Session, pos: BlockPos, tick: u64, now: Instant) {
        self.abort_break(s);
        let Some(state) = self.region.block(pos) else {
            self.refuse(s, pos, Refusal::NotLoaded, now);
            return;
        };
        if state == self.states.air() {
            return;
        }
        if !self.in_reach(s, pos) {
            self.refuse(s, pos, Refusal::OutOfReach, now);
            return;
        }
        let info = match self.setup.game_mode {
            Mode::Creative => None,
            Mode::Survival => {
                let name = self.states.state(state).map(|b| &*b.name).unwrap_or("");
                let Some(info) = break_info(name) else {
                    self.refuse(s, pos, Refusal::Unbreakable, now);
                    return;
                };
                Some(info)
            }
        };
        let conditions = self.conditions(s);
        let tool = self.held_tool(s);
        let damage = info.map_or(1.0, |i| damage_per_tick_with(i, conditions, tool.as_ref()));
        let breaking = Breaking {
            pos,
            state,
            info,
            progress: damage,
            damage,
            last_tick: tick,
        };
        if let Some(view) = s.view.as_mut() {
            view.breaking = Some(breaking);
        }
        if let (true, Some(info)) = (breaking.cracking(), info) {
            let speed = crack_speed(break_ticks_with(info, conditions, tool.as_ref()));
            self.crack(s, pos, level_event::START_BLOCK_CRACKING, speed);
        }
    }

    fn abort_break(&mut self, s: &mut Session) {
        let Some(breaking) = s.view.as_mut().and_then(|v| v.breaking.take()) else {
            return;
        };
        if breaking.cracking() {
            self.crack(s, breaking.pos, level_event::STOP_BLOCK_CRACKING, 0);
        }
    }

    fn finish_break(&mut self, s: &mut Session, pos: BlockPos, predicted: bool, now: Instant) {
        let current = s.view.as_ref().and_then(|v| v.breaking);
        let breaking = match (current, self.setup.game_mode) {
            (Some(b), _) if b.pos == pos => b,
            (_, Mode::Creative) if predicted => {
                self.start_break(s, pos, 0, now);
                match s.view.as_ref().and_then(|v| v.breaking) {
                    Some(b) if b.pos == pos => b,
                    _ => return,
                }
            }
            _ if self.region.block(pos) == Some(self.states.air()) => return,
            _ => {
                self.refuse(s, pos, Refusal::NotStarted, now);
                return;
            }
        };
        self.abort_break(s);
        let refusal = if self.region.block(pos) != Some(breaking.state) {
            Some(Refusal::Changed)
        } else if !self.in_reach(s, pos) {
            Some(Refusal::OutOfReach)
        } else if !breaking.complete() {
            Some(Refusal::TooFast)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            self.refuse(s, pos, refusal, now);
            return;
        }
        let air = self.states.air();
        if self.region.set_block(pos, air).is_err() {
            self.refuse(s, pos, Refusal::NotLoaded, now);
            return;
        }
        self.items.wake(pos);
        self.block_broken(s);
        let ids = self.setup.ids;
        let old = self.states.network_id(breaking.state, ids).unwrap_or(0);
        if let Some(name) = self.states.state(breaking.state).map(|b| b.name.clone()) {
            self.block_loot(s, pos, &name);
        }
        self.block_removed(s, pos);
        let new = self.states.network_id(air, ids).unwrap_or(0);
        let centre = Vec3 {
            x: pos.x as f32 + 0.5,
            y: pos.y as f32 + 0.5,
            z: pos.z as f32 + 0.5,
        };
        self.broadcast(
            s,
            pos.chunk(),
            UpdateBlock {
                position: wire(pos),
                block_runtime_id: new,
                flags: update_flags::NETWORK,
                layer: 0,
            }
            .into(),
        );
        self.broadcast(
            s,
            pos.chunk(),
            LevelEvent {
                event: level_event::PARTICLES_DESTROY_BLOCK,
                position: centre,
                data: i32::from_ne_bytes(old.to_ne_bytes()),
            }
            .into(),
        );
    }

    fn crack(&mut self, s: &mut Session, pos: BlockPos, event: i32, data: i32) {
        self.broadcast(
            s,
            pos.chunk(),
            LevelEvent {
                event,
                position: corner(pos),
                data,
            }
            .into(),
        );
    }

    fn refuse(&mut self, s: &mut Session, pos: BlockPos, refusal: Refusal, now: Instant) {
        if let Some(state) = self.region.block(pos)
            && let Some(id) = self.states.network_id(state, self.setup.ids)
        {
            super::push(
                &mut s.pending,
                UpdateBlock {
                    position: wire(pos),
                    block_runtime_id: id,
                    flags: update_flags::NETWORK,
                    layer: 0,
                },
            );
        }
        let Some(view) = s.view.as_mut() else {
            return;
        };
        view.refused_breaks = view.refused_breaks.saturating_add(1);
        if view
            .break_reported
            .is_some_and(|last| now.saturating_duration_since(last) < REFUSAL_REPORT_INTERVAL)
        {
            return;
        }
        view.break_reported = Some(now);
        crate::info!(
            "{}: block break at {} {} {} refused ({refusal:?}, {} so far)",
            s.name.as_deref().unwrap_or("a player"),
            pos.x,
            pos.y,
            pos.z,
            view.refused_breaks
        );
    }

    pub(super) fn broadcast(&mut self, s: &mut Session, chunk: ChunkPos, packet: ServerPacket) {
        let bytes = match codec::encode_packet(&packet) {
            Ok(bytes) => bytes,
            Err(e) => {
                crate::error!("cannot encode a packet: {e}");
                return;
            }
        };
        let sees = |o: &Session| o.view.as_ref().is_some_and(|v| v.sent.contains(&chunk));
        for other in self.sessions.values_mut() {
            if sees(other) {
                other.pending.push(bytes.clone());
            }
        }
        if sees(s) {
            s.pending.push(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_world::BlockStates;
    use std::sync::LazyLock;

    type TestResult = Result<(), &'static str>;

    static AIR: LazyLock<Option<StateId>> =
        LazyLock::new(|| BlockStates::vanilla().ok().map(|s| s.air()));

    fn dirt() -> Result<Breaking, &'static str> {
        let info = break_info("minecraft:dirt");
        let damage = info.map_or(1.0, |i| {
            lesslands_world::damage_per_tick(
                i,
                BreakConditions {
                    on_ground: true,
                    ..BreakConditions::default()
                },
            )
        });
        Ok(Breaking {
            pos: BlockPos::new(0, -61, 0),
            state: (*AIR).ok_or("no block states")?,
            info,
            progress: damage,
            damage,
            last_tick: 100,
        })
    }

    #[test]
    fn dirt_breaks_after_fifteen_ticks_with_one_tick_of_slack() -> TestResult {
        let mut b = dirt()?;
        assert!(!b.complete());
        for tick in 101..113 {
            assert!(!b.advance(tick, b.damage));
            assert!(!b.complete(), "tick {tick}");
        }
        b.advance(113, b.damage);
        assert!(b.complete());
        Ok(())
    }

    #[test]
    fn gaps_and_replays_are_bounded() -> TestResult {
        let mut b = dirt()?;
        b.advance(99, b.damage);
        assert_eq!(b.last_tick, 100);
        assert!(!b.complete());
        b.advance(u64::MAX, b.damage);
        assert!(b.complete());
        let mut c = dirt()?;
        c.advance(100 + MAX_PROGRESS_GAP, c.damage / 5.0);
        assert!(!c.complete());
        Ok(())
    }

    #[test]
    fn a_rate_change_is_reported() -> TestResult {
        let mut b = dirt()?;
        let d = b.damage;
        assert!(b.advance(101, d / 5.0));
        assert!(!b.advance(102, d / 5.0));
        assert!(b.advance(103, d));
        Ok(())
    }

    #[test]
    fn reach_is_measured_to_the_block_centre() {
        let eye = Vec3 {
            x: 0.5,
            y: -58.38,
            z: 0.5,
        };
        assert!(within_reach(eye, BlockPos::new(0, -61, 0), 8.0));
        assert!(within_reach(eye, BlockPos::new(7, -59, 0), 8.0));
        assert!(!within_reach(eye, BlockPos::new(9, -61, 0), 8.0));
        assert!(!within_reach(
            Vec3 {
                x: f32::NAN,
                y: 0.0,
                z: 0.0
            },
            BlockPos::new(0, 0, 0),
            8.0
        ));
    }

    #[test]
    fn only_budget_refusals_block_actions() {
        assert!(actions_allowed(Verdict::Accept));
        assert!(actions_allowed(Verdict::Rollback(Reason::Speed)));
        assert!(!actions_allowed(Verdict::Rollback(Reason::ActionsPerTick)));
        assert!(!actions_allowed(Verdict::Drop(Reason::TickReplayed)));
        assert!(!actions_allowed(Verdict::Kick(Reason::NonFinite)));
    }
}
