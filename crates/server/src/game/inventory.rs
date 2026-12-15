use std::collections::HashMap;
use std::time::Instant;

use lesslands_entity::Handle;
use lesslands_entity::item::chunk_of;
use lesslands_proto::packets::ServerPacket;
use lesslands_proto::packets::actor::{
    AddItemActor, EntityMetadata, MoveActorAbsolute, RemoveActor, SetActorMotion, TakeItemActor,
    move_flag,
};
use lesslands_proto::packets::common::{BlockPos as WireBlockPos, Vec3};
use lesslands_proto::packets::inventory::{
    ContainerClose, ContainerOpen, FullContainerName, Interact, InventoryContent, InventorySlot,
    InventoryTransaction, MobEquipment, TransactionData, container_type, interact_action, window,
};
use lesslands_proto::packets::player_auth_input::{InventorySourceType, UseItemAction};
use lesslands_proto::packets::stack_request::{
    ItemStackResponse, StackRequest, StackResponse, status,
};
use lesslands_sim::inventory::{
    Books, Context, GRID_FIRST_SLOT, GRID_SLOTS, Inventory, MAIN_SLOTS, Place, Problem,
};
use lesslands_sim::items::wire_item;
use lesslands_sim::movement::{Aabb, WorldView};
use lesslands_types::BlockPos;
use lesslands_world::{Stack, Tool};

use super::{End, Game, Mode, Session, Stage, View, codec, push};

pub const MAX_ENTITIES: usize = 1 << 20;
pub const DROPS_PER_SECOND: u32 = 20;
pub const DROP_BURST: u32 = 40;
pub const UI_SLOTS: usize = 54;
pub const CREATED_SLOT: u32 = 50;
pub const INVENTORY_WINDOW: u8 = 0;
pub const CLOSE_ANY: u8 = 0xFF;
pub const PLAYER_HALF_WIDTH: f32 = 0.3;
pub const PLAYER_HEIGHT: f32 = 1.8;
pub const MAX_REQUESTS_PER_PACKET: usize = 16;
pub const MAX_GIVE: u32 = 64 * MAX_SLOTS_U32;
const MAX_SLOTS_U32: u32 = MAIN_SLOTS as u32;

fn window_of(place: Place, container: u32) -> (u32, u32) {
    match place {
        Place::Main(i) => (window::INVENTORY, u32::from(i)),
        Place::Armor(i) => (window::ARMOUR, u32::from(i)),
        Place::Offhand => (window::OFFHAND, 0),
        Place::Cursor => (window::UI, 0),
        Place::Created => (window::UI, CREATED_SLOT),
        Place::Grid(i) => (window::UI, u32::from(GRID_FIRST_SLOT + i)),
        Place::Block(i) => (container, u32::from(i)),
    }
}

fn wire(v: [f32; 3]) -> Vec3 {
    Vec3 {
        x: v[0],
        y: v[1],
        z: v[2],
    }
}

fn encode(packet: ServerPacket) -> Option<Vec<u8>> {
    match codec::encode_packet(&packet) {
        Ok(bytes) => Some(bytes),
        Err(e) => {
            crate::error!("cannot encode a packet: {e}");
            None
        }
    }
}

fn body(view: &View) -> Aabb {
    let feet = view.player.feet();
    Aabb::new(
        Vec3 {
            x: feet.x - PLAYER_HALF_WIDTH,
            y: feet.y,
            z: feet.z - PLAYER_HALF_WIDTH,
        },
        Vec3 {
            x: feet.x + PLAYER_HALF_WIDTH,
            y: feet.y + PLAYER_HEIGHT,
            z: feet.z + PLAYER_HALF_WIDTH,
        },
    )
}

impl Game {
    pub(super) fn item_instance(
        &self,
        slot: Option<lesslands_sim::inventory::Slot>,
    ) -> lesslands_proto::packets::item::ItemInstance {
        wire_item(
            &self.item_table,
            &self.states,
            self.setup.ids,
            slot.as_ref().map(|s| &s.stack),
            slot.map(|s| s.net_id),
        )
    }

