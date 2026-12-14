use std::collections::VecDeque;
use std::time::{Duration, Instant};

use lesslands_storage::Saver;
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
        }
    }

    fn reports(&mut self) {
        for report in self.saver.reports() {
            let announced = matches!(self.awaited, Some((round, true)) if round <= report.round);
            if self.awaited.is_some_and(|(round, _)| round <= report.round) {
                self.awaited = None;
            }
            if report.unsaved > 0 {
                crate::error!(
                    "{} chunk(s) could not be saved yet; the server keeps retrying",
                    report.unsaved
                );
            } else if announced {
                crate::info!(
                    "saved the world ({} chunk(s) written in {} ms)",
                    report.saved,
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
        let Some(p) = self.persistence.as_mut() else {
            crate::info!("this server has no world storage");
            return;
        };
        crate::info!("saving {} edited chunk(s)", dirty.len());
        p.round.extend(dirty);
        p.announce = true;
    }

    pub fn save_everything(&mut self) -> usize {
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
        if p.round.is_empty()
            && let Some(at) = p.next_autosave
            && now >= at
        {
            p.round.extend(self.region.dirty_chunks());
            p.next_autosave = p.interval.map(|i| now + i);
        }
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
