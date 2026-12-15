use std::time::Instant;

use lesslands_net::session::SessionId;
use lesslands_proto::packets::movement::{Attribute, MoveMode, MovePlayer, TeleportData};
use lesslands_proto::packets::survival::{
    ActorEvent, PlayerActionPacket, RESPAWN_ACTION, Respawn, RespawnState, Text, actor_event,
};
use lesslands_proto::packets::{PlayerAuthInput, UpdateAttributes};
use lesslands_sim::movement::{FluidKind, WorldView, eye_fluid};
use lesslands_sim::survival::hunger::{BREAK_EXHAUSTION, MAX_FOOD, START_SATURATION};
use lesslands_sim::survival::vitals::{MAX_ABSORPTION, MAX_HEALTH};
use lesslands_sim::survival::{Breath, Damage, DamageSource, Difficulty, Stats, Vitals};

use super::packets::{PlayerState, air_metadata};
use super::{End, Game, Mode, Session, Stage, push};

pub const RESPAWN_GRACE_TICKS: u64 = 40;
pub const MAX_EXHAUSTION_ATTRIBUTE: f32 = 5.0;

#[derive(Debug, Clone)]
pub(super) struct Health {
    vitals: Vitals,
    sent: Stats,
    respawned: Option<u64>,
    breath: Breath,
    shown_breath: Breath,
}

impl Health {
    pub(super) fn new(mode: Mode) -> Self {
        let vitals = Vitals::new(mode == Mode::Creative);
        Self {
            sent: vitals.stats(),
            vitals,
            respawned: None,
            breath: Breath::default(),
            shown_breath: Breath::default(),
        }
    }

    pub(super) fn alive(&self) -> bool {
        self.vitals.is_alive()
    }

    pub(super) fn food(&self) -> u8 {
        self.vitals.stats().food
    }

    pub(super) fn eat(&mut self, points: u32, saturation: f32) -> bool {
        self.vitals.eat(points, saturation).is_ok()
    }

    pub(super) fn exhaust(&mut self, points: f32, difficulty: Difficulty) {
        self.vitals.exhaust(points, difficulty);
    }

    pub(super) fn restored(mode: Mode, stats: Stats) -> Self {
        let creative = mode == Mode::Creative;
        Self {
            sent: Vitals::new(creative).stats(),
            vitals: Vitals::restored(stats, creative),
            respawned: None,
            breath: Breath::default(),
            shown_breath: Breath::default(),
        }
    }

    pub(super) fn vitals(&self) -> &Vitals {
        &self.vitals
    }
}

fn attribute(name: &str, max: f32, default: f32, value: f32) -> Attribute {
    Attribute {
        min: 0.0,
        max,
        value,
        default_min: 0.0,
        default_max: max,
        default,
        name: name.into(),
        modifiers: Vec::new(),
    }
}

fn changed_attributes(sent: &Stats, now: &Stats) -> Vec<Attribute> {
    let mut out = Vec::new();
    if sent.health != now.health {
        out.push(attribute(
            "minecraft:health",
            MAX_HEALTH,
            MAX_HEALTH,
            now.health,
        ));
    }
    if sent.absorption != now.absorption {
        out.push(attribute(
            "minecraft:absorption",
            MAX_ABSORPTION,
            0.0,
            now.absorption,
        ));
    }
    if sent.food != now.food || sent.saturation != now.saturation {
        let food = f32::from(MAX_FOOD);
        out.push(attribute(
            "minecraft:player.hunger",
            food,
            food,
            f32::from(now.food),
        ));
        out.push(attribute(
            "minecraft:player.saturation",
            food,
            START_SATURATION,
            now.saturation,
        ));
        out.push(attribute(
            "minecraft:player.exhaustion",
            MAX_EXHAUSTION_ATTRIBUTE,
            0.0,
            now.exhaustion.min(MAX_EXHAUSTION_ATTRIBUTE),
        ));
    }
    out
}

impl Game {
    pub fn set_difficulty(&mut self, difficulty: Difficulty) {
        self.difficulty = difficulty;
    }

    pub fn difficulty(&self) -> Difficulty {
        self.difficulty
    }

    pub fn set_keep_inventory(&mut self, keep: bool) {
        self.keep_inventory = keep;
    }

    pub fn player_stats(&self, session: SessionId) -> Option<Stats> {
        let view = self.sessions.get(&session)?.view.as_ref()?;
        Some(view.health.vitals.stats())
    }

    pub fn player_air(&self, session: SessionId) -> Option<i16> {
        let view = self.sessions.get(&session)?.view.as_ref()?;
        Some(view.health.breath.air())
    }

    pub fn player_alive(&self, session: SessionId) -> Option<bool> {
        let view = self.sessions.get(&session)?.view.as_ref()?;
        Some(view.health.vitals.is_alive())
    }

