use lesslands_net::session::SessionId;
use lesslands_proto::packets::ServerPacket;
use lesslands_proto::packets::block::{
    BlockActorData, BlockEvent, UpdateBlock, block_event, update_flags,
};
use lesslands_proto::packets::common::Vec3;
use lesslands_proto::packets::sound::LevelSoundEvent;
use lesslands_sim::chest::{self, Chest, Kind, SLOTS};
use lesslands_sim::placement::Direction;
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::{BlockEntity, BlockStates, PropertyValue, Region, Stack};

use super::super::{Game, Session, codec};
use super::wire;

pub const MAX_OPEN_CHESTS: usize = 1 << 16;

pub(in crate::game) struct Group {
    pub(super) kind: Kind,
    pub(super) halves: Vec<BlockPos>,
    pub(super) slots: Vec<Option<Stack>>,
    pub(super) viewers: Vec<SessionId>,
}

pub(in crate::game) struct Lid {
    kind: Kind,
    halves: Vec<BlockPos>,
    open: bool,
}

fn chest_block(
    region: &Region,
    states: &BlockStates,
    pos: BlockPos,
) -> Option<(Kind, Option<Direction>)> {
    let state = states.state(region.block(pos)?)?;
    let kind = Kind::of_block(&state.name)?;
    let facing = state
        .properties
        .iter()
        .find(|(k, _)| &**k == chest::FACING)
        .and_then(|(_, v)| match v {
            PropertyValue::String(s) => chest::facing(s),
            _ => None,
        });
    Some((kind, facing))
}

fn record(region: &Region, pos: BlockPos) -> Option<&BlockEntity> {
    region.chunk(pos.chunk())?.block_entity(pos)
}

fn paired_record(region: &Region, pos: BlockPos, kind: Kind) -> Option<BlockPos> {
    let r = record(region, pos)?;
    if Kind::of_block(&r.kind) != Some(kind) {
        return None;
    }
    chest::stored_pair(r)
}

pub(super) fn partner(region: &Region, states: &BlockStates, pos: BlockPos) -> Option<BlockPos> {
    let (kind, facing) = chest_block(region, states, pos)?;
    let other = paired_record(region, pos, kind)?;
    if chest_block(region, states, other)? != (kind, facing) {
        return None;
    }
    (paired_record(region, other, kind)? == pos).then_some(other)
}

fn layout(region: &Region, states: &BlockStates, pos: BlockPos) -> Option<(Kind, Vec<BlockPos>)> {
    let (kind, facing) = chest_block(region, states, pos)?;
    match (partner(region, states, pos), facing) {
        (Some(other), Some(facing)) => {
            if chest::leads(pos, facing, other) {
                Some((kind, vec![pos, other]))
            } else {
                Some((kind, vec![other, pos]))
            }
        }
        _ => Some((kind, vec![pos])),
    }
}

pub(in crate::game) fn chunk_entities(
    region: &Region,
    states: &BlockStates,
    pos: ChunkPos,
) -> Vec<u8> {
    let Some(c) = region.chunk(pos) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for r in c.block_entities() {
        let Some((kind, _)) = chest_block(region, states, r.pos) else {
            continue;
        };
        if !kind.pairs() || Kind::of_block(&r.kind) != Some(kind) {
            continue;
        }
        match chest::network_nbt(kind, r.pos, partner(region, states, r.pos)) {
            Ok(bytes) => out.extend(bytes),
            Err(e) => crate::warn!("chest at {} {} {}: {e:?}", r.pos.x, r.pos.y, r.pos.z),
        }
    }
    out
}

fn centre(halves: &[BlockPos]) -> Vec3 {
    let n = halves.len().max(1) as f32;
    let sum = |f: fn(&BlockPos) -> i32| halves.iter().map(|p| f(p) as f32 + 0.5).sum::<f32>() / n;
    Vec3 {
        x: sum(|p| p.x),
        y: sum(|p| p.y),
        z: sum(|p| p.z),
    }
}

fn slots_of(slots: &[Option<Stack>], half: usize) -> [Option<Stack>; SLOTS] {
    let mut out = [None; SLOTS];
    for (cell, stack) in out.iter_mut().zip(slots.iter().skip(half * SLOTS)) {
        *cell = *stack;
    }
    out
}

impl Game {
    fn notify(&mut self, s: Option<&mut Session>, chunk: ChunkPos, packet: ServerPacket) {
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
        if let Some(s) = s
            && sees(s)
        {
            s.pending.push(bytes);
        }
    }