    pub(super) fn send_inventory(&self, s: &mut Session) {
        let Some(view) = s.view.as_ref() else {
            return;
        };
        let inv = &view.inventory;
        let main = inv
            .main()
            .iter()
            .map(|slot| self.item_instance(*slot))
            .collect();
        let armor = inv
            .armor()
            .iter()
            .map(|slot| self.item_instance(*slot))
            .collect();
        let mut ui = vec![lesslands_proto::packets::item::ItemInstance::default(); UI_SLOTS];
        if let Some(first) = ui.first_mut() {
            *first = self.item_instance(inv.cursor());
        }
        for (i, cell) in (0u8..).zip(ui.iter_mut().skip(usize::from(GRID_FIRST_SLOT))) {
            if usize::from(i) >= GRID_SLOTS {
                break;
            }
            *cell = self.item_instance(inv.get(Place::Grid(i)));
        }
        let lists = [
            (window::INVENTORY, main),
            (window::OFFHAND, vec![self.item_instance(inv.offhand())]),
            (window::ARMOUR, armor),
            (window::UI, ui),
        ];
        for (id, content) in lists {
            push(
                &mut s.pending,
                InventoryContent {
                    window_id: id,
                    content,
                    container: FullContainerName::default(),
                    storage_item: lesslands_proto::packets::item::ItemInstance::default(),
                },
            );
        }
        self.send_container_content(s);
    }

    pub(super) fn flush_inventory(&self, s: &mut Session) {
        let Some(view) = s.view.as_mut() else {
            return;
        };
        if view.resync {
            view.resync = false;
            view.dirty.clear();
            self.send_inventory(s);
            return;
        }
        if view.dirty.is_empty() {
            return;
        }
        let mut dirty = std::mem::take(&mut view.dirty);
        dirty.sort_unstable();
        dirty.dedup();
        let held = view.inventory.held_slot();
        let container = view.container.window_id();
        let updates: Vec<InventorySlot> = dirty
            .iter()
            .filter(|place| !matches!(place, Place::Block(_)) || container.is_some())
            .map(|&place| {
                let (window_id, slot) = window_of(place, container.map_or(0, u32::from));
                InventorySlot {
                    window_id,
                    slot,
                    container: None,
                    storage_item: None,
                    new_item: self.item_instance(view.inventory.get(place)),
                }
            })
            .collect();
        let held_changed = dirty.contains(&Place::Main(held));
        let runtime_id = view.runtime_id;
        let held_item = self.item_instance(view.inventory.held());
        for packet in updates {
            push(&mut s.pending, packet);
        }
        if held_changed {
            push(
                &mut s.pending,
                MobEquipment {
                    entity_runtime_id: runtime_id,
                    new_item: held_item,
                    inventory_slot: held,
                    hotbar_slot: held,
                    window_id: INVENTORY_WINDOW,
                },
            );
        }
    }

    pub(super) fn held_tool(&self, s: &Session) -> Option<Tool> {
        let view = s.view.as_ref()?;
        let held = view.inventory.held()?;
        self.item_table.tool(held.stack.item)
    }

    fn drop_budget(&self, view: &mut View, now: Instant) -> u16 {
        let feet = view.player.feet();
        let room = self.items.drop_room(chunk_of([feet.x, feet.y, feet.z]));
        let tokens = view.drops.available(self.elapsed(now));
        room.min(u16::try_from(tokens).unwrap_or(u16::MAX))
    }

    pub(super) fn throw(&mut self, view: &mut View, stack: Stack, now: Instant) {
        let feet = view.player.feet();
        let rotation = view.player.rotation();
        view.drops.spend(self.elapsed(now), 1);
        let spawned = self.items.spawn_thrown(
            &mut self.ids,
            stack,
            [feet.x, feet.y, feet.z],
            rotation.yaw,
            rotation.pitch,
        );
        if spawned.is_err() {
            let (added, changed) = view.inventory.add(&self.item_table, stack);
            view.dirty.extend(changed);
            if added < stack.count {
                crate::warn!("a dropped stack was lost: the item store is full");
            }
        }
    }

    fn strike(&mut self, s: &mut Session, problem: Problem, now: Instant) -> Result<(), End> {
        if let Some(view) = s.view.as_mut() {
            view.refused_stacks = view.refused_stacks.saturating_add(1);
            if view.refused_stacks == 1 {
                crate::info!(
                    "{}: inventory request refused: {}",
                    s.name.as_deref().unwrap_or("a player"),
                    problem.reason()
                );
            }
        }
        if problem.is_invalid() {
            let verdict = s.budgets.on_malformed(self.elapsed(now));
            self.allow(s, verdict)?;
        }
        Ok(())
    }