    pub(super) fn tick_health(&mut self, s: &mut Session) {
        if s.stage != Stage::Playing {
            return;
        }
        let (tick, difficulty) = (self.tick, self.difficulty);
        let Some(view) = s.view.as_mut() else {
            return;
        };
        if !view.health.vitals.is_alive() {
            return;
        }
        let submerged = !view.health.vitals.creative() && {
            let world = WorldView::new(&self.region, &self.solids);
            eye_fluid(&world, view.player.body()) == Some(Some(FluidKind::Water))
        };
        let motion = view.player.take_motion();
        let vitals = &mut view.health.vitals;
        vitals.exhaust(motion.exhaustion(), difficulty);
        let mut hits = Vec::new();
        if let Some(distance) = motion.landing {
            hits.push(vitals.fall(distance, tick));
        }
        if let Some(amount) = view.health.breath.tick(submerged) {
            hits.push(vitals.damage(DamageSource::Drowning, amount, tick));
        }
        hits.extend(vitals.tick(tick, difficulty, view.player.feet().y));
        for hit in hits {
            self.hit(s, hit);
        }
        sync_attributes(s);
        sync_breath(s, tick);
    }

    pub(super) fn block_broken(&mut self, s: &mut Session) {
        if let Some(view) = s.view.as_mut() {
            view.health
                .vitals
                .exhaust(BREAK_EXHAUSTION, self.difficulty);
        }
    }

    pub fn damage_player(
        &mut self,
        session: SessionId,
        source: DamageSource,
        amount: f32,
    ) -> Option<Damage> {
        let mut s = self.sessions.remove(&session)?;
        let tick = self.tick;
        let damage = s
            .view
            .as_mut()
            .filter(|_| s.stage == Stage::Playing)
            .map(|view| view.health.vitals.damage(source, amount, tick));
        if let Some(hit) = damage {
            self.hit(&mut s, hit);
            sync_attributes(&mut s);
        }
        self.sessions.insert(session, s);
        damage
    }

    fn hit(&mut self, s: &mut Session, damage: Damage) {
        let Some(view) = s.view.as_ref() else {
            return;
        };
        let runtime_id = view.runtime_id;
        if damage.hurt() {
            push(
                &mut s.pending,
                ActorEvent {
                    entity_runtime_id: runtime_id,
                    event: actor_event::HURT,
                    data: 0,
                    fire_at_position: None,
                },
            );
        }
        if damage.killed {
            self.on_death(s, damage.source);
        }
    }

    fn on_death(&mut self, s: &mut Session, cause: DamageSource) {
        self.drop_inventory(s);
        let spawn = self.spawn_network_position();
        let Some(view) = s.view.as_mut() else {
            return;
        };
        view.player.freeze();
        view.breaking = None;
        let runtime_id = view.runtime_id;
        push(
            &mut s.pending,
            ActorEvent {
                entity_runtime_id: runtime_id,
                event: actor_event::DEATH,
                data: 0,
                fire_at_position: None,
            },
        );
        push(
            &mut s.pending,
            Respawn {
                position: spawn,
                state: RespawnState::SearchingForSpawn,
                entity_runtime_id: runtime_id,
            },
        );
        let message = cause.death_message(s.name.as_deref().unwrap_or("A player"));
        crate::info!("{message}");
        push(&mut s.pending, Text::raw(message.clone()));
        for other in self.sessions.values_mut() {
            if other.stage == Stage::Playing {
                push(&mut other.pending, Text::raw(message.clone()));
            }
        }
    }

    fn spawn_network_position(&self) -> lesslands_proto::packets::common::Vec3 {
        let feet = self.spawn_feet();
        lesslands_sim::movement::Body::at_feet(feet).network_position()
    }

    pub(super) fn dead_input(
        &mut self,
        s: &mut Session,
        p: &PlayerAuthInput,
        now: Instant,
    ) -> Result<bool, End> {
        let elapsed = self.elapsed(now);
        let Some(view) = s.view.as_mut() else {
            return Ok(false);
        };
        if view.health.vitals.is_alive() {
            return Ok(false);
        }
        let acts =
            p.block_actions.as_ref().is_some_and(|a| !a.is_empty()) || p.item_interaction.is_some();
        if acts {
            let verdict = view.player.guard_mut().budgets.on_refused_action(elapsed);
            self.allow(s, verdict)?;
        }
        Ok(true)
    }

    pub(super) fn respawn_request(
        &mut self,
        s: &mut Session,
        p: &Respawn,
        now: Instant,
    ) -> Result<(), End> {
        let own = s
            .view
            .as_ref()
            .is_some_and(|v| v.runtime_id == p.entity_runtime_id);
        let valid = own && p.state == RespawnState::ClientReadyToSpawn;
        self.request_respawn(s, valid, now)
    }