    pub(super) fn chest_ready(&mut self, pos: BlockPos) -> Option<(BlockPos, Kind, bool)> {
        let (kind, halves) = layout(&self.region, &self.states, pos)?;
        let key = *halves.first()?;
        let double = halves.len() == 2;
        if let Some(g) = self.containers.chests.get(&key) {
            return (g.kind == kind && g.halves == halves).then_some((key, kind, double));
        }
        if self.containers.chests.len() >= MAX_OPEN_CHESTS {
            if !self.containers.chests_full_reported {
                self.containers.chests_full_reported = true;
                crate::warn!("too many open chests; new ones do not open");
            }
            return None;
        }
        let mut slots = Vec::with_capacity(halves.len() * SLOTS);
        for half in &halves {
            let pair = halves.iter().copied().find(|h| h != half);
            let stored = record(&self.region, *half)
                .and_then(|r| Chest::from_record(r, &self.item_table))
                .filter(|c| c.kind == kind);
            let chest = Chest {
                kind,
                slots: stored.as_ref().map_or([None; SLOTS], |c| c.slots),
                pair,
            };
            if stored.as_ref() != Some(&chest) {
                let record = chest.to_record(*half, &self.item_table);
                let c = self.region.chunk_mut(half.chunk())?;
                if let Err(e) = c.set_block_entity(record) {
                    crate::warn!("chest at {} {} {}: not opened: {e}", half.x, half.y, half.z);
                    return None;
                }
                self.region.mark_dirty(half.chunk());
            }
            slots.extend(chest.slots);
        }
        self.containers.chests.insert(
            key,
            Group {
                kind,
                halves,
                slots,
                viewers: Vec::new(),
            },
        );
        Some((key, kind, double))
    }

    pub(super) fn join_chest(
        &mut self,
        session: SessionId,
        key: BlockPos,
    ) -> Option<Vec<Option<Stack>>> {
        let g = self.containers.chests.get_mut(&key)?;
        g.viewers.push(session);
        if g.viewers.len() == 1 {
            self.containers.lids.push(Lid {
                kind: g.kind,
                halves: g.halves.clone(),
                open: true,
            });
        }
        Some(g.slots.clone())
    }

    pub(super) fn leave_chest(&mut self, session: SessionId, key: BlockPos) {
        let Some(g) = self.containers.chests.get_mut(&key) else {
            return;
        };
        g.viewers.retain(|v| *v != session);
        if g.viewers.is_empty() {
            self.close_group(key);
        }
    }

    pub(super) fn sweep_chests(&mut self) {
        let sessions = &self.sessions;
        let mut empty = Vec::new();
        for (key, g) in &mut self.containers.chests {
            g.viewers.retain(|id| {
                sessions
                    .get(id)
                    .and_then(|s| s.view.as_ref())
                    .and_then(|v| v.container.open)
                    .is_some_and(|o| o.key == *key)
            });
            if g.viewers.is_empty() {
                empty.push(*key);
            }
        }
        for key in empty {
            self.close_group(key);
        }
    }

    fn close_group(&mut self, key: BlockPos) {
        let Some(g) = self.containers.chests.remove(&key) else {
            return;
        };
        for half in &g.halves {
            let empty = record(&self.region, *half)
                .and_then(|r| Chest::from_record(r, &self.item_table))
                .is_some_and(|c| c.kind == g.kind && c.is_empty() && c.pair.is_none());
            if empty
                && let Some(c) = self.region.chunk_mut(half.chunk())
                && c.remove_block_entity(*half).is_some()
            {
                self.region.mark_dirty(half.chunk());
            }
        }
        self.containers.lids.push(Lid {
            kind: g.kind,
            halves: g.halves,
            open: false,
        });
    }

    pub(super) fn store_chest(
        &mut self,
        key: BlockPos,
        stacks: Vec<Option<Stack>>,
    ) -> Option<Vec<SessionId>> {
        let g = self.containers.chests.get_mut(&key)?;
        if g.slots == stacks {
            return None;
        }
        g.slots = stacks;
        for (i, half) in g.halves.iter().enumerate() {
            let chest = Chest {
                kind: g.kind,
                slots: slots_of(&g.slots, i),
                pair: g.halves.iter().copied().find(|h| h != half),
            };
            let Some(c) = self.region.chunk_mut(half.chunk()) else {
                continue;
            };
            match c.set_block_entity(chest.to_record(*half, &self.item_table)) {
                Ok(()) => {
                    self.region.mark_dirty(half.chunk());
                }
                Err(e) => {
                    crate::warn!("chest at {} {} {}: not stored: {e}", half.x, half.y, half.z)
                }
            }
        }
        Some(g.viewers.clone())
    }

    pub(super) fn chest_key(&self, pos: BlockPos) -> BlockPos {
        self.containers
            .chests
            .iter()
            .find(|(_, g)| g.halves.contains(&pos))
            .map_or(pos, |(key, _)| *key)
    }