    pub(super) fn drop_inventory(&mut self, s: &mut Session) {
        if self.keep_inventory || self.setup.game_mode != Mode::Survival {
            return;
        }
        let Some(view) = s.view.as_mut() else {
            return;
        };
        let feet = view.player.feet();
        let at = [
            feet.x,
            feet.y + lesslands_sim::movement::constants::PLAYER_HEIGHT_OFFSET,
            feet.z,
        ];
        let stacks: Vec<Stack> = Inventory::places()
            .filter_map(|place| view.inventory.get(place).map(|slot| slot.stack))
            .collect();
        view.inventory.clear();
        view.dirty.clear();
        for stack in stacks {
            if let Err(refused) =
                self.items
                    .spawn_death_drop(&mut self.ids, &self.item_table, stack, at)
            {
                crate::warn!("death drop refused: {refused:?}");
            }
        }
    }

    fn refuse_while_dead(
        &mut self,
        s: &mut Session,
        requests: &[StackRequest],
        now: Instant,
    ) -> Result<bool, End> {
        let Some(view) = s.view.as_mut() else {
            return Ok(false);
        };
        if view.health.alive() {
            return Ok(false);
        }
        view.resync = true;
        let responses = requests
            .iter()
            .map(|r| StackResponse {
                status: status::ERROR,
                request_id: r.request_id,
                containers: None,
            })
            .collect();
        push(&mut s.pending, ItemStackResponse { responses });
        self.refuse_life_action(s, now)?;
        Ok(true)
    }

    pub(super) fn stack_requests(
        &mut self,
        s: &mut Session,
        requests: &[StackRequest],
        now: Instant,
    ) -> Result<(), End> {
        if self.refuse_while_dead(s, requests, now)? {
            return Ok(());
        }
        let mut responses = Vec::with_capacity(requests.len());
        let mut problems = Vec::new();
        let mut refused = Vec::new();
        let (kept, extra) = requests.split_at(requests.len().min(MAX_REQUESTS_PER_PACKET));
        if !extra.is_empty() {
            problems.push(Problem::Invalid("too many requests in one packet"));
            refused.extend(extra.iter().map(|r| StackResponse {
                status: status::ERROR,
                request_id: r.request_id,
                containers: None,
            }));
            if let Some(view) = s.view.as_mut() {
                view.resync = true;
            }
        }
        for request in kept {
            let Some(mut view) = s.view.take() else {
                return Ok(());
            };
            let ctx = Context {
                creative: self.setup.game_mode == Mode::Creative,
                tick: self.tick,
                drop_room: self.drop_budget(&mut view, now),
            };
            let outcome = view.inventory.handle_with(
                &self.item_table,
                request,
                ctx,
                Books {
                    creative: Some(self.placing.catalog()),
                    recipes: Some(self.recipes()),
                },
            );
            for stack in outcome.drops {
                self.throw(&mut view, stack, now);
            }
            if let Some(problem) = outcome.problem {
                view.resync = true;
                problems.push(problem);
            }
            s.view = Some(view);
            responses.push(outcome.response);
        }
        self.store_container(s);
        responses.extend(refused);
        push(&mut s.pending, ItemStackResponse { responses });
        for problem in problems {
            self.strike(s, problem, now)?;
        }
        Ok(())
    }

    pub(super) fn equipment(
        &mut self,
        s: &mut Session,
        p: &MobEquipment,
        now: Instant,
    ) -> Result<(), End> {
        let Some(view) = s.view.as_mut() else {
            return Ok(());
        };
        let valid = p.entity_runtime_id == view.runtime_id
            && p.window_id == INVENTORY_WINDOW
            && p.inventory_slot == p.hotbar_slot
            && view.inventory.set_held_slot(p.hotbar_slot);
        if !valid {
            view.resync = true;
            return self.strike(s, Problem::Invalid("bad held slot"), now);
        }
        let expected = self.item_instance(view.inventory.held());
        if expected.network_id != p.new_item.network_id || expected.count != p.new_item.count {
            view.dirty.push(Place::Main(p.hotbar_slot));
        }
        Ok(())
    }

