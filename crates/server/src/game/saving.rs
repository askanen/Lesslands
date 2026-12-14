use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use lesslands_net::session::SessionId;
use lesslands_storage::{PlayerLoad, Saver};
use lesslands_types::ChunkPos;

use super::Game;

pub const SAVES_PER_TICK: usize = 64;
pub const SAVE_BUDGET: Duration = Duration::from_millis(2);
pub const MAX_BACKLOG: usize = 4096;

pub struct Persistence {
    saver: Saver,
    interval: Option<Duration>,
    next_autosave: Option<Instant>,
    round: VecDeque<ChunkPos>,
    announce: bool,
    awaited: Option<(u64, bool)>,
    loads: HashMap<u64, SessionId>,
}

impl Persistence {
    fn new(saver: Saver, interval: Option<Duration>, now: Instant) -> Self {
        Self {
            saver,
            interval,
            next_autosave: interval.map(|i| now + i),
            round: VecDeque::new(),
            announce: false,
            awaited: None,
            loads: HashMap::new(),
        }
    }

    pub(super) fn saver(&self) -> &Saver {
        &self.saver
    }

    pub(super) fn load(&mut self, xuid: u64, session: SessionId) -> Option<u64> {
        let ticket = self.saver.load_player(xuid)?;
        self.loads.insert(ticket, session);
        Some(ticket)
    }

    pub(super) fn forget(&mut self, ticket: u64) {
        self.loads.remove(&ticket);
    }

    pub(super) fn answered(&mut self) -> Vec<(SessionId, PlayerLoad)> {
        self.saver
            .player_loads()
            .into_iter()
            .filter_map(|load| Some((self.loads.remove(&load.ticket)?, load)))
            .collect()
    }

    fn reports(&mut self) {
        for report in self.saver.reports() {
            let announced = matches!(self.awaited, Some((round, true)) if round <= report.round);
            if self.awaited.is_some_and(|(round, _)| round <= report.round) {
                self.awaited = None;
            }
            if report.unsaved > 0 || report.unsaved_players > 0 {
                crate::error!(
                    "{} chunk(s) and {} player file(s) could not be saved yet; the server keeps retrying",
                    report.unsaved,
                    report.unsaved_players
                );
            } else if announced {
                crate::info!(
                    "saved the world ({} chunk(s) and {} player file(s) written in {} ms)",
                    report.saved,
                    report.players,
                    report.elapsed.as_millis()
                );
            }
        }
    }
}

impl Game {
    pub fn attach_storage(&mut self, saver: Saver, autosave: Option<Duration>, now: Instant) {
        self.persistence = Some(Persistence::new(saver, autosave, now));
    }

    pub fn dirty_chunks(&self) -> usize {
        self.region.dirty_count()
    }

    pub fn save_all(&mut self) {
        let dirty = self.region.dirty_chunks();
        let players = self.save_players();
        let Some(p) = self.persistence.as_mut() else {
            crate::info!("this server has no world storage");
            return;
        };
        crate::info!(
            "saving {} edited chunk(s) and {players} player(s)",
            dirty.len()
        );
        if dirty.is_empty() && p.round.is_empty() {
            let round = p.saver.flush();
            p.awaited = Some((round, true));
            return;
        }
        p.round.extend(dirty);
        p.announce = true;
    }

    pub fn save_everything(&mut self) -> usize {
        self.save_players();
        let Some(p) = self.persistence.as_mut() else {
            return 0;
        };
        p.round.clear();
        let mut saved = 0;
        for pos in self.region.dirty_chunks() {
            if let Some(chunk) = self.region.clean(pos)
                && p.saver.save(chunk.clone())
            {
                saved += 1;
            }
        }
        let round = p.saver.flush();
        p.awaited = Some((round, false));
        saved
    }

    pub(super) fn tick_storage(&mut self, now: Instant) {
        let Some(p) = self.persistence.as_mut() else {
            return;
        };
        p.reports();
        let autosave = p.round.is_empty() && p.next_autosave.is_some_and(|at| now >= at);
        if autosave {
            p.round.extend(self.region.dirty_chunks());
            p.next_autosave = p.interval.map(|i| now + i);
            self.save_players();
        }
        let Some(p) = self.persistence.as_mut() else {
            return;
        };
        if p.round.is_empty() {
            return;
        }
        let start = Instant::now();
        let mut done = 0;
        while done < SAVES_PER_TICK && p.saver.backlog() < MAX_BACKLOG {
            let Some(pos) = p.round.pop_front() else {
                break;
            };
            if let Some(chunk) = self.region.clean(pos) {
                if !p.saver.save(chunk.clone()) {
                    self.region.mark_dirty(pos);
                }
                done += 1;
                if done % 8 == 0 && start.elapsed() >= SAVE_BUDGET {
                    break;
                }
            }
        }
        if p.round.is_empty() {
            let round = p.saver.flush();
            let announce = std::mem::take(&mut p.announce) || p.awaited.is_some_and(|(_, a)| a);
            p.awaited = Some((round, announce));
        }
    }

    pub(super) fn release_chunk(&mut self, pos: ChunkPos) -> bool {
        let Some(p) = self.persistence.as_ref() else {
            self.region.evict(pos);
            return true;
        };
        if !self.region.is_dirty(pos) {
            self.region.unload(pos);
            return true;
        }
        if p.saver.backlog() >= MAX_BACKLOG {
            return false;
        }
        if let Some(chunk) = self.region.unload(pos)
            && !p.saver.save(chunk)
        {
            crate::error!(
                "chunk {} {}: unloaded before it could be saved",
                pos.x,
                pos.z
            );
        }
        true
    }
}