    pub(in crate::game) fn flush_lids(&mut self, mut s: Option<&mut Session>) {
        for lid in std::mem::take(&mut self.containers.lids) {
            let Some(&first) = lid.halves.first() else {
                continue;
            };
            let mut packets: Vec<ServerPacket> = Vec::new();
            if lid.kind.pairs() {
                for half in &lid.halves {
                    if chest_block(&self.region, &self.states, *half)
                        .is_some_and(|(k, _)| k == lid.kind)
                    {
                        packets.push(
                            BlockEvent {
                                position: wire(*half),
                                event_type: block_event::CHANGE_CHEST_STATE,
                                event_data: i32::from(lid.open),
                            }
                            .into(),
                        );
                    }
                }
            } else if let Some(update) = self.set_open_bit(first, lid.open) {
                packets.push(update);
            }
            if packets.is_empty() {
                continue;
            }
            packets.push(
                LevelSoundEvent {
                    sound: if lid.open {
                        lid.kind.open_sound()
                    } else {
                        lid.kind.close_sound()
                    }
                    .into(),
                    position: centre(&lid.halves),
                    extra_data: -1,
                    entity_type: ":".into(),
                    baby_mob: false,
                    disable_relative_volume: false,
                    entity_unique_id: 0,
                    fire_at_position: None,
                }
                .into(),
            );
            for packet in packets {
                self.notify(s.as_deref_mut(), first.chunk(), packet);
            }
        }
    }

    fn set_open_bit(&mut self, pos: BlockPos, open: bool) -> Option<ServerPacket> {
        let state = self.states.state(self.region.block(pos)?)?;
        if Kind::of_block(&state.name) != Some(Kind::Barrel) {
            return None;
        }
        let properties: Vec<(&str, PropertyValue)> = state
            .properties
            .iter()
            .map(|(k, v)| {
                if &**k == chest::OPEN_BIT {
                    (&**k, PropertyValue::Byte(u8::from(open)))
                } else {
                    (&**k, v.clone())
                }
            })
            .collect();
        let next = self.states.find(Kind::Barrel.block(), &properties)?;
        self.region.set_block(pos, next).ok()?;
        let id = self.states.network_id(next, self.setup.ids)?;
        Some(
            UpdateBlock {
                position: wire(pos),
                block_runtime_id: id,
                flags: update_flags::NETWORK,
                layer: 0,
            }
            .into(),
        )
    }

    fn send_chest_data(&mut self, s: &mut Session, pos: BlockPos) {
        let Some((kind, _)) = chest_block(&self.region, &self.states, pos) else {
            return;
        };
        let pair = partner(&self.region, &self.states, pos);
        match chest::network_nbt(kind, pos, pair) {
            Ok(nbt) => self.notify(
                Some(s),
                pos.chunk(),
                BlockActorData {
                    position: wire(pos),
                    nbt,
                }
                .into(),
            ),
            Err(e) => crate::warn!("chest at {} {} {}: {e:?}", pos.x, pos.y, pos.z),
        }
    }

    fn write_chest(&mut self, pos: BlockPos, kind: Kind, pair: Option<BlockPos>) -> bool {
        let slots = record(&self.region, pos)
            .and_then(|r| Chest::from_record(r, &self.item_table))
            .filter(|c| c.kind == kind)
            .map_or([None; SLOTS], |c| c.slots);
        let chest = Chest { kind, slots, pair };
        let Some(c) = self.region.chunk_mut(pos.chunk()) else {
            return false;
        };
        let done = if chest.is_empty() && pair.is_none() {
            c.remove_block_entity(pos);
            true
        } else {
            c.set_block_entity(chest.to_record(pos, &self.item_table))
                .map_err(|e| {
                    crate::warn!("chest at {} {} {}: not paired: {e}", pos.x, pos.y, pos.z)
                })
                .is_ok()
        };
        self.region.mark_dirty(pos.chunk());
        done
    }

    pub(in crate::game) fn chest_placed(&mut self, s: &mut Session, pos: BlockPos) {
        let Some((kind, Some(facing))) = chest_block(&self.region, &self.states, pos) else {
            return;
        };
        if !kind.pairs() {
            return;
        }
        for other in chest::neighbours(pos, facing).into_iter().flatten() {
            if chest_block(&self.region, &self.states, other) != Some((kind, Some(facing)))
                || partner(&self.region, &self.states, other).is_some()
            {
                continue;
            }
            let key = self.chest_key(other);
            self.close_viewers(s, key);
            if !self.write_chest(pos, kind, Some(other)) {
                return;
            }
            if !self.write_chest(other, kind, Some(pos)) {
                self.write_chest(pos, kind, None);
                return;
            }
            self.send_chest_data(s, pos);
            self.send_chest_data(s, other);
            return;
        }
    }

    pub(super) fn unpair(&mut self, s: &mut Session, pos: BlockPos) {
        let Some(r) = record(&self.region, pos) else {
            return;
        };
        let Some(kind) = Kind::of_block(&r.kind) else {
            return;
        };
        let Some(other) = chest::stored_pair(r) else {
            return;
        };
        if paired_record(&self.region, other, kind) != Some(pos) {
            return;
        }
        self.write_chest(other, kind, None);
        self.send_chest_data(s, other);
    }

    pub(super) fn chest_contents(&self, pos: BlockPos) -> Vec<Stack> {
        record(&self.region, pos)
            .and_then(|r| Chest::from_record(r, &self.item_table))
            .map(|c| c.contents().collect())
            .unwrap_or_default()
    }
}