    pub(super) fn interact(&mut self, s: &mut Session, p: &Interact) {
        let Some(view) = s.view.as_ref() else {
            return;
        };
        if p.action != interact_action::OPEN_INVENTORY || p.target_runtime_id != view.runtime_id {
            return;
        }
        let feet = view.player.feet();
        push(
            &mut s.pending,
            ContainerOpen {
                window_id: INVENTORY_WINDOW,
                container_type: container_type::INVENTORY,
                position: WireBlockPos {
                    x: feet.x.floor() as i32,
                    y: feet.y.floor() as i32,
                    z: feet.z.floor() as i32,
                },
                entity_unique_id: -1,
            },
        );
    }

    pub(super) fn container_close(&mut self, s: &mut Session, p: &ContainerClose, now: Instant) {
        let Some(mut view) = s.view.take() else {
            return;
        };
        let other = view
            .container
            .window_id()
            .is_some_and(|id| id != p.window_id && p.window_id != CLOSE_ANY);
        if !other {
            let (changed, rest) = view.inventory.return_cursor(&self.item_table);
            view.dirty.extend(changed);
            self.close_open(&mut view, Some(now));
            if let Some(rest) = rest
                && view.inventory.take(Place::Cursor, rest.count).is_some()
            {
                view.dirty.push(Place::Cursor);
                self.throw(&mut view, rest, now);
            }
        }
        s.view = Some(view);
        self.flush_lids(Some(s));
        if p.window_id == CLOSE_ANY {
            return;
        }
        push(
            &mut s.pending,
            ContainerClose {
                window_id: p.window_id,
                container_type: p.container_type,
                server_side: false,
            },
        );
    }

    pub(super) fn transaction(
        &mut self,
        s: &mut Session,
        p: &InventoryTransaction,
        now: Instant,
    ) -> Result<(), End> {
        match &p.data {
            TransactionData::Normal => {}
            TransactionData::Mismatch => {
                if let Some(view) = s.view.as_mut() {
                    view.resync = true;
                }
                return Ok(());
            }
            TransactionData::UseItem(t) if t.action_type == UseItemAction::ClickBlock => {
                return self.use_item_on_block(s, t, now);
            }
            TransactionData::UseItem(t) if t.action_type == UseItemAction::ClickAir => {
                return self.use_item_in_air(s, t, now);
            }
            TransactionData::ReleaseItem(_) => {
                self.stop_eating(s);
                return Ok(());
            }
            _ => return Ok(()),
        }
        if s.view.as_ref().is_some_and(|v| !v.health.alive()) {
            if let Some(view) = s.view.as_mut() {
                view.resync = true;
            }
            return self.refuse_life_action(s, now);
        }
        let Some(mut view) = s.view.take() else {
            return Ok(());
        };
        view.resync = true;
        let result = self.legacy_drop(&mut view, p, now);
        s.view = Some(view);
        match result {
            Ok(()) => Ok(()),
            Err(problem) => self.strike(s, problem, now),
        }
    }

    fn legacy_drop(
        &mut self,
        view: &mut View,
        p: &InventoryTransaction,
        now: Instant,
    ) -> Result<(), Problem> {
        let [a, b] = p.actions.as_slice() else {
            return Err(Problem::Invalid("drop transaction needs two actions"));
        };
        let mut count = None;
        let mut source = None;
        for action in [a, b] {
            let world = action.source_type == InventorySourceType::World && action.slot == 0;
            let container =
                action.source_type == InventorySourceType::Container && action.window_id == Some(0);
            if world && action.old_item.network_id == 0 {
                count = Some(action.new_item.count);
            } else if container && action.old_item.network_id != 0 {
                source = Some(action);
            } else {
                return Err(Problem::Invalid("unexpected drop transaction action"));
            }
        }
        let (Some(count), Some(source)) = (count, source) else {
            return Err(Problem::Invalid("incomplete drop transaction"));
        };
        let room = self.drop_budget(view, now);
        let (_, stack) = view.inventory.legacy_drop(
            source.slot,
            count,
            source.old_item.network_id,
            source.old_item.count,
            &self.item_table,
            room,
        )?;
        self.throw(view, stack, now);
        Ok(())
    }

