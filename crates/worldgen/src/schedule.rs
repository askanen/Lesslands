use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::sync::Arc;

use lesslands_types::ChunkPos;
use lesslands_world::{ChunkReady, ChunkRequest, RefuseReason, RegionId, RequesterId, Ticket};

use crate::cache::Cache;
use crate::decorate::{Area, Logs, Snapshot, WriteLog, window};
use crate::generator::GenerateError;
use crate::pipeline::{Input, Job, Output, Stage, StageCache, Work};
use crate::settings::{MAX_REQUESTERS, Settings};

pub const NO_INTEREST: u128 = u128::MAX >> 8;
pub const WEIGHT_SCALE: f64 = 1024.0;
pub const PINNED_MIN_BYTES: usize = 32 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Run(Work),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Key {
    score: u128,
    root: ChunkPos,
}

const NO_KEY: Key = Key {
    score: u128::MAX,
    root: ChunkPos::new(i32::MAX, i32::MAX),
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Waiting(u8),
    Queued(u64),
    Running,
    Done(Output),
}

#[derive(Debug)]
struct Node {
    state: State,
    key: Key,
    users: u32,
    expanded: bool,
    failed: bool,
}

#[derive(Debug)]
struct Task {
    region: RegionId,
    tickets: Vec<(Ticket, RequesterId)>,
}

type Entry = Reverse<(Key, u8, ChunkPos, u64)>;

type Lanes = [BinaryHeap<Entry>; 3];

#[derive(Debug)]
pub struct Scheduler {
    staged: bool,
    radius_limit: i64,
    outbox: usize,
    max_running: usize,
    max_pinned: usize,
    pinned_bytes: usize,
    running: usize,
    pinned: usize,
    version: u64,
    dirty: bool,
    tasks: HashMap<ChunkPos, Task>,
    nodes: HashMap<Job, Node>,
    tickets: HashMap<Ticket, (ChunkPos, RequesterId)>,
    owned: HashMap<RequesterId, HashSet<Ticket>>,
    interest: HashMap<RequesterId, Interest>,
    lanes: BTreeMap<Option<RegionId>, Lanes>,
    occupancy: BTreeMap<RegionId, usize>,
    cache: Cache,
    stages: StageCache,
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

fn stage_of(rank: u8) -> Stage {
    match rank {
        0 => Stage::Finish,
        1 => Stage::Decorate,
        _ => Stage::Terrain,
    }
}

fn terrain_of(output: &Output) -> Option<Arc<Snapshot>> {
    match output {
        Output::Terrain(s) => Some(Arc::clone(s)),
        _ => None,
    }
}

fn log_of(output: &Output) -> Option<Arc<WriteLog>> {
    match output {
        Output::Log(l) => Some(Arc::clone(l)),
        _ => None,
    }
}

impl Scheduler {
    pub fn new(settings: &Settings) -> Self {
        Self::with_stages(settings, false)
    }

    pub fn with_stages(settings: &Settings, staged: bool) -> Self {
        let s = settings.sanitized();
        let max_running = s.max_running();
        let (chunks, stages) = if staged {
            (s.cache_bytes / 4, s.cache_bytes - s.cache_bytes / 4)
        } else {
            (s.cache_bytes, 0)
        };
        Self {
            staged,
            radius_limit: i64::from(s.radius_limit),
            outbox: s.outbox,
            max_running,
            max_pinned: stages.max(PINNED_MIN_BYTES),
            pinned_bytes: 0,
            running: 0,
            pinned: 0,
            version: 0,
            dirty: false,
            tasks: HashMap::new(),
            nodes: HashMap::new(),
            tickets: HashMap::new(),
            owned: HashMap::new(),
            interest: HashMap::new(),
            lanes: BTreeMap::new(),
            occupancy: BTreeMap::new(),
            cache: Cache::new(chunks),
            stages: StageCache::new(stages),
        }
    }

