use std::collections::HashMap;
use std::time::Instant;

use lesslands_net::session::SessionId;
use lesslands_proto::packets::ServerPacket;
use lesslands_proto::packets::block::{UpdateBlock, update_flags};
use lesslands_proto::packets::common::BlockPos as WireBlockPos;
use lesslands_proto::packets::crafting::{ContainerSetData, container_type, furnace_data};
use lesslands_proto::packets::inventory::{
    ContainerClose, ContainerOpen, FullContainerName, InventoryContent,
};
use lesslands_proto::packets::item::ItemInstance;
use lesslands_sim::chest::Kind;
use lesslands_sim::furnace::{Furnace, Smelter};
use lesslands_sim::inventory::{Place, Window};
use lesslands_sim::recipes::Recipes;
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::{BlockIdMode, BlockStates, ItemTable, PropertyValue, Region, Stack, StateId};

use super::blocks::within_reach;
use super::{End, Game, Session, View, codec};

mod chests;

pub(super) use chests::chunk_entities;

pub const MAX_WINDOW_ID: u8 = 99;
pub const MAX_FURNACES: usize = 1 << 16;
pub const CLOSE_SLACK: f32 = 2.0;
pub const SWEEP_INTERVAL: u64 = 100;
pub const CRAFTING_TABLE: &str = "minecraft:crafting_table";
pub const MAX_COMPRESSED_COPIES: usize = 4;

pub(super) struct Containers {
    recipes: Recipes,
    crafting_data: Vec<u8>,
    compressed: Vec<(codec::Compression, Vec<u8>)>,
    furnaces: HashMap<BlockPos, Live>,
    full_reported: bool,
    chests: HashMap<BlockPos, chests::Group>,
    lids: Vec<chests::Lid>,
    chests_full_reported: bool,
}