    pub(super) fn player_action(
        &mut self,
        s: &mut Session,
        p: &PlayerActionPacket,
        now: Instant,
    ) -> Result<(), End> {
        let Some(view) = s.view.as_ref() else {
            return Ok(());
        };
        let own = view.runtime_id == p.entity_runtime_id;
        if p.action.to_raw() == RESPAWN_ACTION {
            return self.request_respawn(s, own, now);
        }
        if view.health.vitals.is_alive() {
            return Ok(());
        }
        self.refuse_life_action(s, now)
    }

    fn request_respawn(&mut self, s: &mut Session, valid: bool, now: Instant) -> Result<(), End> {
        let Some(view) = s.view.as_ref() else {
            return Ok(());
        };
        if valid && !view.health.vitals.is_alive() {
            self.respawn(s);
            return Ok(());
        }
        let duplicate = view
            .health
            .respawned
            .is_some_and(|t| self.tick.saturating_sub(t) <= RESPAWN_GRACE_TICKS);
        if valid && duplicate {
            return Ok(());
        }
        self.refuse_life_action(s, now)
    }

    pub(super) fn refuse_life_action(&mut self, s: &mut Session, now: Instant) -> Result<(), End> {
        let elapsed = self.elapsed(now);
        let Some(view) = s.view.as_mut() else {
            return Ok(());
        };
        let verdict = view.player.guard_mut().budgets.on_refused_action(elapsed);
        self.allow(s, verdict).map(|_| ())
    }

    fn respawn(&mut self, s: &mut Session) {
        let feet = self.spawn_feet();
        let tick = self.tick;
        let Some(view) = s.view.as_mut() else {
            return;
        };
        if view.health.vitals.respawn().is_err() {
            return;
        }
        view.health.respawned = Some(tick);
        view.health.breath.reset();
        view.resync = true;
        view.player.respawn(feet);
        let position = view.player.network_position();
        let rotation = view.player.rotation();
        let runtime_id = view.runtime_id;
        push(
            &mut s.pending,
            MovePlayer {
                entity_runtime_id: runtime_id,
                position,
                pitch: rotation.pitch,
                yaw: rotation.yaw,
                head_yaw: rotation.head_yaw,
                mode: MoveMode::Teleport,
                on_ground: false,
                ridden_entity_runtime_id: 0,
                teleport: Some(TeleportData {
                    cause: 0,
                    source_entity_type: 0,
                }),
                tick,
            },
        );
        push(
            &mut s.pending,
            Respawn {
                position,
                state: RespawnState::ReadyToSpawn,
                entity_runtime_id: runtime_id,
            },
        );
        sync_attributes(s);
        sync_breath(s, tick);
        if let Some(name) = &s.name {
            crate::info!("{name} respawned");
        }
    }
}

pub(super) fn sync_breath(s: &mut Session, tick: u64) {
    let Some(view) = s.view.as_mut() else {
        return;
    };
    let (now, shown) = (view.health.breath, view.health.shown_breath);
    if now.shown_air() == shown.shown_air() && now.breathing() == shown.breathing() {
        return;
    }
    view.health.shown_breath = now;
    let body = view.player.body();
    let state = PlayerState {
        breathing: now.breathing(),
        sneaking: body.sneaking,
        sprinting: body.sprinting,
        swimming: body.swimming,
    };
    push(
        &mut s.pending,
        air_metadata(view.runtime_id, now.air(), state, tick),
    );
}

pub(super) fn sync_attributes(s: &mut Session) {
    let Some(view) = s.view.as_mut() else {
        return;
    };
    let now = view.health.vitals.stats();
    let attributes = changed_attributes(&view.health.sent, &now);
    view.health.sent = now;
    if attributes.is_empty() {
        return;
    }
    let tick = view.player.last_input().map_or(0, |i| i.tick);
    push(
        &mut s.pending,
        UpdateAttributes {
            entity_runtime_id: view.runtime_id,
            attributes,
            tick,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changed_attributes_are_sent() {
        let full = Vitals::new(false).stats();
        assert!(changed_attributes(&full, &full).is_empty());
        let mut v = Vitals::new(false);
        let _ = v.fall(10.0, 0);
        let names: Vec<String> = changed_attributes(&full, &v.stats())
            .into_iter()
            .map(|a| a.name)
            .collect();
        assert_eq!(names, ["minecraft:health"]);
        let mut v = Vitals::new(false);
        v.exhaust(4.0, Difficulty::Normal);
        let attributes = changed_attributes(&full, &v.stats());
        let names: Vec<&str> = attributes.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "minecraft:player.hunger",
                "minecraft:player.saturation",
                "minecraft:player.exhaustion"
            ]
        );
        assert_eq!(attributes.get(1).map(|a| a.value), Some(4.0));
        v.exhaust(0.5, Difficulty::Normal);
        let small = v.stats();
        let mut next = small;
        next.exhaustion += 1.0;
        assert!(changed_attributes(&small, &next).is_empty());
    }
}
