use std::collections::HashMap;

use lesslands_types::ChunkPos;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    Item,
    Xp,
}

impl Class {
    pub const ALL: [Self; 2] = [Self::Item, Self::Xp];
    pub const COUNT: usize = Self::ALL.len();

    pub const fn index(self) -> usize {
        match self {
            Self::Item => 0,
            Self::Xp => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassCaps {
    pub soft: u16,
    pub hard: u16,
}

impl ClassCaps {
    pub const MAX: u16 = 4096;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    pub item: ClassCaps,
    pub xp: ClassCaps,
    pub neighbourhood_factor: u16,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            item: ClassCaps {
                soft: 64,
                hard: 128,
            },
            xp: ClassCaps { soft: 32, hard: 64 },
            neighbourhood_factor: 3,
        }
    }
}

impl Caps {
    pub const fn of(&self, class: Class) -> ClassCaps {
        match class {
            Class::Item => self.item,
            Class::Xp => self.xp,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        for class in Class::ALL {
            let c = self.of(class);
            if c.hard == 0 || c.hard > ClassCaps::MAX {
                return Err("hard cap must be between 1 and 4096");
            }
            if c.soft > c.hard {
                return Err("soft cap must not exceed the hard cap");
            }
        }
        if !(1..=9).contains(&self.neighbourhood_factor) {
            return Err("neighbourhood factor must be between 1 and 9");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Natural,
    BlockDrop,
    PlayerDrop,
    Moved,
}

impl Source {
    pub const fn automatic(self) -> bool {
        matches!(self, Self::Natural)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refused {
    ChunkFull,
    NeighbourhoodFull,
    NoId,
    Full,
}

#[derive(Debug, Clone)]
pub struct EntityGate {
    caps: Caps,
    counts: HashMap<ChunkPos, [u16; Class::COUNT]>,
}

fn square(center: ChunkPos) -> impl Iterator<Item = ChunkPos> {
    (-1..=1).flat_map(move |dx: i32| {
        (-1..=1)
            .map(move |dz: i32| ChunkPos::new(center.x.wrapping_add(dx), center.z.wrapping_add(dz)))
    })
}

fn within_square(center: ChunkPos, other: ChunkPos) -> bool {
    center.x.wrapping_sub(other.x).unsigned_abs() <= 1
        && center.z.wrapping_sub(other.z).unsigned_abs() <= 1
}

impl EntityGate {
    pub fn new(caps: Caps) -> Self {
        Self {
            caps,
            counts: HashMap::new(),
        }
    }

    pub const fn caps(&self) -> &Caps {
        &self.caps
    }

    pub fn count(&self, chunk: ChunkPos, class: Class) -> u16 {
        self.counts
            .get(&chunk)
            .and_then(|c| c.get(class.index()).copied())
            .unwrap_or(0)
    }

    pub fn neighbourhood(&self, chunk: ChunkPos, class: Class) -> u32 {
        square(chunk).map(|c| u32::from(self.count(c, class))).sum()
    }

    pub fn limit(&self, class: Class, source: Source) -> u16 {
        let caps = self.caps.of(class);
        if source.automatic() {
            caps.soft
        } else {
            caps.hard
        }
    }

    pub fn admit(&self, chunk: ChunkPos, class: Class, source: Source) -> Result<(), Refused> {
        self.check(chunk, class, source, 0)
    }

    pub fn admit_move(&self, from: ChunkPos, to: ChunkPos, class: Class) -> Result<(), Refused> {
        if from == to {
            return Ok(());
        }
        let leaving = u32::from(within_square(to, from));
        self.check(to, class, Source::Moved, leaving)
    }

    fn check(
        &self,
        chunk: ChunkPos,
        class: Class,
        source: Source,
        leaving: u32,
    ) -> Result<(), Refused> {
        let limit = self.limit(class, source);
        if self.count(chunk, class) >= limit {
            return Err(Refused::ChunkFull);
        }
        let around = u32::from(limit) * u32::from(self.caps.neighbourhood_factor);
        if self.neighbourhood(chunk, class).saturating_sub(leaving) >= around {
            return Err(Refused::NeighbourhoodFull);
        }
        Ok(())
    }

    pub(crate) fn add(&mut self, chunk: ChunkPos, class: Class) {
        let counts = self.counts.entry(chunk).or_insert([0; Class::COUNT]);
        if let Some(c) = counts.get_mut(class.index()) {
            *c = c.saturating_add(1);
        }
    }

    pub(crate) fn sub(&mut self, chunk: ChunkPos, class: Class) {
        let mut empty = false;
        if let Some(counts) = self.counts.get_mut(&chunk) {
            if let Some(c) = counts.get_mut(class.index()) {
                *c = c.saturating_sub(1);
            }
            empty = counts.iter().all(|&c| c == 0);
        }
        if empty {
            self.counts.remove(&chunk);
        }
    }

    pub fn tracked_chunks(&self) -> usize {
        self.counts.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> Caps {
        Caps {
            item: ClassCaps { soft: 2, hard: 3 },
            xp: ClassCaps { soft: 1, hard: 1 },
            neighbourhood_factor: 3,
        }
    }

    #[test]
    fn soft_cap_only_stops_automatic_sources() {
        let mut g = EntityGate::new(small());
        let c = ChunkPos::new(0, 0);
        g.add(c, Class::Item);
        g.add(c, Class::Item);
        assert_eq!(
            g.admit(c, Class::Item, Source::Natural),
            Err(Refused::ChunkFull)
        );
        assert_eq!(g.admit(c, Class::Item, Source::BlockDrop), Ok(()));
        g.add(c, Class::Item);
        assert_eq!(
            g.admit(c, Class::Item, Source::PlayerDrop),
            Err(Refused::ChunkFull)
        );
        assert_eq!(g.admit(c, Class::Xp, Source::BlockDrop), Ok(()));
    }

    #[test]
    fn the_square_around_the_target_is_capped() {
        let mut g = EntityGate::new(small());
        for x in -1..=1 {
            for _ in 0..3 {
                g.add(ChunkPos::new(x, 0), Class::Item);
            }
        }
        assert_eq!(g.neighbourhood(ChunkPos::new(0, 1), Class::Item), 9);
        assert_eq!(
            g.admit(ChunkPos::new(0, 1), Class::Item, Source::BlockDrop),
            Err(Refused::NeighbourhoodFull)
        );
        assert_eq!(
            g.admit(ChunkPos::new(0, 2), Class::Item, Source::BlockDrop),
            Ok(())
        );
        assert_eq!(
            g.admit_move(ChunkPos::new(1, 0), ChunkPos::new(0, 1), Class::Item),
            Ok(())
        );
        assert_eq!(
            g.admit_move(ChunkPos::new(0, 0), ChunkPos::new(0, 0), Class::Item),
            Ok(())
        );
    }

    #[test]
    fn counters_drop_empty_chunks() {
        let mut g = EntityGate::new(small());
        let c = ChunkPos::new(i32::MAX, i32::MIN);
        g.add(c, Class::Xp);
        assert_eq!(g.tracked_chunks(), 1);
        assert_eq!(g.neighbourhood(c, Class::Xp), 1);
        g.sub(c, Class::Xp);
        g.sub(c, Class::Xp);
        assert_eq!(g.tracked_chunks(), 0);
        assert_eq!(g.count(c, Class::Xp), 0);
    }

    #[test]
    fn caps_are_validated() {
        assert_eq!(Caps::default().validate(), Ok(()));
        let mut c = Caps::default();
        c.item.soft = 200;
        assert!(c.validate().is_err());
        let mut c = Caps::default();
        c.xp.hard = 0;
        assert!(c.validate().is_err());
        let c = Caps {
            neighbourhood_factor: 0,
            ..Caps::default()
        };
        assert!(c.validate().is_err());
    }
}