struct Live {
    furnace: Furnace,
    viewers: Vec<SessionId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Open {
    window_id: u8,
    container_type: u8,
    pos: BlockPos,
    key: BlockPos,
    sent: [i32; 3],
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Viewer {
    open: Option<Open>,
    last_window: u8,
}

impl Viewer {
    pub(super) fn window_id(&self) -> Option<u8> {
        self.open.map(|o| o.window_id)
    }

    fn next_window(&mut self) -> u8 {
        self.last_window = self.last_window % MAX_WINDOW_ID + 1;
        self.last_window
    }
}

impl Containers {
    pub(super) fn new(
        items: &ItemTable,
        states: &BlockStates,
        ids: BlockIdMode,
        compression_threshold: u16,
    ) -> std::io::Result<Self> {
        let recipes =
            Recipes::vanilla(items).map_err(|e| std::io::Error::other(format!("recipes: {e}")))?;
        let crafting_data = codec::encode_packet(&ServerPacket::CraftingData(
            recipes.packet(items, states, ids),
        ))
        .map_err(std::io::Error::other)?;
        let mut containers = Self {
            recipes,
            crafting_data,
            compressed: Vec::new(),
            furnaces: HashMap::new(),
            full_reported: false,
            chests: HashMap::new(),
            lids: Vec::new(),
            chests_full_reported: false,
        };
        containers
            .crafting_message(codec::Compression::On {
                threshold: compression_threshold,
            })
            .map_err(std::io::Error::other)?;
        Ok(containers)
    }

    pub(super) fn recipes(&self) -> &Recipes {
        &self.recipes
    }

    fn crafting_message(
        &mut self,
        compression: codec::Compression,
    ) -> Result<Vec<u8>, lesslands_proto::EncodeError> {
        if let Some((_, message)) = self.compressed.iter().find(|(c, _)| *c == compression) {
            return Ok(message.clone());
        }
        let message =
            codec::encode_batches(std::slice::from_ref(&self.crafting_data), compression)?
                .into_iter()
                .next()
                .unwrap_or_default();
        if self.compressed.len() < MAX_COMPRESSED_COPIES {
            self.compressed.push((compression, message.clone()));
        }
        Ok(message)
    }
}

fn wire(pos: BlockPos) -> WireBlockPos {
    WireBlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    }
}

fn kind_of(states: &BlockStates, state: StateId) -> Option<Window> {
    let name = &*states.state(state)?.name;
    if name == CRAFTING_TABLE {
        return Some(Window::Table);
    }
    if let Some(kind) = Kind::of_block(name) {
        return Some(Window::Chest {
            kind,
            double: false,
        });
    }
    Smelter::of_block(name).map(Window::Smelter)
}

fn type_of(window: Window) -> u8 {
    match window {
        Window::Table | Window::None => container_type::WORKBENCH,
        Window::Smelter(Smelter::Furnace) => container_type::FURNACE,
        Window::Smelter(Smelter::BlastFurnace) => container_type::BLAST_FURNACE,
        Window::Smelter(Smelter::Smoker) => container_type::SMOKER,
        Window::Chest { .. } => container_type::CONTAINER,
    }
}

fn progress(f: &Furnace) -> [i32; 3] {
    [i32::from(f.cook), i32::from(f.burn), i32::from(f.burn_max)]
}

const KEYS: [i32; 3] = [
    furnace_data::COOK_TIME,
    furnace_data::LIT_TIME,
    furnace_data::LIT_DURATION,
];

fn progress_packets(open: &mut Open, now: [i32; 3], force: bool) -> Vec<ServerPacket> {
    let mut out = Vec::new();
    for ((key, value), sent) in KEYS.iter().zip(now).zip(open.sent.iter_mut()) {
        if force || *sent != value {
            *sent = value;
            out.push(
                ContainerSetData {
                    window_id: open.window_id,
                    key: *key,
                    value,
                }
                .into(),
            );
        }
    }
    out
}

fn persist(region: &mut Region, items: &ItemTable, pos: BlockPos, furnace: &Furnace) {
    let chunk = pos.chunk();
    let Some(c) = region.chunk_mut(chunk) else {
        return;
    };
    match c.set_block_entity(furnace.to_record(pos, items)) {
        Ok(()) => {
            region.mark_dirty(chunk);
        }
        Err(e) => crate::warn!("furnace at {} {} {}: not stored: {e}", pos.x, pos.y, pos.z),
    }
}

fn push_packet(s: &mut Session, packet: ServerPacket) {
    match codec::encode_packet(&packet) {
        Ok(bytes) => s.pending.push(bytes),
        Err(e) => crate::error!("cannot encode a packet: {e}"),
    }
}

impl Game {
    pub(super) fn send_crafting_data(&mut self, id: SessionId, s: &mut Session) -> Result<(), End> {
        self.flush(id, s)?;
        let message = self
            .containers
            .crafting_message(s.compression)
            .map_err(|e| {
                crate::error!("session {}: cannot encode the recipes: {e}", id.get());
                End::Quiet
            })?;
        if self.outbox.send(id, message).is_err() {
            crate::warn!("session {}: outgoing queue full", id.get());
            return Err(End::Quiet);
        }
        Ok(())
    }

    pub(super) fn recipes(&self) -> &Recipes {
        self.containers.recipes()
    }

    pub fn open_chests(&self) -> usize {
        self.containers.chests.len()
    }

