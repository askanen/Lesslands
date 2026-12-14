#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RuntimeId(u64);

impl RuntimeId {
    pub const fn get(self) -> u64 {
        self.0
    }

    pub const fn unique(self) -> i64 {
        self.0 as i64
    }

    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeIds {
    next: u64,
}

impl Default for RuntimeIds {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeIds {
    pub const FIRST: u64 = 1;
    pub const LAST: u64 = i64::MAX as u64;

    pub const fn new() -> Self {
        Self { next: Self::FIRST }
    }

    pub fn allocate(&mut self) -> Option<RuntimeId> {
        if self.next > Self::LAST {
            return None;
        }
        let id = RuntimeId(self.next);
        self.next += 1;
        Some(id)
    }

    pub const fn allocated(&self) -> u64 {
        self.next - Self::FIRST
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_positive_as_unique_ids() {
        let mut ids = RuntimeIds::new();
        let a = ids.allocate();
        let b = ids.allocate();
        assert_ne!(a, b);
        assert_eq!(a.map(RuntimeId::unique), Some(1));
        assert_eq!(b.map(RuntimeId::get), Some(2));
        assert_eq!(ids.allocated(), 2);
    }

    #[test]
    fn the_allocator_stops_before_negative_unique_ids() {
        let mut ids = RuntimeIds {
            next: RuntimeIds::LAST,
        };
        assert_eq!(ids.allocate().map(RuntimeId::unique), Some(i64::MAX));
        assert_eq!(ids.allocate(), None);
        assert_eq!(ids.allocate(), None);
    }
}