    pub(super) fn block_loot(&mut self, s: &mut Session, pos: BlockPos, block: &str) {
        if self.setup.game_mode != Mode::Survival {
            return;
        }
        let tool = self.held_tool(s);
        if let Some(spec) = lesslands_world::drops(block, tool.as_ref())
            && let Some(item) = self.item_table.by_name(spec.item)
        {
            let count = self.loot.range_u8(spec.min, spec.max);
            let max = self.item_table.max_stack(item);
            let stack = Stack::new(item, count.min(max));
            if let Err(refused) =
                self.items
                    .spawn_block_drop(&mut self.ids, &self.item_table, stack, pos)
            {
                crate::warn!("block drop refused: {refused:?}");
            }
        }
        let hard = lesslands_world::break_info(block).is_some_and(|i| i.hardness > 0.0);
        if hard
            && let Some(view) = s.view.as_mut()
            && let Some(place) = view.inventory.wear_held(&self.item_table)
        {
            view.dirty.push(place);
        }
    }

    pub(super) fn tick_items(&mut self) {
        let world = WorldView::new(&self.region, &self.solids);
        let report = self.items.step(&world, &mut self.ids, &self.item_table);
        let mut collectors = Vec::new();
        let mut owners = Vec::new();
        for (id, s) in &self.sessions {
            if s.stage == Stage::Playing
                && let Some(view) = s.view.as_ref()
                && view.health.alive()
            {
                collectors.push(body(view));
                owners.push(*id);
            }
        }
        let mut taken: Vec<(Handle, u64, u64)> = Vec::new();
        for (handle, index) in self.items.pickups(&collectors) {
            let Some(owner) = owners.get(index) else {
                continue;
            };
            let Some(view) = self.sessions.get_mut(owner).and_then(|s| s.view.as_mut()) else {
                continue;
            };
            let Some((_, item)) = self.items.get(handle) else {
                continue;
            };
            let stack = item.stack;
            let room = view.inventory.room_for(&self.item_table, &stack);
            let count = u8::try_from(room.min(u32::from(stack.count))).unwrap_or(0);
            if count == 0 {
                continue;
            }
            let Some((id, got)) = self.items.take(&mut self.ids, handle, count) else {
                continue;
            };
            let (added, changed) = view.inventory.add(&self.item_table, got);
            view.dirty.extend(changed);
            if added < got.count {
                crate::warn!("picked up items did not fit");
            }
            taken.push((handle, id.get(), view.runtime_id));
        }
        self.sync_items(&report.moved, &taken);
    }

