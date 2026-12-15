use std::collections::HashSet;
use std::time::{Duration, Instant};

use lesslands_guard::window::TokenBucket;
use lesslands_proto::packets::ServerPacket;
use lesslands_proto::packets::block::{UpdateBlock, update_flags};
use lesslands_proto::packets::common::{BlockPos as WireBlockPos, Vec3};
use lesslands_proto::packets::player_auth_input::{
    PlayerAuthInput, UseItemAction, UseItemTransaction,
};
use lesslands_proto::packets::sound::{LevelSoundEvent, sound_event};
use lesslands_sim::creative::Catalog;
use lesslands_sim::inventory::Place;
use lesslands_sim::movement::Aabb;
use lesslands_sim::placement::{self, Actor, Decision, Plan, Refusal, Request, Table};
use lesslands_types::BlockPos;
use lesslands_world::creative::CreativeData;
use lesslands_world::{BlockIdMode, BlockStates, ItemId, ItemTable, StateId};

use super::{End, Game, Mode, Session, Stage, codec};

pub const PLACES_PER_SECOND: u32 = 20;
pub const PLACE_BURST: u32 = 20;
pub const REPORT_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handled(pub bool);

pub struct Shared {
    table: Table,
    catalog: Catalog,
    content: Vec<u8>,
    unsupported: HashSet<ItemId>,
}

impl Shared {
    pub fn new(items: &ItemTable, states: &BlockStates, ids: BlockIdMode) -> std::io::Result<Self> {
        let data = CreativeData::vanilla()
            .map_err(|e| std::io::Error::other(format!("creative items: {e:?}")))?;
        let catalog = Catalog::new(&data, items);
        let content = codec::encode_packet(&ServerPacket::CreativeContent(
            catalog.content(items, states, ids),
        ))
        .map_err(std::io::Error::other)?;
        Ok(Self {
            table: Table::new(items, states),
            catalog,
            content,
            unsupported: HashSet::new(),
        })
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn content(&self) -> &[u8] {
        &self.content
    }
}

pub struct Placing {
    bucket: TokenBucket,
    refused: u32,
    reported: Option<Instant>,
}

impl Placing {
    pub fn new(now: Duration) -> Self {
        Self {
            bucket: TokenBucket::new(PLACES_PER_SECOND, PLACE_BURST, now),
            refused: 0,
            reported: None,
        }
    }
}

fn wire(pos: BlockPos) -> WireBlockPos {
    WireBlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    }
}

fn centre(pos: BlockPos) -> Vec3 {
    Vec3 {
        x: pos.x as f32 + 0.5,
        y: pos.y as f32 + 0.5,
        z: pos.z as f32 + 0.5,
    }
}

fn request(t: &UseItemTransaction) -> Request {
    Request {
        clicked: BlockPos::new(t.block_position.x, t.block_position.y, t.block_position.z),
        face: t.block_face,
        click: t.clicked_position,
        hotbar_slot: t.hotbar_slot,
        hand: t.hand,
        held_network_id: t.held_item.network_id,
    }
}

impl Game {
    pub(super) fn auth_item_interaction(
        &mut self,
        s: &mut Session,
        p: &PlayerAuthInput,
        now: Instant,
    ) -> Result<(), End> {
        match p.item_interaction.as_deref() {
            Some(t) if t.action_type == UseItemAction::ClickBlock => {
                self.use_item_on_block(s, t, now)
            }
            Some(t) if t.action_type == UseItemAction::ClickAir => self.use_item_in_air(s, t, now),
            _ => Ok(()),
        }
    }

    pub(super) fn use_item_on_block(
        &mut self,
        s: &mut Session,
        t: &UseItemTransaction,
        now: Instant,
    ) -> Result<(), End> {
        let req = request(t);
        if s.stage != Stage::Playing {
            return Ok(());
        }
        let elapsed = self.elapsed(now);
        let Some(view) = s.view.as_mut() else {
            return Ok(());
        };
        if !view.health.alive() {
            self.resend(s, &[req.clicked]);
            return self.refuse_life_action(s, now);
        }
        if !view.placing.bucket.take(elapsed, 1) {
            self.refuse_place(
                s,
                &req,
                Refusal::Malformed("placement rate exceeded"),
                vec![req.clicked],
                now,
            )?;
            return Ok(());
        }
        if let Ok(slot) = u8::try_from(req.hotbar_slot) {
            view.inventory.set_held_slot(slot);
        }
        let actor = Actor {
            eye: view.player.network_position(),
            yaw: view.player.rotation().yaw,
            sneaking: view.player.body().sneaking,
            creative: self.setup.game_mode == Mode::Creative,
            reach: self.reach(),
            held: view.inventory.held().map(|slot| slot.stack),
        };
        let decision = self.decide(s, &actor, &req);
        let decision = match decision {
            Decision::Interact { pos, state } => match self.on_interact(s, pos, state) {
                Handled(true) => {
                    self.resend(s, &placement::resend(&req));
                    return Ok(());
                }
                Handled(false) => self.decide(
                    s,
                    &Actor {
                        sneaking: true,
                        ..actor
                    },
                    &req,
                ),
            },
            other => other,
        };
        match decision {
            Decision::Place(plan) => self.place(s, &req, plan, now),
            Decision::Interact { .. } | Decision::Ignore => {
                self.resend(s, &placement::resend(&req));
                Ok(())
            }
            Decision::Refuse { refusal, resend } => {
                self.refuse_place(s, &req, refusal, resend, now)
            }
        }
    }

