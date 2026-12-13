use super::constants::REWIND_TICKS;
use super::physics::Body;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Snapshot {
    pub tick: u64,
    pub server_tick: u64,
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RewindHistory {
    entries: [Snapshot; REWIND_TICKS],
    next: usize,
    len: usize,
}

impl Default for RewindHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl RewindHistory {
    pub fn new() -> Self {
        Self {
            entries: [Snapshot::default(); REWIND_TICKS],
            next: 0,
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn push(&mut self, snapshot: Snapshot) {
        if let Some(slot) = self.entries.get_mut(self.next) {
            *slot = snapshot;
        }
        self.next = (self.next + 1) % REWIND_TICKS;
        self.len = (self.len + 1).min(REWIND_TICKS);
    }

    fn slot(&self, age: usize) -> Option<&Snapshot> {
        if age >= self.len {
            return None;
        }
        self.entries
            .get((self.next + REWIND_TICKS - 1 - age) % REWIND_TICKS)
    }

    pub fn latest(&self) -> Option<&Snapshot> {
        self.slot(0)
    }

    pub fn oldest(&self) -> Option<&Snapshot> {
        self.len.checked_sub(1).and_then(|age| self.slot(age))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Snapshot> {
        (0..self.len).filter_map(|age| self.slot(age))
    }

    pub fn get(&self, tick: u64) -> Option<&Snapshot> {
        self.iter().find(|s| s.tick == tick)
    }

    pub fn truncate_after(&mut self, tick: u64) -> Option<Snapshot> {
        let age = self.iter().position(|s| s.tick == tick)?;
        let kept = *self.slot(age)?;
        self.next = (self.next + REWIND_TICKS - age) % REWIND_TICKS;
        self.len -= age;
        Some(kept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(tick: u64) -> Snapshot {
        Snapshot {
            tick,
            server_tick: tick * 2,
            body: Body::default(),
        }
    }

    #[test]
    fn keeps_the_last_forty_ticks() {
        let mut h = RewindHistory::new();
        assert!(h.is_empty());
        assert_eq!(h.latest(), None);
        for tick in 1..=100 {
            h.push(snap(tick));
        }
        assert_eq!(h.len(), REWIND_TICKS);
        assert_eq!(h.latest().map(|s| s.tick), Some(100));
        assert_eq!(h.oldest().map(|s| s.tick), Some(61));
        assert!(h.get(60).is_none());
        assert_eq!(h.get(75).map(|s| s.server_tick), Some(150));
        let ticks: Vec<u64> = h.iter().map(|s| s.tick).collect();
        assert_eq!(ticks, (61..=100).rev().collect::<Vec<_>>());
    }

    #[test]
    fn truncate_drops_newer_entries() {
        let mut h = RewindHistory::new();
        for tick in 1..=50 {
            h.push(snap(tick));
        }
        assert_eq!(h.truncate_after(45).map(|s| s.tick), Some(45));
        assert_eq!(h.latest().map(|s| s.tick), Some(45));
        assert_eq!(h.len(), 35);
        assert_eq!(h.truncate_after(1), None);
        h.push(snap(46));
        assert_eq!(h.latest().map(|s| s.tick), Some(46));
        assert_eq!(h.get(44).map(|s| s.tick), Some(44));
        h.clear();
        assert_eq!(h.truncate_after(46), None);
    }
}