    pub(super) fn open_container(&mut self, s: &mut Session, pos: BlockPos, state: StateId) {
        let Some(window) = kind_of(&self.states, state) else {
            return;
        };
        let Some(mut view) = s.view.take() else {
            return;
        };
        if view.container.open.is_some() {
            self.close_open(&mut view, None);
        }
        let ready = match window {
            Window::Smelter(kind) => self.furnace_ready(pos, kind).then_some((window, pos)),
            Window::Chest { .. } => self
                .chest_ready(pos)
                .map(|(key, kind, double)| (Window::Chest { kind, double }, key)),
            Window::None | Window::Table => Some((window, pos)),
        };
        let Some((window, key)) = ready else {
            s.view = Some(view);
            self.flush_lids(Some(s));
            return;
        };
        let window_id = view.container.next_window();
        let open = Open {
            window_id,
            container_type: type_of(window),
            pos,
            key,
            sent: [-1; 3],
        };
        view.inventory.open_window(window);
        view.container.open = Some(open);
        push_packet(
            s,
            ContainerOpen {
                window_id,
                container_type: open.container_type,
                position: wire(pos),
                entity_unique_id: -1,
            }
            .into(),
        );
        match window {
            Window::Smelter(_) => {
                if let Some(live) = self.containers.furnaces.get_mut(&pos) {
                    live.viewers.push(view.session);
                    view.inventory.sync_block(&live.furnace.slots);
                }
            }
            Window::Chest { .. } => {
                if let Some(slots) = self.join_chest(view.session, key) {
                    view.inventory.sync_block(&slots);
                }
            }
            Window::None | Window::Table => {}
        }
        s.view = Some(view);
        self.send_container_content(s);
        self.flush_lids(Some(s));
    }

    fn furnace_ready(&mut self, pos: BlockPos, kind: Smelter) -> bool {
        if let Some(live) = self.containers.furnaces.get(&pos) {
            return live.furnace.kind == kind;
        }
        if self.containers.furnaces.len() >= MAX_FURNACES {
            if !self.containers.full_reported {
                self.containers.full_reported = true;
                crate::warn!("too many loaded furnaces; new ones do not open");
            }
            return false;
        }
        let stored = self
            .region
            .chunk(pos.chunk())
            .and_then(|c| c.block_entity(pos))
            .and_then(|r| Furnace::from_record(r, &self.item_table))
            .filter(|f| f.kind == kind);
        let furnace = stored.unwrap_or_else(|| Furnace::new(kind));
        self.containers.furnaces.insert(
            pos,
            Live {
                furnace,
                viewers: Vec::new(),
            },
        );
        true
    }

    pub(super) fn send_container_content(&self, s: &mut Session) {
        let Some(view) = s.view.as_ref() else {
            return;
        };
        let Some(mut open) = view.container.open else {
            return;
        };
        let window = view.inventory.window();
        if !matches!(window, Window::Smelter(_) | Window::Chest { .. }) {
            return;
        }
        let content: Vec<ItemInstance> = (0..window.slots())
            .filter_map(|i| u8::try_from(i).ok())
            .map(|i| self.item_instance(view.inventory.get(Place::Block(i))))
            .collect();
        let values = self
            .containers
            .furnaces
            .get(&open.pos)
            .filter(|_| matches!(window, Window::Smelter(_)))
            .map(|l| progress(&l.furnace));
        let mut packets = vec![
            InventoryContent {
                window_id: u32::from(open.window_id),
                content,
                container: FullContainerName::default(),
                storage_item: ItemInstance::default(),
            }
            .into(),
        ];
        if let Some(values) = values {
            packets.extend(progress_packets(&mut open, values, true));
        }
        for packet in packets {
            push_packet(s, packet);
        }
        if let Some(view) = s.view.as_mut() {
            view.container.open = Some(open);
        }
    }

    pub(super) fn close_open(&mut self, view: &mut View, now: Option<Instant>) -> Option<Open> {
        let open = view.container.open.take();
        let (changed, rest) = view.inventory.close_window(&self.item_table);
        view.dirty.extend(changed);
        for stack in rest {
            match now {
                Some(now) => self.throw(view, stack, now),
                None => self.drop_at_feet(view, stack),
            }
        }
        if let Some(open) = open {
            if let Some(live) = self.containers.furnaces.get_mut(&open.pos) {
                live.viewers.retain(|v| *v != view.session);
            }
            self.leave_chest(view.session, open.key);
        }
        open
    }

    pub(super) fn release_containers(&mut self, s: &mut Session) {
        let Some(mut view) = s.view.take() else {
            return;
        };
        self.close_open(&mut view, None);
        s.view = Some(view);
        self.flush_lids(Some(s));
    }

