use lesslands_net::session::SessionId;
use lesslands_proto::packets::PlayStatus;
use lesslands_proto::packets::login::{DisconnectReason, PlayStatusKind};
use lesslands_sim::chunk_encode::{self, ChunkEncoding, ChunkMode};
use lesslands_types::ChunkPos;
use lesslands_world::{ChunkReady, ChunkRequest, RegionError, RequesterId};

use super::containers::chunk_entities;
use super::{End, Game, Session, Stage, View, push, refresh_view, within};

pub const MAX_INSERTS_PER_TICK: usize = 256;
pub const MAX_REQUESTS_PER_TICK: usize = 32;
pub const REFUSAL_LOG_EVERY: u64 = 1000;

pub fn requester(session: SessionId) -> RequesterId {
    RequesterId(session.get())
}

fn distance2(pos: ChunkPos, center: ChunkPos) -> i64 {
    let dx = i64::from(pos.x) - i64::from(center.x);
    let dz = i64::from(pos.z) - i64::from(center.z);
    dx.saturating_mul(dx).saturating_add(dz.saturating_mul(dz))
}

impl Game {
    pub fn chunks_in_flight(&self) -> usize {
        self.source.in_flight()
    }

    fn unwait(&mut self, pos: ChunkPos, session: SessionId) {
        if let Some(list) = self.waiters.get_mut(&pos) {
            list.retain(|id| *id != session);
            if list.is_empty() {
                self.waiters.remove(&pos);
            }
        }
    }

    pub(super) fn forget_chunks(&mut self, s: &Session) {
        let Some(view) = s.view.as_ref() else {
            return;
        };
        for pos in view.waiting.keys() {
            self.unwait(*pos, view.session);
        }
        self.source.release(requester(view.session));
    }

    pub(super) fn refresh(
        &mut self,
        view: &mut View,
        pending: &mut Vec<Vec<u8>>,
        previous: Option<ChunkPos>,
    ) {
        refresh_view(view, pending);
        let center = view.center;
        let radius = i64::from(view.radius);
        let gone: Vec<(ChunkPos, lesslands_world::Ticket)> = view
            .waiting
            .iter()
            .filter(|(pos, _)| !within(**pos, center, radius))
            .map(|(pos, ticket)| (*pos, *ticket))
            .collect();
        for (pos, ticket) in gone {
            view.waiting.remove(&pos);
            self.source.cancel(ticket);
            self.unwait(pos, view.session);
        }
        view.arrived.retain(|p| within(*p, center, radius));
        let heading = previous.map(|old| {
            (
                (i64::from(center.x) - i64::from(old.x)) as f32,
                (i64::from(center.z) - i64::from(old.z)) as f32,
            )
        });
        self.source
            .update_interest(requester(view.session), center, heading);
    }

    pub(super) fn drain_world(&mut self) {
        let mut ready = std::mem::take(&mut self.ready);
        self.source
            .drain_ready(self.region.id(), MAX_INSERTS_PER_TICK, &mut ready);
        for item in ready.drain(..) {
            let pos = item.pos();
            let outcome = match item {
                ChunkReady::Loaded(chunk) | ChunkReady::Generated(chunk) => {
                    match self.region.adopt(chunk) {
                        Ok(_) => {
                            self.loaded.insert(pos);
                            self.load_block_entities(pos);
                            Arrival::Inserted
                        }
                        Err(e) => {
                            if !self.region_full {
                                crate::warn!("cannot load chunk {} {}: {e}", pos.x, pos.z);
                            }
                            self.region_full |= matches!(e, RegionError::Full { .. });
                            Arrival::Retry
                        }
                    }
                }
                ChunkReady::Refused(_, reason) => {
                    if self.refused.is_multiple_of(REFUSAL_LOG_EVERY) {
                        crate::info!(
                            "chunk {} {} refused: {reason} ({} refused so far)",
                            pos.x,
                            pos.z,
                            self.refused + 1
                        );
                    }
                    self.refused = self.refused.saturating_add(1);
                    Arrival::Refused
                }
            };
            for id in self.waiters.remove(&pos).unwrap_or_default() {
                let Some(view) = self.sessions.get_mut(&id).and_then(|s| s.view.as_mut()) else {
                    continue;
                };
                if view.waiting.remove(&pos).is_none() {
                    continue;
                }
                match outcome {
                    Arrival::Inserted => view.arrived.push(pos),
                    Arrival::Retry => view.queue.push_front(pos),
                    Arrival::Refused => view.spawn.retain(|p| *p != pos),
                }
            }
        }
        self.ready = ready;
    }