    pub(super) fn on_interact(
        &mut self,
        s: &mut Session,
        pos: BlockPos,
        state: StateId,
    ) -> Handled {
        self.open_container(s, pos, state);
        Handled(true)
    }

    fn decide(&self, s: &Session, actor: &Actor, req: &Request) -> Decision {
        let bodies: Vec<Aabb> = self
            .sessions
            .values()
            .chain(std::iter::once(s))
            .filter_map(|o| o.view.as_ref())
            .filter(|v| v.health.alive())
            .map(|v| v.player.body().bounds)
            .collect();
        let world = placement::World {
            blocks: &self.region,
            states: &self.states,
            table: &self.placing.table,
            items: &self.item_table,
            bodies: &bodies,
        };
        placement::decide(&world, actor, req)
    }

    fn place(
        &mut self,
        s: &mut Session,
        req: &Request,
        plan: Plan,
        now: Instant,
    ) -> Result<(), End> {
        let mut done: Vec<(BlockPos, StateId)> = Vec::with_capacity(plan.blocks.len());
        for &(pos, state) in &plan.blocks {
            match self.region.set_block(pos, state) {
                Ok(old) => done.push((pos, old)),
                Err(_) => {
                    for &(pos, old) in done.iter().rev() {
                        let _ = self.region.set_block(pos, old);
                    }
                    return self.refuse_place(
                        s,
                        req,
                        Refusal::NotLoaded,
                        placement::resend(req),
                        now,
                    );
                }
            }
        }
        let ids = self.setup.ids;
        for &(pos, state) in &plan.blocks {
            self.items.wake(pos);
            let id = self.states.network_id(state, ids).unwrap_or(0);
            self.broadcast(
                s,
                pos.chunk(),
                UpdateBlock {
                    position: wire(pos),
                    block_runtime_id: id,
                    flags: update_flags::NETWORK,
                    layer: 0,
                }
                .into(),
            );
        }
        if let Some((pos, state)) = plan.main() {
            let id = self.states.network_id(state, ids).unwrap_or(0);
            self.broadcast(
                s,
                pos.chunk(),
                LevelSoundEvent {
                    sound: sound_event::PLACE.into(),
                    position: centre(pos),
                    extra_data: i32::from_ne_bytes(id.to_ne_bytes()),
                    entity_type: ":".into(),
                    baby_mob: false,
                    disable_relative_volume: false,
                    entity_unique_id: 0,
                    fire_at_position: None,
                }
                .into(),
            );
        }
        for &(pos, _) in &plan.blocks {
            self.chest_placed(s, pos);
        }
        if plan.consume
            && let Some(view) = s.view.as_mut()
        {
            let held = view.inventory.held_slot();
            if view.inventory.take_held(1).is_some() {
                view.dirty.push(Place::Main(held));
            }
        }
        Ok(())
    }

    fn resend(&self, s: &mut Session, positions: &[BlockPos]) {
        for &pos in positions {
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
        }
    }

    fn refuse_place(
        &mut self,
        s: &mut Session,
        req: &Request,
        refusal: Refusal,
        resend: Vec<BlockPos>,
        now: Instant,
    ) -> Result<(), End> {
        self.resend(s, &resend);
        if let Refusal::Unsupported(item) = refusal
            && self.placing.unsupported.insert(item)
        {
            crate::info!(
                "placing {} is not supported yet",
                self.item_table
                    .get(item)
                    .map_or("an unknown item", |d| &*d.name)
            );
        }
        if let Some(view) = s.view.as_mut() {
            let held = view.inventory.held_slot();
            view.dirty.push(Place::Main(held));
            view.placing.refused = view.placing.refused.saturating_add(1);
            let quiet = view
                .placing
                .reported
                .is_some_and(|last| now.saturating_duration_since(last) < REPORT_INTERVAL);
            if !quiet && !matches!(refusal, Refusal::Unsupported(_)) {
                view.placing.reported = Some(now);
                crate::info!(
                    "{}: block placement at {} {} {} refused ({refusal:?}, {} so far)",
                    s.name.as_deref().unwrap_or("a player"),
                    req.clicked.x,
                    req.clicked.y,
                    req.clicked.z,
                    view.placing.refused
                );
            }
        }
        if refusal.strikes() {
            let verdict = s.budgets.on_malformed(self.elapsed(now));
            self.allow(s, verdict)?;
        }
        Ok(())
    }
}