    fn drop_at_feet(&mut self, view: &View, stack: Stack) {
        let feet = view.player.feet();
        let pos = BlockPos::new(
            feet.x.floor() as i32,
            feet.y.floor() as i32,
            feet.z.floor() as i32,
        );
        if self
            .items
            .spawn_block_drop(&mut self.ids, &self.item_table, stack, pos)
            .is_err()
        {
            crate::warn!("items returned from a crafting grid were lost: the item store is full");
        }
    }

    fn close_by_server(&mut self, s: &mut Session) {
        let Some(mut view) = s.view.take() else {
            return;
        };
        let closed = self.close_open(&mut view, None);
        s.view = Some(view);
        self.flush_lids(Some(s));
        if let Some(open) = closed {
            push_packet(
                s,
                ContainerClose {
                    window_id: open.window_id,
                    container_type: open.container_type,
                    server_side: true,
                }
                .into(),
            );
        }
    }

    pub(super) fn store_container(&mut self, s: &mut Session) {
        let Some(view) = s.view.as_ref() else {
            return;
        };
        let Some(open) = view.container.open else {
            return;
        };
        let stacks = view.inventory.block_stacks();
        match view.inventory.window() {
            Window::Smelter(_) => {
                let Some(live) = self.containers.furnaces.get_mut(&open.pos) else {
                    return;
                };
                if live.furnace.slots[..] == stacks[..] {
                    return;
                }
                for (cell, stack) in live.furnace.slots.iter_mut().zip(&stacks) {
                    *cell = *stack;
                }
                persist(&mut self.region, &self.item_table, open.pos, &live.furnace);
                let viewers = live.viewers.clone();
                self.sync_viewers(open.key, &viewers, &stacks);
            }
            Window::Chest { .. } => {
                if let Some(viewers) = self.store_chest(open.key, stacks.clone()) {
                    self.sync_viewers(open.key, &viewers, &stacks);
                }
            }
            Window::None | Window::Table => {}
        }
    }

    fn sync_viewers(&mut self, key: BlockPos, viewers: &[SessionId], stacks: &[Option<Stack>]) {
        for id in viewers {
            let Some(view) = self.sessions.get_mut(id).and_then(|s| s.view.as_mut()) else {
                continue;
            };
            if view.container.open.is_some_and(|o| o.key == key) {
                let changed = view.inventory.sync_block(stacks);
                view.dirty.extend(changed);
            }
        }
    }

    fn discard_block_entity(&mut self, pos: BlockPos) {
        let stacks: Vec<Stack> = match self.containers.furnaces.remove(&pos) {
            Some(live) => live.furnace.contents().collect(),
            None => self
                .region
                .chunk(pos.chunk())
                .and_then(|c| c.block_entity(pos))
                .and_then(|r| Furnace::from_record(r, &self.item_table))
                .map_or_else(|| self.chest_contents(pos), |f| f.contents().collect()),
        };
        if let Some(c) = self.region.chunk_mut(pos.chunk())
            && c.remove_block_entity(pos).is_some()
        {
            self.region.mark_dirty(pos.chunk());
        }
        for stack in stacks {
            if let Err(refused) =
                self.items
                    .spawn_block_drop(&mut self.ids, &self.item_table, stack, pos)
            {
                crate::warn!("container contents refused: {refused:?}");
            }
        }
    }

    pub(super) fn block_removed(&mut self, s: &mut Session, pos: BlockPos) {
        let key = self.chest_key(pos);
        self.close_viewers(s, key);
        self.containers.chests.remove(&key);
        self.unpair(s, pos);
        self.discard_block_entity(pos);
        self.flush_lids(Some(s));
    }

