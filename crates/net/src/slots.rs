use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use std::time::Instant;

use crate::nethernet::limits::AddressKey;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotLimits {
    pub total: usize,
    pub per_address: usize,
    pub per_prefix48: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SlotId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Prefix48([u8; 6]);

impl Prefix48 {
    fn of(ip: IpAddr) -> Option<Self> {
        match ip.to_canonical() {
            IpAddr::V4(_) => None,
            IpAddr::V6(v6) => {
                let mut prefix = [0u8; 6];
                prefix
                    .iter_mut()
                    .zip(v6.octets())
                    .for_each(|(dst, src)| *dst = src);
                Some(Self(prefix))
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Owner {
    key: AddressKey,
    prefix: Option<Prefix48>,
}

impl Owner {
    fn of(ip: IpAddr) -> Self {
        let ip = ip.to_canonical();
        Self {
            key: AddressKey::from(ip),
            prefix: Prefix48::of(ip),
        }
    }
}

#[derive(Debug)]
struct Entry<H> {
    owner: Option<Owner>,
    opened: Instant,
    reading: bool,
    handle: Option<H>,
}

#[derive(Debug)]
pub struct Admitted<H> {
    pub id: SlotId,
    pub evicted: Option<H>,
}

#[derive(Debug)]
pub struct Slots<H> {
    limits: SlotLimits,
    next: u64,
    entries: HashMap<SlotId, Entry<H>>,
    reading: BTreeSet<(Instant, SlotId)>,
    per_address: HashMap<AddressKey, usize>,
    per_prefix: HashMap<Prefix48, usize>,
}

impl<H> Slots<H> {
    pub fn new(limits: SlotLimits) -> Self {
        Self {
            limits,
            next: 0,
            entries: HashMap::new(),
            reading: BTreeSet::new(),
            per_address: HashMap::new(),
            per_prefix: HashMap::new(),
        }
    }

    pub fn admit(&mut self, address: Option<IpAddr>, now: Instant) -> Option<Admitted<H>> {
        let owner = address.map(Owner::of);
        if self.limits.total == 0 || owner.is_some_and(|o| !self.has_room(o)) {
            return None;
        }
        let evicted = if self.entries.len() >= self.limits.total {
            let (_, oldest) = self.reading.first().copied()?;
            Some(self.release(oldest))
        } else {
            None
        };
        let id = SlotId(self.next);
        self.next = self.next.wrapping_add(1);
        if let Some(owner) = owner {
            self.count(owner);
        }
        self.reading.insert((now, id));
        self.entries.insert(
            id,
            Entry {
                owner,
                opened: now,
                reading: true,
                handle: None,
            },
        );
        Some(Admitted {
            id,
            evicted: evicted.flatten(),
        })
    }

    pub fn set_handle(&mut self, id: SlotId, handle: H) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.handle = Some(handle);
        }
    }

    pub fn assign(&mut self, id: SlotId, address: IpAddr) -> bool {
        let owner = Owner::of(address);
        let Some(entry) = self.entries.get(&id) else {
            return false;
        };
        if entry.owner.is_some() {
            return true;
        }
        if !self.has_room(owner) {
            return false;
        }
        self.count(owner);
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.owner = Some(owner);
        }
        true
    }

    pub fn headers_read(&mut self, id: SlotId) {
        if let Some(entry) = self.entries.get_mut(&id)
            && entry.reading
        {
            entry.reading = false;
            self.reading.remove(&(entry.opened, id));
        }
    }

    pub fn release(&mut self, id: SlotId) -> Option<H> {
        let entry = self.entries.remove(&id)?;
        if entry.reading {
            self.reading.remove(&(entry.opened, id));
        }
        if let Some(owner) = entry.owner {
            uncount(&mut self.per_address, owner.key);
            if let Some(prefix) = owner.prefix {
                uncount(&mut self.per_prefix, prefix);
            }
        }
        entry.handle
    }

    fn has_room(&self, owner: Owner) -> bool {
        let address = self.per_address.get(&owner.key).copied().unwrap_or(0);
        let prefix = owner
            .prefix
            .and_then(|p| self.per_prefix.get(&p).copied())
            .unwrap_or(0);
        address < self.limits.per_address
            && (owner.prefix.is_none() || prefix < self.limits.per_prefix48)
    }

    fn count(&mut self, owner: Owner) {
        let n = self.per_address.entry(owner.key).or_insert(0);
        *n = n.saturating_add(1);
        if let Some(prefix) = owner.prefix {
            let n = self.per_prefix.entry(prefix).or_insert(0);
            *n = n.saturating_add(1);
        }
    }
}

fn uncount<K: std::hash::Hash + Eq>(table: &mut HashMap<K, usize>, key: K) {
    if let Some(n) = table.get_mut(&key) {
        *n = n.saturating_sub(1);
        if *n == 0 {
            table.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};
    use std::time::Duration;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn v4(a: u8, b: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(198, 51, a, b))
    }

    fn v6(prefix48: u16, net64: u16, host: u16) -> IpAddr {
        IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, prefix48, net64, 0, 0, 0, host))
    }

    fn limits(total: usize) -> SlotLimits {
        SlotLimits {
            total,
            per_address: 4,
            per_prefix48: 16,
        }
    }

    #[test]
    fn per_address_and_per_prefix_caps() -> TestResult {
        let now = Instant::now();
        let mut slots: Slots<u32> = Slots::new(limits(1000));
        for _ in 0..4 {
            assert!(slots.admit(Some(v4(0, 1)), now).is_some());
        }
        assert!(slots.admit(Some(v4(0, 1)), now).is_none());
        assert!(
            slots
                .admit(Some("::ffff:198.51.0.1".parse()?), now)
                .is_none()
        );
        assert!(slots.admit(Some(v4(0, 2)), now).is_some());
        for net in 0..4 {
            for host in 0..4 {
                assert!(slots.admit(Some(v6(7, net, host)), now).is_some());
            }
        }
        assert!(slots.admit(Some(v6(7, 9, 0)), now).is_none());
        assert!(slots.admit(Some(v6(8, 0, 0)), now).is_some());
        assert_eq!(slots.entries.len(), 22);
        Ok(())
    }

    #[test]
    fn full_table_evicts_the_oldest_reader() -> TestResult {
        let t0 = Instant::now();
        let mut slots: Slots<u32> = Slots::new(limits(3));
        let mut ids = Vec::new();
        for b in [1u8, 2, 3] {
            let at = t0 + Duration::from_millis(u64::from(b));
            let admitted = slots.admit(Some(v4(1, b)), at).ok_or("refused")?;
            slots.set_handle(admitted.id, u32::from(b));
            ids.push(admitted.id);
        }
        let [first, _, third] = ids.as_slice() else {
            return Err("three slots expected".into());
        };
        slots.headers_read(*first);
        let admitted = slots
            .admit(Some(v4(1, 9)), t0 + Duration::from_millis(10))
            .ok_or("refused while a reader could be evicted")?;
        assert_eq!(admitted.evicted, Some(2));
        assert_eq!(slots.entries.len(), 3);
        slots.headers_read(admitted.id);
        slots.headers_read(*third);
        assert!(
            slots
                .admit(Some(v4(1, 10)), t0 + Duration::from_millis(11))
                .is_none()
        );
        assert_eq!(slots.release(*first), Some(1));
        assert_eq!(slots.release(*first), None);
        assert!(
            slots
                .admit(Some(v4(1, 10)), t0 + Duration::from_millis(12))
                .is_some()
        );
        Ok(())
    }

    #[test]
    fn released_slots_free_their_address() -> TestResult {
        let now = Instant::now();
        let mut slots: Slots<()> = Slots::new(SlotLimits {
            total: 10,
            per_address: 1,
            per_prefix48: 1,
        });
        let a = slots.admit(Some(v6(1, 1, 1)), now).ok_or("refused")?;
        assert!(slots.admit(Some(v6(1, 2, 1)), now).is_none());
        slots.release(a.id);
        assert!(slots.admit(Some(v6(1, 2, 1)), now).is_some());
        assert_eq!((slots.per_address.len(), slots.per_prefix.len()), (1, 1));
        Ok(())
    }

    #[test]
    fn proxied_slots_are_assigned_once_the_client_is_known() -> TestResult {
        let now = Instant::now();
        let mut slots: Slots<()> = Slots::new(SlotLimits {
            total: 10,
            per_address: 1,
            per_prefix48: 4,
        });
        let first = slots.admit(None, now).ok_or("refused")?.id;
        let second = slots.admit(None, now).ok_or("refused")?.id;
        assert!(slots.assign(first, v4(2, 2)));
        assert!(slots.assign(first, v4(2, 2)));
        assert!(!slots.assign(second, v4(2, 2)));
        slots.release(first);
        assert!(slots.assign(second, v4(2, 2)));
        assert_eq!(slots.per_address.len(), 1);
        Ok(())
    }

    #[test]
    fn zero_total_refuses_everything() {
        let mut slots: Slots<()> = Slots::new(limits(0));
        assert!(slots.admit(Some(v4(0, 1)), Instant::now()).is_none());
        assert!(slots.entries.is_empty());
    }
}