    fn sync_items(&mut self, moved: &[Handle], taken: &[(Handle, u64, u64)]) {
        let mut motions: HashMap<Handle, Vec<Vec<u8>>> = HashMap::new();
        for &handle in moved {
            let Some((id, item)) = self.items.get(handle) else {
                continue;
            };
            let flags = if item.on_ground {
                move_flag::ON_GROUND
            } else {
                0
            };
            let packets = [
                MoveActorAbsolute {
                    entity_runtime_id: id.get(),
                    flags,
                    position: wire(item.position),
                    pitch: 0,
                    yaw: 0,
                    head_yaw: 0,
                }
                .into(),
                SetActorMotion {
                    entity_runtime_id: id.get(),
                    velocity: wire(item.velocity),
                    tick: self.tick,
                }
                .into(),
            ];
            let bytes: Vec<Vec<u8>> = packets.into_iter().filter_map(encode).collect();
            motions.insert(handle, bytes);
        }
        let takes: Vec<(Handle, Vec<u8>)> = taken
            .iter()
            .filter_map(|&(handle, item, taker)| {
                encode(
                    TakeItemActor {
                        item_runtime_id: item,
                        taker_runtime_id: taker,
                    }
                    .into(),
                )
                .map(|b| (handle, b))
            })
            .collect();
        let mut adds: HashMap<Handle, Option<Vec<u8>>> = HashMap::new();
        let chunks: Vec<_> = self.items.chunks().collect();
        let sessions: Vec<_> = self.sessions.keys().copied().collect();
        for sid in sessions {
            let Some(mut s) = self.sessions.remove(&sid) else {
                continue;
            };
            if let Some(view) = s.view.as_mut() {
                for (handle, bytes) in &takes {
                    if view.known.contains_key(handle) {
                        s.pending.push(bytes.clone());
                    }
                }
                let items = &self.items;
                let mut gone = Vec::new();
                view.known.retain(|handle, id| {
                    let visible = items
                        .entities()
                        .get(*handle)
                        .is_some_and(|e| view.sent.contains(&e.chunk));
                    if !visible {
                        gone.push(*id);
                    }
                    visible
                });
                for id in gone {
                    if let Some(bytes) = encode(
                        RemoveActor {
                            entity_unique_id: i64::try_from(id).unwrap_or(i64::MAX),
                        }
                        .into(),
                    ) {
                        s.pending.push(bytes);
                    }
                }
                for chunk in &chunks {
                    if !view.sent.contains(chunk) {
                        continue;
                    }
                    for &handle in self.items.in_chunk(*chunk) {
                        if view.known.contains_key(&handle) {
                            continue;
                        }
                        let bytes = adds
                            .entry(handle)
                            .or_insert_with(|| self.add_packet(handle))
                            .clone();
                        if let (Some(bytes), Some((id, _))) = (bytes, self.items.get(handle)) {
                            s.pending.push(bytes);
                            view.known.insert(handle, id.get());
                        }
                    }
                }
                for (handle, bytes) in &motions {
                    if view.known.contains_key(handle) && !adds.contains_key(handle) {
                        s.pending.extend(bytes.iter().cloned());
                    }
                }
            }
            self.sessions.insert(sid, s);
        }
    }

    fn add_packet(&self, handle: Handle) -> Option<Vec<u8>> {
        let (id, item) = self.items.get(handle)?;
        encode(
            AddItemActor {
                entity_unique_id: id.unique(),
                entity_runtime_id: id.get(),
                item: wire_item(
                    &self.item_table,
                    &self.states,
                    self.setup.ids,
                    Some(&item.stack),
                    None,
                ),
                position: wire(item.position),
                velocity: wire(item.velocity),
                metadata: EntityMetadata::new(),
                from_fishing: false,
            }
            .into(),
        )
    }

    pub fn give(&mut self, player: &str, item: &str, count: u32) -> Result<String, String> {
        let name = if item.contains(':') {
            item.to_owned()
        } else {
            format!("minecraft:{item}")
        };
        let id = self
            .item_table
            .by_name(&name)
            .ok_or_else(|| format!("unknown item {name}"))?;
        let target = self
            .sessions
            .values_mut()
            .find(|s| {
                s.stage == Stage::Playing
                    && s.name
                        .as_deref()
                        .is_some_and(|n| n.eq_ignore_ascii_case(player))
            })
            .ok_or_else(|| format!("{player} is not online"))?;
        let view = target
            .view
            .as_mut()
            .ok_or_else(|| format!("{player} is not online"))?;
        let max = u32::from(self.item_table.max_stack(id));
        let mut left = count.clamp(1, MAX_GIVE);
        let mut given = 0u32;
        while left > 0 {
            let chunk = u8::try_from(left.min(max)).unwrap_or(1);
            let (added, changed) = view.inventory.add(&self.item_table, Stack::new(id, chunk));
            view.dirty.extend(changed);
            given += u32::from(added);
            left -= u32::from(chunk);
            if added < chunk {
                break;
            }
        }
        if given == 0 {
            return Err(format!("{player} has no room for {name}"));
        }
        Ok(format!("gave {given} {name} to {player}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_map_to_their_windows() {
        assert_eq!(window_of(Place::Main(35), 4), (0, 35));
        assert_eq!(window_of(Place::Armor(3), 4), (120, 3));
        assert_eq!(window_of(Place::Offhand, 4), (119, 0));
        assert_eq!(window_of(Place::Cursor, 4), (124, 0));
        assert_eq!(window_of(Place::Grid(0), 4), (124, 28));
        assert_eq!(window_of(Place::Grid(12), 4), (124, 40));
        assert_eq!(window_of(Place::Created, 4), (124, 50));
        assert_eq!(window_of(Place::Block(2), 4), (4, 2));
    }
}