    fn close_viewers(&mut self, s: &mut Session, key: BlockPos) {
        let viewing = |s: &Session| {
            s.view
                .as_ref()
                .and_then(|v| v.container.open)
                .is_some_and(|o| o.key == key)
        };
        if viewing(s) {
            self.close_by_server(s);
        }
        let others: Vec<SessionId> = self
            .sessions
            .iter()
            .filter(|(_, o)| viewing(o))
            .map(|(id, _)| *id)
            .collect();
        for id in others {
            if let Some(mut other) = self.sessions.remove(&id) {
                self.close_by_server(&mut other);
                self.sessions.insert(id, other);
            }
        }
    }

    pub(super) fn load_block_entities(&mut self, chunk: ChunkPos) {
        let Some(c) = self.region.chunk(chunk) else {
            return;
        };
        let mut found = Vec::new();
        for record in c.block_entities() {
            if self.containers.furnaces.contains_key(&record.pos) {
                continue;
            }
            let Some(furnace) = Furnace::from_record(record, &self.item_table) else {
                continue;
            };
            let matches = c
                .block(record.pos.local_x(), record.pos.y, record.pos.local_z())
                .and_then(|id| self.states.state(id))
                .and_then(|b| Smelter::of_block(&b.name))
                == Some(furnace.kind);
            if matches && !furnace.idle() {
                found.push((record.pos, furnace));
            }
        }
        for (pos, furnace) in found {
            if self.containers.furnaces.len() >= MAX_FURNACES {
                break;
            }
            self.containers.furnaces.insert(
                pos,
                Live {
                    furnace,
                    viewers: Vec::new(),
                },
            );
        }
    }

    pub(super) fn tick_containers(&mut self) {
        self.close_far_containers();
        self.sweep_chests();
        self.flush_lids(None);
        let mut gone = Vec::new();
        let mut replaced = Vec::new();
        let mut lit = Vec::new();
        let mut updates: Vec<(BlockPos, bool)> = Vec::new();
        let sweep = self.tick.is_multiple_of(SWEEP_INTERVAL);
        for (pos, live) in &mut self.containers.furnaces {
            let block = self
                .region
                .block(*pos)
                .and_then(|id| self.states.state(id))
                .map(|b| Smelter::of_block(&b.name));
            match block {
                None => {
                    gone.push(*pos);
                    continue;
                }
                Some(kind) if kind != Some(live.furnace.kind) => {
                    replaced.push(*pos);
                    continue;
                }
                Some(_) => {}
            }
            let sessions = &self.sessions;
            live.viewers.retain(|id| {
                sessions
                    .get(id)
                    .and_then(|s| s.view.as_ref())
                    .and_then(|v| v.container.open)
                    .is_some_and(|o| o.pos == *pos)
            });
            if live.furnace.idle() {
                if sweep && live.viewers.is_empty() {
                    gone.push(*pos);
                }
                continue;
            }
            let ticked = live
                .furnace
                .tick(&self.item_table, &self.containers.recipes);
            if ticked.slots || ticked.progress {
                persist(&mut self.region, &self.item_table, *pos, &live.furnace);
                updates.push((*pos, ticked.slots));
            }
            if let Some(on) = ticked.lit {
                lit.push((*pos, live.furnace.kind, on));
            }
        }
        for pos in gone {
            self.containers.furnaces.remove(&pos);
        }
        for pos in replaced {
            self.discard_block_entity(pos);
        }
        for (pos, slots) in updates {
            self.furnace_changed(pos, slots);
        }
        for (pos, kind, on) in lit {
            self.swap_lit(pos, kind, on);
        }
    }

    fn furnace_changed(&mut self, pos: BlockPos, slots: bool) {
        let Some(live) = self.containers.furnaces.get(&pos) else {
            return;
        };
        let stacks = live.furnace.slots;
        let values = progress(&live.furnace);
        let viewers = live.viewers.clone();
        for id in viewers {
            let Some(s) = self.sessions.get_mut(&id) else {
                continue;
            };
            let Some(view) = s.view.as_mut() else {
                continue;
            };
            let Some(mut open) = view.container.open.filter(|o| o.pos == pos) else {
                continue;
            };
            if slots {
                let changed = view.inventory.sync_block(&stacks);
                view.dirty.extend(changed);
            }
            let packets = progress_packets(&mut open, values, false);
            view.container.open = Some(open);
            for packet in packets {
                push_packet(s, packet);
            }
        }
    }

