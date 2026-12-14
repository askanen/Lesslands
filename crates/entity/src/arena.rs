#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Handle {
    slot: u32,
    generation: u32,
}

impl Handle {
    pub const fn slot(self) -> u32 {
        self.slot
    }

    pub const fn generation(self) -> u32 {
        self.generation
    }
}

#[derive(Debug, Clone)]
struct Slot<T> {
    generation: u32,
    value: Option<T>,
}

#[derive(Debug, Clone)]
pub struct Arena<T> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    len: usize,
    max: usize,
}

impl<T> Arena<T> {
    pub fn with_max(max: usize) -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            len: 0,
            max,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn max(&self) -> usize {
        self.max
    }

    pub fn insert(&mut self, value: T) -> Result<Handle, T> {
        if self.len >= self.max {
            return Err(value);
        }
        if let Some(slot) = self.free.pop() {
            if let Some(s) = self.slots.get_mut(slot as usize) {
                s.value = Some(value);
                self.len += 1;
                return Ok(Handle {
                    slot,
                    generation: s.generation,
                });
            }
            return Err(value);
        }
        let Ok(slot) = u32::try_from(self.slots.len()) else {
            return Err(value);
        };
        self.slots.push(Slot {
            generation: 0,
            value: Some(value),
        });
        self.len += 1;
        Ok(Handle {
            slot,
            generation: 0,
        })
    }

    pub fn remove(&mut self, h: Handle) -> Option<T> {
        let s = self.slots.get_mut(h.slot as usize)?;
        if s.generation != h.generation {
            return None;
        }
        let value = s.value.take()?;
        if let Some(next) = s.generation.checked_add(1) {
            s.generation = next;
            self.free.push(h.slot);
        }
        self.len -= 1;
        Some(value)
    }

    pub fn get(&self, h: Handle) -> Option<&T> {
        let s = self.slots.get(h.slot as usize)?;
        if s.generation == h.generation {
            s.value.as_ref()
        } else {
            None
        }
    }

    pub fn get_mut(&mut self, h: Handle) -> Option<&mut T> {
        let s = self.slots.get_mut(h.slot as usize)?;
        if s.generation == h.generation {
            s.value.as_mut()
        } else {
            None
        }
    }

    pub fn contains(&self, h: Handle) -> bool {
        self.get(h).is_some()
    }

    pub fn iter(&self) -> impl Iterator<Item = (Handle, &T)> {
        self.slots.iter().enumerate().filter_map(|(i, s)| {
            let slot = u32::try_from(i).ok()?;
            s.value.as_ref().map(|v| {
                (
                    Handle {
                        slot,
                        generation: s.generation,
                    },
                    v,
                )
            })
        })
    }

    pub fn handles(&self) -> Vec<Handle> {
        self.iter().map(|(h, _)| h).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_handles_never_resolve() {
        let mut a = Arena::with_max(4);
        let h1 = a.insert(1).unwrap_or_else(|_| unreachable!());
        assert_eq!(a.remove(h1), Some(1));
        let h2 = a.insert(2).unwrap_or_else(|_| unreachable!());
        assert_eq!(h1.slot(), h2.slot());
        assert_ne!(h1, h2);
        assert_eq!(a.get(h1), None);
        assert_eq!(a.remove(h1), None);
        assert_eq!(a.get(h2), Some(&2));
        assert_eq!(a.len(), 1);
    }

    #[test]
    fn the_bound_holds() {
        let mut a = Arena::with_max(2);
        assert!(a.insert(1).is_ok());
        assert!(a.insert(2).is_ok());
        assert_eq!(a.insert(3), Err(3));
        assert_eq!(a.len(), 2);
    }

    #[test]
    fn iteration_follows_slot_order() {
        let mut a = Arena::with_max(8);
        let hs: Vec<Handle> = (0..5).filter_map(|i| a.insert(i).ok()).collect();
        if let Some(&h) = hs.get(1) {
            a.remove(h);
        }
        let _ = a.insert(9);
        let values: Vec<i32> = a.iter().map(|(_, v)| *v).collect();
        assert_eq!(values, [0, 9, 2, 3, 4]);
    }

    #[test]
    fn exhausted_generations_retire_the_slot() {
        let mut a: Arena<u8> = Arena::with_max(2);
        let h = a.insert(1).unwrap_or_else(|_| unreachable!());
        if let Some(s) = a.slots.get_mut(h.slot as usize) {
            s.generation = u32::MAX;
        }
        let h = Handle {
            slot: h.slot,
            generation: u32::MAX,
        };
        assert_eq!(a.remove(h), Some(1));
        assert!(a.free.is_empty());
        let next = a.insert(2).unwrap_or_else(|_| unreachable!());
        assert_ne!(next.slot(), h.slot());
    }
}