    pub(super) fn stream_chunks(&mut self, s: &mut Session, budget: usize) -> Result<(), End> {
        let Some(view) = s.view.as_mut() else {
            return Ok(());
        };
        let encoding = ChunkEncoding {
            ids: self.setup.ids,
            mode: ChunkMode::Full,
        };
        let center = view.center;
        let radius = i64::from(view.radius);
        let mut sent = 0;
        let mut requested = 0;
        if !view.arrived.is_empty() {
            let mut arrived = std::mem::take(&mut view.arrived);
            arrived.sort_by_key(|p| (distance2(*p, center), p.x, p.z));
            for pos in arrived {
                if !within(pos, center, radius) || view.sent.contains(&pos) {
                    continue;
                }
                if sent >= budget {
                    view.arrived.push(pos);
                    continue;
                }
                let Some(chunk) = self.region.chunk(pos) else {
                    view.queue.push_front(pos);
                    continue;
                };
                let extra = chunk_entities(&self.region, &self.states, pos);
                send(&mut s.pending, chunk, &self.states, encoding, pos, extra)?;
                view.sent.insert(pos);
                sent += 1;
            }
        }
        while sent < budget {
            let Some(&pos) = view.queue.front() else {
                break;
            };
            if !within(pos, center, radius)
                || view.sent.contains(&pos)
                || view.waiting.contains_key(&pos)
            {
                view.queue.pop_front();
                continue;
            }
            match self.region.restore(pos) {
                Ok(Some(_)) => {
                    self.loaded.insert(pos);
                    let extra = chunk_entities(&self.region, &self.states, pos);
                    if let Some(chunk) = self.region.chunk(pos) {
                        send(&mut s.pending, chunk, &self.states, encoding, pos, extra)?;
                    }
                    view.sent.insert(pos);
                    view.queue.pop_front();
                    sent += 1;
                }
                Ok(None) => {
                    if self.region_full || requested >= MAX_REQUESTS_PER_TICK {
                        break;
                    }
                    requested += 1;
                    let request = ChunkRequest {
                        pos,
                        requester: requester(view.session),
                        region: self.region.id(),
                    };
                    let Ok(ticket) = self.source.request(request) else {
                        break;
                    };
                    view.waiting.insert(pos, ticket);
                    self.waiters.entry(pos).or_default().push(view.session);
                    view.queue.pop_front();
                }
                Err(e) => {
                    if !self.region_full {
                        self.region_full = true;
                        crate::warn!("cannot load chunk {} {}: {e}", pos.x, pos.z);
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    pub(super) fn finish_spawn(&self, s: &mut Session) {
        if s.stage != Stage::Spawning {
            return;
        }
        let Some(view) = s.view.as_mut() else {
            return;
        };
        let (center, radius) = (view.center, i64::from(view.radius));
        let sent = &view.sent;
        view.spawn
            .retain(|p| !sent.contains(p) && within(*p, center, radius));
        if view.spawn.is_empty() || self.region_full {
            push(
                &mut s.pending,
                PlayStatus {
                    status: PlayStatusKind::PlayerSpawn,
                },
            );
            s.stage = Stage::Initialise;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrival {
    Inserted,
    Retry,
    Refused,
}

fn send(
    pending: &mut Vec<Vec<u8>>,
    chunk: &lesslands_world::Chunk,
    states: &lesslands_world::BlockStates,
    encoding: ChunkEncoding,
    pos: ChunkPos,
    extra: Vec<u8>,
) -> Result<(), End> {
    match chunk_encode::level_chunk(chunk, states, encoding) {
        Ok(mut packet) => {
            packet.raw_payload.extend(extra);
            push(pending, packet);
            Ok(())
        }
        Err(e) => {
            crate::error!("cannot encode chunk {} {}: {e}", pos.x, pos.z);
            Err(End::Disconnect(DisconnectReason::UNKNOWN, "Server error"))
        }
    }
}
