use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};

use lesslands_types::ChunkPos;
use lesslands_world::{
    Chunk, ChunkReady, ChunkRequest, RefuseReason, RegionId, RequesterId, Ticket,
};

use crate::cache::Cache;
use crate::generator::GenerateError;
use crate::settings::{MAX_REQUESTERS, Settings};

pub const NO_INTEREST: u128 = u128::MAX >> 8;
pub const WEIGHT_SCALE: f64 = 1024.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Run(ChunkPos),
    Deliver {
        region: RegionId,
        ready: ChunkReady,
        tickets: Vec<Ticket>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Interest {
    center: ChunkPos,
    heading: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Queued { key: u128, version: u64 },
    Running,
}

#[derive(Debug)]
struct Task {
    region: RegionId,
    tickets: Vec<(Ticket, RequesterId)>,
    state: State,
}

type Entry = Reverse<(u128, ChunkPos, u64)>;

#[derive(Debug)]
pub struct Scheduler {
    radius_limit: i64,
    outbox: usize,
    max_running: usize,
    running: usize,
    version: u64,
    dirty: bool,
    tasks: HashMap<ChunkPos, Task>,
    tickets: HashMap<Ticket, (ChunkPos, RequesterId)>,
    owned: HashMap<RequesterId, HashSet<Ticket>>,
    interest: HashMap<RequesterId, Interest>,
    heaps: BTreeMap<RegionId, BinaryHeap<Entry>>,
    occupancy: BTreeMap<RegionId, usize>,
    cache: Cache,
}

fn heading(raw: Option<(f32, f32)>) -> Option<(f64, f64)> {
    let (x, z) = raw?;
    let (x, z) = (f64::from(x), f64::from(z));
    let len = (x * x + z * z).sqrt();
    (len.is_finite() && len > 1e-6).then(|| (x / len, z / len))
}

fn score(interest: Option<&Interest>, pos: ChunkPos) -> u128 {
    let Some(interest) = interest else {
        return NO_INTEREST;
    };
    let dx = i64::from(pos.x) - i64::from(interest.center.x);
    let dz = i64::from(pos.z) - i64::from(interest.center.z);
    let d2 = u128::from(dx.unsigned_abs()).pow(2) + u128::from(dz.unsigned_abs()).pow(2);
    let cos = match interest.heading {
        Some((hx, hz)) if d2 > 0 => {
            ((dx as f64 * hx + dz as f64 * hz) / (d2 as f64).sqrt()).clamp(-1.0, 1.0)
        }
        _ => 0.0,
    };
    let weight = ((2.0 - cos) * WEIGHT_SCALE) as u128;
    d2.saturating_mul(weight)
}

fn is_current(tasks: &HashMap<ChunkPos, Task>, entry: &Entry) -> bool {
    let Reverse((key, pos, version)) = *entry;
    tasks
        .get(&pos)
        .is_some_and(|t| t.state == State::Queued { key, version })
}

impl Scheduler {
    pub fn new(settings: &Settings) -> Self {
        let s = settings.sanitized();
        Self {
            radius_limit: i64::from(s.radius_limit),
            outbox: s.outbox,
            max_running: s.max_running(),
            running: 0,
            version: 0,
            dirty: false,
            tasks: HashMap::new(),
            tickets: HashMap::new(),
            owned: HashMap::new(),
            interest: HashMap::new(),
            heaps: BTreeMap::new(),
            occupancy: BTreeMap::new(),
            cache: Cache::new(s.cache_bytes),
        }
    }

    pub fn running(&self) -> usize {
        self.running
    }

    pub fn max_running(&self) -> usize {
        self.max_running
    }

    pub fn tasks(&self) -> usize {
        self.tasks.len()
    }

    pub fn queued(&self) -> usize {
        self.tasks
            .values()
            .filter(|t| matches!(t.state, State::Queued { .. }))
            .count()
    }

    pub fn tickets(&self) -> usize {
        self.tickets.len()
    }

    pub fn occupancy(&self, region: RegionId) -> usize {
        self.occupancy.get(&region).copied().unwrap_or(0)
    }

    pub fn outbox_capacity(&self) -> usize {
        self.outbox
    }

    pub fn cached(&self, pos: ChunkPos) -> bool {
        self.cache.contains(pos)
    }

    pub fn priority(&self, requester: RequesterId, pos: ChunkPos) -> u128 {
        score(self.interest.get(&requester), pos)
    }

    pub fn outside(&self, pos: ChunkPos) -> bool {
        i64::from(pos.x).abs() > self.radius_limit || i64::from(pos.z).abs() > self.radius_limit
    }

    fn next_version(&mut self) -> u64 {
        self.version = self.version.wrapping_add(1);
        self.version
    }

    fn task_key(&self, task: &Task, pos: ChunkPos) -> u128 {
        task.tickets
            .iter()
            .map(|(_, r)| score(self.interest.get(r), pos))
            .min()
            .unwrap_or(NO_INTEREST)
    }

    fn enqueue(&mut self, region: RegionId, pos: ChunkPos, key: u128, version: u64) {
        self.heaps
            .entry(region)
            .or_default()
            .push(Reverse((key, pos, version)));
    }

    pub fn request(&mut self, ticket: Ticket, req: ChunkRequest) {
        if self.tickets.contains_key(&ticket) {
            return;
        }
        let pos = req.pos;
        self.tickets.insert(ticket, (pos, req.requester));
        self.owned.entry(req.requester).or_default().insert(ticket);
        let key = score(self.interest.get(&req.requester), pos);
        let version = self.next_version();
        match self.tasks.get_mut(&pos) {
            Some(task) => {
                task.tickets.push((ticket, req.requester));
                if let State::Queued { key: old, .. } = task.state
                    && key < old
                {
                    task.state = State::Queued { key, version };
                    let region = task.region;
                    self.enqueue(region, pos, key, version);
                }
            }
            None => {
                self.tasks.insert(
                    pos,
                    Task {
                        region: req.region,
                        tickets: vec![(ticket, req.requester)],
                        state: State::Queued { key, version },
                    },
                );
                self.enqueue(req.region, pos, key, version);
            }
        }
    }

    pub fn cancel(&mut self, ticket: Ticket) {
        let Some((pos, requester)) = self.tickets.remove(&ticket) else {
            return;
        };
        if let Some(owned) = self.owned.get_mut(&requester) {
            owned.remove(&ticket);
            if owned.is_empty() {
                self.owned.remove(&requester);
            }
        }
        let Some(task) = self.tasks.get_mut(&pos) else {
            return;
        };
        task.tickets.retain(|(t, _)| *t != ticket);
        if task.tickets.is_empty() && matches!(task.state, State::Queued { .. }) {
            self.tasks.remove(&pos);
        }
    }

    pub fn release(&mut self, requester: RequesterId) {
        self.interest.remove(&requester);
        let Some(owned) = self.owned.remove(&requester) else {
            return;
        };
        for ticket in owned {
            self.cancel(ticket);
        }
    }

    pub fn interest(
        &mut self,
        requester: RequesterId,
        center: ChunkPos,
        raw_heading: Option<(f32, f32)>,
    ) {
        let next = Interest {
            center,
            heading: heading(raw_heading),
        };
        let room = self.interest.len() < MAX_REQUESTERS;
        match self.interest.get_mut(&requester) {
            Some(current) if *current == next => {}
            Some(current) => {
                *current = next;
                self.dirty = true;
            }
            None if room => {
                self.interest.insert(requester, next);
                self.dirty = true;
            }
            None => {}
        }
    }

    pub fn drained(&mut self, region: RegionId, n: usize) {
        if let Some(count) = self.occupancy.get_mut(&region) {
            *count = count.saturating_sub(n);
            if *count == 0 {
                self.occupancy.remove(&region);
            }
        }
    }

    fn occupy(&mut self, region: RegionId) {
        *self.occupancy.entry(region).or_default() += 1;
    }

    fn finish(&mut self, pos: ChunkPos) -> Option<(RegionId, Vec<Ticket>)> {
        let task = self.tasks.remove(&pos)?;
        let mut done = Vec::with_capacity(task.tickets.len());
        for (ticket, requester) in task.tickets {
            self.tickets.remove(&ticket);
            if let Some(owned) = self.owned.get_mut(&requester) {
                owned.remove(&ticket);
                if owned.is_empty() {
                    self.owned.remove(&requester);
                }
            }
            done.push(ticket);
        }
        Some((task.region, done))
    }

    pub fn done(&mut self, pos: ChunkPos, result: Result<Chunk, GenerateError>) -> Option<Action> {
        if self.tasks.get(&pos).map(|t| t.state) != Some(State::Running) {
            return None;
        }
        self.running = self.running.saturating_sub(1);
        let chunk = result.ok().filter(|c| c.pos() == pos);
        if let Some(c) = &chunk {
            self.cache.put(c.clone());
        }
        let (region, tickets) = self.finish(pos)?;
        if tickets.is_empty() {
            self.drained(region, 1);
            return None;
        }
        let ready = match chunk {
            Some(c) => ChunkReady::Generated(c),
            None => ChunkReady::Refused(pos, RefuseReason::Failed),
        };
        Some(Action::Deliver {
            region,
            ready,
            tickets,
        })
    }

    fn rebuild(&mut self) {
        self.heaps.clear();
        let positions: Vec<ChunkPos> = self
            .tasks
            .iter()
            .filter(|(_, t)| matches!(t.state, State::Queued { .. }))
            .map(|(p, _)| *p)
            .collect();
        for pos in positions {
            let version = self.next_version();
            let Some(task) = self.tasks.get(&pos) else {
                continue;
            };
            let key = self.task_key(task, pos);
            let region = task.region;
            if let Some(task) = self.tasks.get_mut(&pos) {
                task.state = State::Queued { key, version };
            }
            self.enqueue(region, pos, key, version);
        }
        self.dirty = false;
    }

    fn best(&mut self) -> Option<(RegionId, ChunkPos)> {
        let mut best: Option<(u128, ChunkPos, RegionId)> = None;
        let mut empty = Vec::new();
        for (region, heap) in &mut self.heaps {
            if self.occupancy.get(region).copied().unwrap_or(0) >= self.outbox {
                continue;
            }
            while let Some(top) = heap.peek() {
                if is_current(&self.tasks, top) {
                    break;
                }
                heap.pop();
            }
            match heap.peek() {
                Some(Reverse((key, pos, _))) => {
                    if best.is_none_or(|(k, p, _)| (*key, *pos) < (k, p)) {
                        best = Some((*key, *pos, *region));
                    }
                }
                None => empty.push(*region),
            }
        }
        for region in empty {
            self.heaps.remove(&region);
        }
        best.map(|(_, pos, region)| (region, pos))
    }

    pub fn pump(&mut self, out: &mut Vec<Action>) {
        if self.dirty {
            self.rebuild();
        }
        while let Some((region, pos)) = self.best() {
            let outside = self.outside(pos);
            let cached = !outside && self.cache.contains(pos);
            if !outside && !cached && self.running >= self.max_running {
                break;
            }
            if let Some(heap) = self.heaps.get_mut(&region) {
                heap.pop();
            }
            if outside || cached {
                let ready = if outside {
                    ChunkReady::Refused(pos, RefuseReason::OutsideLimit)
                } else {
                    self.cache.get(pos).map_or(
                        ChunkReady::Refused(pos, RefuseReason::Failed),
                        ChunkReady::Generated,
                    )
                };
                if let Some((region, tickets)) = self.finish(pos) {
                    self.occupy(region);
                    out.push(Action::Deliver {
                        region,
                        ready,
                        tickets,
                    });
                }
                continue;
            }
            if let Some(task) = self.tasks.get_mut(&pos) {
                task.state = State::Running;
                self.running += 1;
                self.occupy(region);
                out.push(Action::Run(pos));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{TestResult, chunk};

    const R: RegionId = RegionId(0);

    fn settings(threads: usize, outbox: usize) -> Settings {
        Settings {
            threads,
            outbox,
            cache_bytes: 1 << 20,
            radius_limit: 1000,
            ..Settings::default()
        }
    }

    fn req(x: i32, z: i32, requester: u64) -> ChunkRequest {
        ChunkRequest {
            pos: ChunkPos::new(x, z),
            requester: RequesterId(requester),
            region: R,
        }
    }

    fn pump(s: &mut Scheduler) -> Vec<Action> {
        let mut out = Vec::new();
        s.pump(&mut out);
        out
    }

    fn runs(actions: &[Action]) -> Vec<ChunkPos> {
        actions
            .iter()
            .filter_map(|a| match a {
                Action::Run(p) => Some(*p),
                Action::Deliver { .. } => None,
            })
            .collect()
    }

    fn complete(s: &mut Scheduler, pos: ChunkPos) -> Result<Option<Action>, &'static str> {
        Ok(s.done(pos, Ok(chunk(pos).ok_or("no flat generator")?)))
    }

    #[test]
    fn duplicate_requests_share_one_task() -> TestResult {
        let mut s = Scheduler::new(&settings(1, 16));
        s.interest(RequesterId(1), ChunkPos::new(0, 0), None);
        s.request(Ticket(1), req(3, 3, 1));
        s.request(Ticket(2), req(3, 3, 2));
        s.request(Ticket(2), req(9, 9, 2));
        assert_eq!(s.tasks(), 1);
        assert_eq!(runs(&pump(&mut s)), vec![ChunkPos::new(3, 3)]);
        assert!(pump(&mut s).is_empty());
        let pos = ChunkPos::new(3, 3);
        let Some(Action::Deliver { tickets, ready, .. }) = complete(&mut s, pos)? else {
            return Err("no delivery".into());
        };
        assert_eq!(tickets, vec![Ticket(1), Ticket(2)]);
        assert!(matches!(ready, ChunkReady::Generated(ref c) if c.pos() == pos));
        assert_eq!((s.tasks(), s.tickets(), s.running()), (0, 0, 0));
        assert_eq!(s.occupancy(R), 1);
        s.drained(R, 1);
        assert_eq!(s.occupancy(R), 0);
        Ok(())
    }

    #[test]
    fn cancelled_before_start_never_runs() {
        let mut s = Scheduler::new(&settings(1, 16));
        s.request(Ticket(1), req(0, 0, 1));
        s.request(Ticket(2), req(0, 0, 2));
        s.cancel(Ticket(1));
        assert_eq!(s.tasks(), 1);
        s.cancel(Ticket(2));
        s.cancel(Ticket(2));
        assert_eq!((s.tasks(), s.tickets()), (0, 0));
        assert!(pump(&mut s).is_empty());
        assert_eq!(s.occupancy(R), 0);
    }

    #[test]
    fn cancelled_while_running_lands_in_the_cache() -> TestResult {
        let mut s = Scheduler::new(&settings(1, 16));
        let pos = ChunkPos::new(5, -5);
        s.request(Ticket(1), req(5, -5, 1));
        assert_eq!(runs(&pump(&mut s)), vec![pos]);
        s.cancel(Ticket(1));
        assert_eq!(s.tasks(), 1);
        assert_eq!(complete(&mut s, pos)?, None);
        assert_eq!((s.tasks(), s.running(), s.occupancy(R)), (0, 0, 0));
        assert!(s.cached(pos));
        s.request(Ticket(2), req(5, -5, 1));
        let actions = pump(&mut s);
        assert!(runs(&actions).is_empty());
        assert!(matches!(
            actions.as_slice(),
            [Action::Deliver { ready: ChunkReady::Generated(c), tickets, .. }]
                if c.pos() == pos && tickets == &[Ticket(2)]
        ));
        Ok(())
    }

    #[test]
    fn failures_and_wrong_chunks_are_refused() -> TestResult {
        let mut s = Scheduler::new(&settings(2, 16));
        s.request(Ticket(1), req(1, 0, 1));
        s.request(Ticket(2), req(2, 0, 1));
        assert_eq!(runs(&pump(&mut s)).len(), 2);
        assert!(matches!(
            s.done(ChunkPos::new(1, 0), Err(GenerateError::Panicked)),
            Some(Action::Deliver {
                ready: ChunkReady::Refused(_, RefuseReason::Failed),
                ..
            })
        ));
        let wrong = chunk(ChunkPos::new(7, 7)).ok_or("no flat generator")?;
        assert!(matches!(
            s.done(ChunkPos::new(2, 0), Ok(wrong)),
            Some(Action::Deliver {
                ready: ChunkReady::Refused(_, RefuseReason::Failed),
                ..
            })
        ));
        assert!(!s.cached(ChunkPos::new(7, 7)));
        assert_eq!(
            s.done(ChunkPos::new(2, 0), Err(GenerateError::Panicked)),
            None
        );
        assert_eq!(s.running(), 0);
        Ok(())
    }

    #[test]
    fn nearest_first_then_the_travel_direction() {
        let mut s = Scheduler::new(&settings(64, 4096));
        s.interest(RequesterId(1), ChunkPos::new(10, 10), None);
        let mut n = 0;
        for x in (0..=20).rev() {
            for z in 0..=20 {
                n += 1;
                s.request(Ticket(n), req(x, z, 1));
            }
        }
        let order = runs(&pump(&mut s));
        assert_eq!(order.len(), 128);
        let d2 = |p: &ChunkPos| (p.x - 10).pow(2) + (p.z - 10).pow(2);
        assert!(
            order
                .windows(2)
                .all(|w| matches!(w, [a, b] if d2(a) <= d2(b)))
        );
        assert_eq!(order.first(), Some(&ChunkPos::new(10, 10)));

        let mut s = Scheduler::new(&settings(1, 4096));
        s.interest(RequesterId(1), ChunkPos::new(0, 0), Some((1.0, 0.0)));
        s.request(Ticket(1), req(-3, 0, 1));
        s.request(Ticket(2), req(4, 0, 1));
        s.request(Ticket(3), req(0, 3, 1));
        assert!(
            s.priority(RequesterId(1), ChunkPos::new(4, 0))
                < s.priority(RequesterId(1), ChunkPos::new(-3, 0))
        );
        assert_eq!(
            runs(&pump(&mut s)),
            vec![ChunkPos::new(4, 0), ChunkPos::new(0, 3)]
        );
    }

    #[test]
    fn moving_re_keys_the_queue() -> TestResult {
        let mut s = Scheduler::new(&settings(1, 4096));
        s.interest(RequesterId(1), ChunkPos::new(0, 0), None);
        for (n, x) in (0..10).enumerate() {
            s.request(Ticket(n as u64), req(x * 10, 0, 1));
        }
        assert_eq!(
            runs(&pump(&mut s)),
            vec![ChunkPos::new(0, 0), ChunkPos::new(10, 0)]
        );
        s.interest(RequesterId(1), ChunkPos::new(90, 0), Some((1.0, 0.0)));
        assert!(pump(&mut s).is_empty());
        complete(&mut s, ChunkPos::new(0, 0))?;
        assert_eq!(runs(&pump(&mut s)), vec![ChunkPos::new(90, 0)]);
        complete(&mut s, ChunkPos::new(10, 0))?;
        assert_eq!(runs(&pump(&mut s)), vec![ChunkPos::new(80, 0)]);
        Ok(())
    }

    #[test]
    fn a_nearer_requester_raises_a_shared_task() {
        let mut s = Scheduler::new(&settings(1, 4096));
        s.interest(RequesterId(1), ChunkPos::new(0, 0), None);
        s.interest(RequesterId(2), ChunkPos::new(50, 0), None);
        s.request(Ticket(1), req(48, 0, 1));
        s.request(Ticket(2), req(5, 0, 1));
        s.request(Ticket(3), req(48, 0, 2));
        assert_eq!(
            runs(&pump(&mut s)),
            vec![ChunkPos::new(48, 0), ChunkPos::new(5, 0)]
        );
    }

    #[test]
    fn full_outboxes_hold_new_work() -> TestResult {
        let mut s = Scheduler::new(&settings(8, 2));
        for n in 0..5 {
            s.request(Ticket(n), req(n as i32, 0, 1));
        }
        let first = runs(&pump(&mut s));
        assert_eq!(first.len(), 2);
        for pos in first {
            assert!(matches!(
                complete(&mut s, pos)?,
                Some(Action::Deliver { .. })
            ));
        }
        assert!(pump(&mut s).is_empty());
        s.drained(R, 1);
        assert_eq!(runs(&pump(&mut s)).len(), 1);
        s.drained(R, 1);
        assert_eq!(runs(&pump(&mut s)).len(), 1);
        assert!(pump(&mut s).is_empty());
        Ok(())
    }

    #[test]
    fn the_radius_limit_refuses_at_once() {
        let mut s = Scheduler::new(&settings(1, 16));
        s.request(Ticket(1), req(1001, 0, 1));
        s.request(Ticket(2), req(0, -1001, 1));
        s.request(Ticket(3), req(1000, -1000, 1));
        let actions = pump(&mut s);
        let refused = actions
            .iter()
            .filter(|a| {
                matches!(
                    a,
                    Action::Deliver {
                        ready: ChunkReady::Refused(_, RefuseReason::OutsideLimit),
                        ..
                    }
                )
            })
            .count();
        assert_eq!(refused, 2);
        assert_eq!(runs(&actions), vec![ChunkPos::new(1000, -1000)]);
    }

    #[test]
    fn release_drops_every_ticket_of_a_requester() {
        let mut s = Scheduler::new(&settings(1, 16));
        s.interest(RequesterId(1), ChunkPos::new(0, 0), None);
        for n in 0..4 {
            s.request(Ticket(n), req(n as i32, 0, 1));
        }
        s.request(Ticket(9), req(3, 0, 2));
        assert_eq!(
            runs(&pump(&mut s)),
            vec![ChunkPos::new(0, 0), ChunkPos::new(1, 0)]
        );
        s.release(RequesterId(1));
        assert_eq!(s.tickets(), 1);
        assert_eq!(s.tasks(), 3);
        assert_eq!(s.priority(RequesterId(1), ChunkPos::new(0, 0)), NO_INTEREST);
    }

    #[test]
    fn hostile_headings_are_ignored() {
        let mut s = Scheduler::new(&settings(1, 16));
        let pos = ChunkPos::new(3, 4);
        s.interest(RequesterId(1), ChunkPos::new(0, 0), None);
        let plain = s.priority(RequesterId(1), pos);
        for heading in [
            (f32::NAN, 1.0),
            (f32::INFINITY, 0.0),
            (0.0, 0.0),
            (1e-30, 0.0),
        ] {
            s.interest(RequesterId(1), ChunkPos::new(0, 0), Some(heading));
            assert_eq!(s.priority(RequesterId(1), pos), plain);
        }
        s.interest(
            RequesterId(1),
            ChunkPos::new(i32::MIN, i32::MIN),
            Some((1.0, 1.0)),
        );
        let far = s.priority(RequesterId(1), ChunkPos::new(i32::MAX, i32::MAX));
        assert!(far < NO_INTEREST);
    }
}