    fn swap_lit(&mut self, pos: BlockPos, kind: Smelter, on: bool) {
        let target = if on { kind.lit_block() } else { kind.block() };
        let Some(state) = self.region.block(pos).and_then(|id| self.states.state(id)) else {
            return;
        };
        if &*state.name == target {
            return;
        }
        let properties: Vec<(&str, PropertyValue)> = state
            .properties
            .iter()
            .map(|(k, v)| (&**k, v.clone()))
            .collect();
        let Some(next) = self.states.find(target, &properties) else {
            return;
        };
        if self.region.set_block(pos, next).is_err() {
            return;
        }
        let Some(id) = self.states.network_id(next, self.setup.ids) else {
            return;
        };
        let packet = ServerPacket::from(UpdateBlock {
            position: wire(pos),
            block_runtime_id: id,
            flags: update_flags::NETWORK,
            layer: 0,
        });
        let Ok(bytes) = codec::encode_packet(&packet) else {
            return;
        };
        let chunk = pos.chunk();
        for s in self.sessions.values_mut() {
            if s.view.as_ref().is_some_and(|v| v.sent.contains(&chunk)) {
                s.pending.push(bytes.clone());
            }
        }
    }

    fn close_far_containers(&mut self) {
        let reach = self.reach() + CLOSE_SLACK;
        let far: Vec<SessionId> = self
            .sessions
            .iter()
            .filter(|(_, s)| {
                s.view.as_ref().is_some_and(|v| {
                    v.container.open.is_some_and(|o| {
                        if !v.health.alive() {
                            return true;
                        }
                        let wanted = self
                            .region
                            .block(o.pos)
                            .and_then(|id| kind_of(&self.states, id))
                            .map(type_of);
                        wanted != Some(o.container_type)
                            || !within_reach(v.player.network_position(), o.pos, reach)
                    })
                })
            })
            .map(|(id, _)| *id)
            .collect();
        for id in far {
            if let Some(mut s) = self.sessions.remove(&id) {
                self.close_by_server(&mut s);
                self.sessions.insert(id, s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_ids_cycle_from_one_to_ninety_nine() {
        let mut v = Viewer::default();
        let ids: Vec<u8> = (0..100).map(|_| v.next_window()).collect();
        assert_eq!(ids.first(), Some(&1));
        assert_eq!(ids.get(98), Some(&99));
        assert_eq!(ids.get(99), Some(&1));
    }

    #[test]
    fn container_types_follow_the_window() {
        assert_eq!(type_of(Window::Table), 1);
        assert_eq!(type_of(Window::Smelter(Smelter::Furnace)), 2);
        assert_eq!(type_of(Window::Smelter(Smelter::BlastFurnace)), 27);
        assert_eq!(type_of(Window::Smelter(Smelter::Smoker)), 28);
        assert_eq!(
            type_of(Window::Chest {
                kind: Kind::Barrel,
                double: false
            }),
            0
        );
    }

    #[test]
    fn progress_is_sent_only_when_it_changes() {
        let mut open = Open {
            window_id: 3,
            container_type: 2,
            pos: BlockPos::new(0, 0, 0),
            key: BlockPos::new(0, 0, 0),
            sent: [-1; 3],
        };
        assert_eq!(progress_packets(&mut open, [0, 1600, 1600], false).len(), 3);
        assert_eq!(progress_packets(&mut open, [1, 1599, 1600], false).len(), 2);
        assert_eq!(progress_packets(&mut open, [1, 1599, 1600], false).len(), 0);
        assert_eq!(progress_packets(&mut open, [1, 1599, 1600], true).len(), 3);
    }
}