    pub fn staged(&self) -> bool {
        self.staged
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

    pub fn nodes(&self) -> usize {
        self.nodes.len()
    }

    pub fn pinned(&self) -> usize {
        self.pinned
    }

    pub fn max_pinned(&self) -> usize {
        self.max_pinned
    }

    pub fn pinned_bytes(&self) -> usize {
        self.pinned_bytes
    }

    fn pin(&mut self, output: &Output) {
        self.pinned += 1;
        self.pinned_bytes = self.pinned_bytes.saturating_add(output.bytes());
    }

    fn unpin(&mut self, output: &Output) {
        self.pinned = self.pinned.saturating_sub(1);
        self.pinned_bytes = self.pinned_bytes.saturating_sub(output.bytes());
    }

    pub fn queued(&self) -> usize {
        self.nodes
            .iter()
            .filter(|(j, n)| j.stage == Stage::Finish && matches!(n.state, State::Queued(_)))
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

    pub fn stage_cache(&self) -> &StageCache {
        &self.stages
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

    fn task_key(&self, pos: ChunkPos) -> Key {
        let score = self.tasks.get(&pos).map_or(NO_INTEREST, |task| {
            task.tickets
                .iter()
                .map(|(_, r)| score(self.interest.get(r), pos))
                .min()
                .unwrap_or(NO_INTEREST)
        });
        Key { score, root: pos }
    }

    fn push(&mut self, job: Job) {
        let version = self.next_version();
        let Some(node) = self.nodes.get_mut(&job) else {
            return;
        };
        node.state = State::Queued(version);
        let rank = job.stage.rank();
        let entry = Reverse((node.key, rank, job.pos, version));
        let region = self.tasks.get(&node.key.root).map(|t| t.region);
        if let Some(heap) = self
            .lanes
            .entry(region)
            .or_default()
            .get_mut(usize::from(rank))
        {
            heap.push(entry);
        }
    }

    fn expand(&mut self, job: Job, key: Key) -> u8 {
        let mut missing = 0u8;
        for dep in job.deps(self.staged) {
            self.ensure(dep, key);
            if !self
                .nodes
                .get(&dep)
                .is_some_and(|n| matches!(n.state, State::Done(_)))
            {
                missing = missing.saturating_add(1);
            }
        }
        missing
    }

    fn settle(&mut self, job: Job, missing: u8) {
        if missing == 0 {
            self.push(job);
        } else if let Some(node) = self.nodes.get_mut(&job) {
            node.state = State::Waiting(missing);
        }
    }

    fn ensure(&mut self, job: Job, key: Key) {
        if let Some(node) = self.nodes.get_mut(&job) {
            node.users = node.users.saturating_add(1);
            if key < node.key {
                self.lower(job, key);
            }
            return;
        }
        if let Some(output) = self.stages.take(job) {
            self.pin(&output);
            self.nodes.insert(
                job,
                Node {
                    state: State::Done(output),
                    key,
                    users: 1,
                    expanded: false,
                    failed: false,
                },
            );
            return;
        }
        self.nodes.insert(
            job,
            Node {
                state: State::Waiting(0),
                key,
                users: 1,
                expanded: true,
                failed: false,
            },
        );
        let missing = self.expand(job, key);
        self.settle(job, missing);
    }

    fn lower(&mut self, job: Job, key: Key) {
        let Some(node) = self.nodes.get_mut(&job) else {
            return;
        };
        if key >= node.key {
            return;
        }
        node.key = key;
        match node.state {
            State::Queued(_) => self.push(job),
            State::Waiting(_) if node.expanded => {
                for dep in job.deps(self.staged) {
                    self.lower(dep, key);
                }
            }
            _ => {}
        }
    }

    fn release_user(&mut self, job: Job) {
        let Some(node) = self.nodes.get_mut(&job) else {
            return;
        };
        node.users = node.users.saturating_sub(1);
        if node.users > 0 || node.state == State::Running {
            return;
        }
        let Some(node) = self.nodes.remove(&job) else {
            return;
        };
        match node.state {
            State::Done(output) => {
                self.unpin(&output);
                self.stages.put(job, output);
            }
            State::Waiting(_) | State::Queued(_) if node.expanded => {
                for dep in job.deps(self.staged) {
                    self.release_user(dep);
                }
            }
            _ => {}
        }
    }

    fn release_deps(&mut self, job: Job) {
        let expanded = self.nodes.get_mut(&job).is_some_and(|n| {
            let was = n.expanded;
            n.expanded = false;
            was
        });
        if expanded {
            for dep in job.deps(self.staged) {
                self.release_user(dep);
            }
        }
    }

    pub fn request(&mut self, ticket: Ticket, req: ChunkRequest) {
        if self.tickets.contains_key(&ticket) {
            return;
        }
        let pos = req.pos;
        self.tickets.insert(ticket, (pos, req.requester));
        self.owned.entry(req.requester).or_default().insert(ticket);
        let key = Key {
            score: score(self.interest.get(&req.requester), pos),
            root: pos,
        };
        let job = Job::new(Stage::Finish, pos);
        if let Some(task) = self.tasks.get_mut(&pos) {
            task.tickets.push((ticket, req.requester));
            self.lower(job, key);
            return;
        }
        self.tasks.insert(
            pos,
            Task {
                region: req.region,
                tickets: vec![(ticket, req.requester)],
            },
        );
        let bare = !self.staged || self.outside(pos) || self.cache.contains(pos);
        self.nodes.insert(
            job,
            Node {
                state: State::Waiting(0),
                key,
                users: 0,
                expanded: !bare,
                failed: false,
            },
        );
        let missing = if bare { 0 } else { self.expand(job, key) };
        self.settle(job, missing);
    }

    fn drop_finish(&mut self, pos: ChunkPos) {
        let job = Job::new(Stage::Finish, pos);
        if self
            .nodes
            .get(&job)
            .is_some_and(|n| n.state == State::Running)
        {
            return;
        }
        self.release_deps(job);
        self.nodes.remove(&job);
        self.tasks.remove(&pos);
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
        if task.tickets.is_empty() {
            self.drop_finish(pos);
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

    fn close_task(&mut self, pos: ChunkPos) -> Option<(RegionId, Vec<Ticket>)> {
        self.nodes.remove(&Job::new(Stage::Finish, pos));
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

    fn notify(&mut self, job: Job) {
        for dependent in job.dependents() {
            let ready = match self.nodes.get_mut(&dependent) {
                Some(node) => match &mut node.state {
                    State::Waiting(n) if node.expanded => {
                        *n = n.saturating_sub(1);
                        *n == 0
                    }
                    _ => false,
                },
                None => false,
            };
            if ready {
                self.push(dependent);
            }
        }
    }

    fn fail(&mut self, job: Job) {
        for dependent in job.dependents() {
            let waiting = self
                .nodes
                .get(&dependent)
                .is_some_and(|n| n.expanded && matches!(n.state, State::Waiting(_)));
            if !waiting {
                continue;
            }
            match dependent.stage {
                Stage::Finish => {
                    self.release_deps(dependent);
                    if let Some(node) = self.nodes.get_mut(&dependent) {
                        node.failed = true;
                    }
                    self.push(dependent);
                }
                _ => {
                    self.release_deps(dependent);
                    self.nodes.remove(&dependent);
                    self.fail(dependent);
                }
            }
        }
    }

    pub fn done(&mut self, job: Job, result: Result<Output, GenerateError>) -> Option<Action> {
        if self.nodes.get(&job).map(|n| &n.state) != Some(&State::Running) {
            return None;
        }
        self.running = self.running.saturating_sub(1);
        if job.stage != Stage::Finish {
            let output = result.ok().filter(|o| match (o, job.stage) {
                (Output::Terrain(s), Stage::Terrain) => s.pos() == job.pos,
                (Output::Log(l), Stage::Decorate) => l.source() == job.pos,
                _ => false,
            });
            match output {
                Some(output) => {
                    let unused = self.nodes.get(&job).is_none_or(|n| n.users == 0);
                    if unused {
                        self.nodes.remove(&job);
                        self.stages.put(job, output);
                    } else {
                        self.pin(&output);
                        if let Some(node) = self.nodes.get_mut(&job) {
                            node.state = State::Done(output);
                        }
                        self.notify(job);
                    }
                }
                None => {
                    self.nodes.remove(&job);
                    self.fail(job);
                }
            }
            return None;
        }
        let pos = job.pos;
        let chunk = match result {
            Ok(Output::Chunk(c)) if c.pos() == pos => Some(c),
            _ => None,
        };
        if let Some(c) = &chunk {
            self.cache.put(c.clone());
        }
        let (region, tickets) = self.close_task(pos)?;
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
        self.lanes.clear();
        for (job, node) in &mut self.nodes {
            if job.stage != Stage::Finish {
                node.key = NO_KEY;
            }
        }
        let finishes: Vec<ChunkPos> = self.tasks.keys().copied().collect();
        let mut waiting = Vec::new();
        for pos in finishes {
            let key = self.task_key(pos);
            let job = Job::new(Stage::Finish, pos);
            if let Some(node) = self.nodes.get_mut(&job) {
                node.key = key;
                if node.expanded && matches!(node.state, State::Waiting(_)) {
                    waiting.push((job, key));
                }
            }
        }
        let mut decorations = Vec::new();
        for (job, key) in waiting {
            for dep in job.deps(self.staged) {
                if let Some(node) = self.nodes.get_mut(&dep)
                    && key < node.key
                {
                    node.key = key;
                    if dep.stage == Stage::Decorate {
                        decorations.push(dep);
                    }
                }
            }
        }
        for job in decorations {
            let Some(key) = self
                .nodes
                .get(&job)
                .filter(|n| n.expanded && matches!(n.state, State::Waiting(_)))
                .map(|n| n.key)
            else {
                continue;
            };
            for dep in job.deps(self.staged) {
                if let Some(node) = self.nodes.get_mut(&dep)
                    && key < node.key
                {
                    node.key = key;
                }
            }
        }
        let queued: Vec<Job> = self
            .nodes
            .iter()
            .filter(|(_, n)| matches!(n.state, State::Queued(_)))
            .map(|(j, _)| *j)
            .collect();
        for job in queued {
            self.push(job);
        }
        self.dirty = false;
    }

    fn is_current(&self, entry: &Entry) -> bool {
        let Reverse((_, rank, pos, version)) = *entry;
        self.nodes
            .get(&Job::new(stage_of(rank), pos))
            .is_some_and(|n| n.state == State::Queued(version))
    }

    fn top(&mut self, region: Option<RegionId>, rank: usize) -> Option<Entry> {
        loop {
            let entry = *self.lanes.get(&region)?.get(rank)?.peek()?;
            if self.is_current(&entry) {
                return Some(entry);
            }
            if let Some(heap) = self.lanes.get_mut(&region).and_then(|l| l.get_mut(rank)) {
                heap.pop();
            }
        }
    }

    fn best(&mut self) -> Option<(Option<RegionId>, usize, Job)> {
        let ranks = if self.pinned_bytes < self.max_pinned || self.running < self.max_running / 2 {
            3
        } else {
            2
        };
        let regions: Vec<Option<RegionId>> = self.lanes.keys().copied().collect();
        let mut best: Option<(Entry, Option<RegionId>, usize)> = None;
        for region in regions {
            if region.is_some_and(|r| self.occupancy(r) >= self.outbox) {
                continue;
            }
            for rank in 0..ranks {
                if let Some(entry) = self.top(region, rank)
                    && best.is_none_or(|(b, _, _)| entry > b)
                {
                    best = Some((entry, region, rank));
                }
            }
            if self
                .lanes
                .get(&region)
                .is_some_and(|l| l.iter().all(BinaryHeap::is_empty))
            {
                self.lanes.remove(&region);
            }
        }
        best.map(|(Reverse((_, rank, pos, _)), region, lane)| {
            (region, lane, Job::new(stage_of(rank), pos))
        })
    }

    fn pop(&mut self, region: Option<RegionId>, rank: usize) {
        if let Some(heap) = self.lanes.get_mut(&region).and_then(|l| l.get_mut(rank)) {
            heap.pop();
        }
    }

    fn done_output<T>(&self, job: Job, get: fn(&Output) -> Option<T>) -> Option<T> {
        match &self.nodes.get(&job)?.state {
            State::Done(output) => get(output),
            _ => None,
        }
    }

    fn inputs(&self, job: Job) -> Option<Input> {
        let expanded = self.nodes.get(&job)?.expanded;
        if !expanded {
            return (job.stage == Stage::Terrain || !self.staged).then_some(Input::None);
        }
        match job.stage {
            Stage::Terrain => Some(Input::None),
            Stage::Decorate => {
                let area: Vec<Arc<Snapshot>> = window(job.pos)
                    .into_iter()
                    .map(|p| self.done_output(Job::new(Stage::Terrain, p), terrain_of))
                    .collect::<Option<_>>()?;
                let area: Area = area.try_into().ok()?;
                Some(Input::Area(Box::new(area)))
            }
            Stage::Finish => {
                let terrain = self.done_output(Job::new(Stage::Terrain, job.pos), terrain_of)?;
                let logs: Vec<Arc<WriteLog>> = window(job.pos)
                    .into_iter()
                    .map(|p| self.done_output(Job::new(Stage::Decorate, p), log_of))
                    .collect::<Option<_>>()?;
                let logs: Logs = logs.try_into().ok()?;
                Some(Input::Logs(terrain, Box::new(logs)))
            }
        }
    }

    fn dispatch(&mut self, job: Job) -> Option<Work> {
        let input = self.inputs(job)?;
        self.release_deps(job);
        if let Some(node) = self.nodes.get_mut(&job) {
            node.state = State::Running;
        }
        self.running += 1;
        Some(Work { job, input })
    }

    fn deliver(&mut self, pos: ChunkPos, ready: ChunkReady, out: &mut Vec<Action>) {
        self.release_deps(Job::new(Stage::Finish, pos));
        if let Some((region, tickets)) = self.close_task(pos) {
            self.occupy(region);
            out.push(Action::Deliver {
                region,
                ready,
                tickets,
            });
        }
    }

    pub fn pump(&mut self, out: &mut Vec<Action>) {
        if self.dirty {
            self.rebuild();
        }
        while let Some((region, rank, job)) = self.best() {
            let pos = job.pos;
            let (failed, expanded) = self
                .nodes
                .get(&job)
                .map_or((false, false), |n| (n.failed, n.expanded));
            let finish = job.stage == Stage::Finish;
            let outside = finish && self.outside(pos);
            let cached = finish && !outside && self.cache.contains(pos);
            let expand = finish && self.staged && !expanded && !failed && !outside && !cached;
            let free = outside || failed || cached || expand;
            if !free && self.running >= self.max_running {
                break;
            }
            self.pop(region, rank);
            if outside {
                self.deliver(
                    pos,
                    ChunkReady::Refused(pos, RefuseReason::OutsideLimit),
                    out,
                );
            } else if failed {
                self.deliver(pos, ChunkReady::Refused(pos, RefuseReason::Failed), out);
            } else if cached {
                let ready = self.cache.get(pos).map_or(
                    ChunkReady::Refused(pos, RefuseReason::Failed),
                    ChunkReady::Generated,
                );
                self.deliver(pos, ready, out);
            } else if expand {
                let key = self.nodes.get(&job).map_or(NO_KEY, |n| n.key);
                if let Some(node) = self.nodes.get_mut(&job) {
                    node.expanded = true;
                }
                let missing = self.expand(job, key);
                self.settle(job, missing);
            } else {
                match self.dispatch(job) {
                    Some(work) => {
                        if let Some(region) = finish
                            .then(|| self.tasks.get(&pos).map(|t| t.region))
                            .flatten()
                        {
                            self.occupy(region);
                        }
                        out.push(Action::Run(work));
                    }
                    None => {
                        if finish {
                            if let Some(node) = self.nodes.get_mut(&job) {
                                node.failed = true;
                            }
                            self.release_deps(job);
                            self.push(job);
                        } else {
                            self.release_deps(job);
                            self.nodes.remove(&job);
                            self.fail(job);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
