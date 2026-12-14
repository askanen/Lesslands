use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::time::Duration;

use lesslands_types::ChunkPos;
use lesslands_world::{ChunkReady, ChunkRequest, RefuseReason, RegionId, RequesterId, Ticket};

use crate::admission::Admission;
use crate::generator::{GenerateError, Generator, checked};
use crate::pipeline::{self, Stage, Work};
use crate::schedule::{Action, Scheduler};
use crate::settings::Settings;

pub use spill::{Spill, mix};

mod spill;

pub const MAX_OPS: usize = 4096;
pub const RADIUS_LIMIT: u32 = 100;
pub const REGIONS: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Request {
        requester: u8,
        x: i32,
        z: i32,
        region: u8,
    },
    Cancel(usize),
    Release(u8),
    Move {
        requester: u8,
        x: i32,
        z: i32,
        heading: Option<(f32, f32)>,
    },
    Complete {
        index: usize,
        fail: bool,
    },
    Drain {
        region: u8,
        max: usize,
    },
    Advance(Duration),
}

fn heading(code: u8, a: i8, b: i8) -> Option<(f32, f32)> {
    match code % 6 {
        0 => None,
        1 => Some((f32::NAN, f32::from(b))),
        2 => Some((f32::INFINITY, f32::from(b))),
        3 => Some((0.0, 0.0)),
        _ => Some((f32::from(a), f32::from(b))),
    }
}

fn coordinate(byte: u8) -> i32 {
    i32::from(byte as i8) * 2
}

pub fn decode(data: &[u8]) -> (Settings, Vec<Op>) {
    let mut bytes = data.iter().copied();
    let mut next = || bytes.next();
    let threads = usize::from(next().unwrap_or(0) % 3) + 1;
    let outbox = usize::from(next().unwrap_or(0) % 6) + 1;
    let queue = usize::from(next().unwrap_or(0) % 40) + 1;
    let in_flight = u32::from(next().unwrap_or(0) % 8) + 1;
    let burst = u32::from(next().unwrap_or(0) % 16) + 1;
    let cache = usize::from(next().unwrap_or(0) % 4) * 4096;
    let settings = Settings {
        threads,
        cache_bytes: cache,
        per_player_rate: 16,
        per_player_burst: burst,
        per_player_in_flight: in_flight,
        queue,
        radius_limit: RADIUS_LIMIT,
        outbox,
    };
    let mut ops = Vec::new();
    while ops.len() < MAX_OPS {
        let Some(tag) = next() else { break };
        let mut arg = || next().unwrap_or(0);
        let op = match tag % 9 {
            0..=2 => Op::Request {
                requester: arg() % 4,
                x: coordinate(arg()),
                z: coordinate(arg()),
                region: arg() % REGIONS,
            },
            3 => Op::Cancel(usize::from(arg())),
            4 => Op::Release(arg() % 4),
            5 => {
                let requester = arg() % 4;
                let x = coordinate(arg());
                let z = coordinate(arg());
                let code = arg();
                let a = arg() as i8;
                let b = arg() as i8;
                Op::Move {
                    requester,
                    x,
                    z,
                    heading: heading(code, a, b),
                }
            }
            6 => {
                let n = arg();
                Op::Complete {
                    index: usize::from(n),
                    fail: n % 7 == 3,
                }
            }
            7 => Op::Drain {
                region: arg() % REGIONS,
                max: usize::from(arg() % 8),
            },
            _ => Op::Advance(Duration::from_millis(u64::from(arg()) * 8)),
        };
        ops.push(op);
    }
    (settings, ops)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Alive,
    Cancelled,
    Delivered,
}

pub struct Model<'g> {
    generator: &'g dyn Generator,
    settings: Settings,
    core: Scheduler,
    admission: Admission,
    now: Duration,
    next_ticket: u64,
    issued: Vec<(Ticket, ChunkPos, RequesterId)>,
    fate: HashMap<Ticket, Fate>,
    running: Vec<Work>,
    outboxes: BTreeMap<RegionId, VecDeque<ChunkReady>>,
    received: BTreeMap<ChunkPos, ChunkReady>,
    actions: Vec<Action>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub admitted: usize,
    pub busy: usize,
    pub delivered: usize,
    pub generated: usize,
    pub stages: usize,
}

fn fail<T>(what: impl Into<String>) -> Result<T, String> {
    Err(what.into())
}

impl<'g> Model<'g> {
    pub fn new(generator: &'g dyn Generator, settings: Settings) -> Self {
        let settings = settings.sanitized();
        Self {
            generator,
            settings,
            core: Scheduler::with_stages(&settings, generator.staged().is_some()),
            admission: Admission::new(&settings),
            now: Duration::ZERO,
            next_ticket: 1,
            issued: Vec::new(),
            fate: HashMap::new(),
            running: Vec::new(),
            outboxes: BTreeMap::new(),
            received: BTreeMap::new(),
            actions: Vec::new(),
        }
    }

    pub fn received(&self) -> &BTreeMap<ChunkPos, ChunkReady> {
        &self.received
    }

    fn pump(&mut self, report: &mut Report) -> Result<(), String> {
        loop {
            self.core.pump(&mut self.actions);
            if self.actions.is_empty() {
                return Ok(());
            }
            let actions = std::mem::take(&mut self.actions);
            for action in actions {
                self.apply(action, report)?;
            }
        }
    }

    fn apply(&mut self, action: Action, report: &mut Report) -> Result<(), String> {
        match action {
            Action::Run(work) => {
                let job = work.job;
                if self.running.iter().any(|w| w.job == job) {
                    return fail(format!("{job:?} runs twice"));
                }
                if job.stage == Stage::Finish && self.core.outside(job.pos) {
                    return fail(format!("{job:?} is outside the limit but runs"));
                }
                self.running.push(work);
                if job.stage == Stage::Finish {
                    report.generated += 1;
                } else {
                    report.stages += 1;
                }
            }
            Action::Deliver {
                region,
                ready,
                tickets,
            } => {
                if tickets.is_empty() {
                    return fail("delivery without tickets");
                }
                let pos = ready.pos();
                for ticket in &tickets {
                    match self.fate.get(ticket) {
                        Some(Fate::Alive) => {}
                        other => return fail(format!("{ticket:?} delivered while {other:?}")),
                    }
                    if !self.issued.iter().any(|(t, p, _)| t == ticket && *p == pos) {
                        return fail(format!("{ticket:?} delivered for another chunk"));
                    }
                    if !self.admission.settle(*ticket) {
                        return fail(format!("{ticket:?} was not alive in admission"));
                    }
                    self.fate.insert(*ticket, Fate::Delivered);
                }
                match &ready {
                    ChunkReady::Generated(chunk) | ChunkReady::Loaded(chunk) => {
                        if self.core.outside(pos) {
                            return fail(format!("{pos:?} delivered outside the limit"));
                        }
                        if checked(self.generator, pos).ok().as_ref() != Some(chunk) {
                            return fail(format!("{pos:?} differs from a fresh generation"));
                        }
                    }
                    ChunkReady::Refused(_, RefuseReason::OutsideLimit) => {
                        if !self.core.outside(pos) {
                            return fail(format!("{pos:?} refused inside the limit"));
                        }
                    }
                    ChunkReady::Refused(_, RefuseReason::Failed) => {}
                }
                report.delivered += 1;
                self.received.insert(pos, ready.clone());
                self.outboxes.entry(region).or_default().push_back(ready);
            }
        }
        Ok(())
    }

    fn cancel(&mut self, ticket: Ticket) {
        if self.admission.settle(ticket) {
            self.fate.insert(ticket, Fate::Cancelled);
            self.core.cancel(ticket);
        }
    }

    fn step(&mut self, op: Op, report: &mut Report) -> Result<(), String> {
        match op {
            Op::Request {
                requester,
                x,
                z,
                region,
            } => {
                let ticket = Ticket(self.next_ticket);
                self.next_ticket += 1;
                let req = ChunkRequest {
                    pos: ChunkPos::new(x, z),
                    requester: RequesterId(u64::from(requester)),
                    region: RegionId(u32::from(region)),
                };
                match self.admission.admit(req.requester, ticket, self.now) {
                    Ok(()) => {
                        report.admitted += 1;
                        self.issued.push((ticket, req.pos, req.requester));
                        self.fate.insert(ticket, Fate::Alive);
                        self.core.request(ticket, req);
                    }
                    Err(_) => report.busy += 1,
                }
            }
            Op::Cancel(index) => {
                if let Some(&(ticket, _, _)) = self.issued.get(index % self.issued.len().max(1)) {
                    self.cancel(ticket);
                }
            }
            Op::Release(requester) => {
                let requester = RequesterId(u64::from(requester));
                self.admission.release(requester);
                for (ticket, _, owner) in &self.issued {
                    if *owner == requester && self.fate.get(ticket) == Some(&Fate::Alive) {
                        self.fate.insert(*ticket, Fate::Cancelled);
                    }
                }
                self.core.release(requester);
            }
            Op::Move {
                requester,
                x,
                z,
                heading,
            } => {
                self.core.interest(
                    RequesterId(u64::from(requester)),
                    ChunkPos::new(x, z),
                    heading,
                );
            }
            Op::Complete {
                index,
                fail: broken,
            } => {
                if !self.running.is_empty() {
                    let work = self.running.remove(index % self.running.len());
                    let result = if broken {
                        Err(GenerateError::Panicked)
                    } else {
                        pipeline::run(self.generator, &work)
                    };
                    if let Some(action) = self.core.done(work.job, result) {
                        self.apply(action, report)?;
                    }
                }
            }
            Op::Drain { region, max } => {
                let region = RegionId(u32::from(region));
                if let Some(queue) = self.outboxes.get_mut(&region) {
                    let n = max.min(queue.len());
                    queue.drain(..n);
                    self.core.drained(region, n);
                }
            }
            Op::Advance(by) => self.now = self.now.saturating_add(by),
        }
        self.pump(report)?;
        self.invariants()
    }

    fn invariants(&self) -> Result<(), String> {
        if self.core.running() != self.running.len() {
            return fail("running count drifted");
        }
        if self.core.running() > self.core.max_running() {
            return fail("too many tasks running");
        }
        if self.admission.alive() > self.settings.queue {
            return fail("queue over its limit");
        }
        let alive = self.fate.values().filter(|f| **f == Fate::Alive).count();
        if alive != self.admission.alive() {
            return fail(format!(
                "{alive} tickets alive in the model, {} in admission",
                self.admission.alive()
            ));
        }
        if alive != self.core.tickets() {
            return fail(format!(
                "{alive} tickets alive in the model, {} in the scheduler",
                self.core.tickets()
            ));
        }
        for requester in 0..4u64 {
            if self.admission.in_flight(RequesterId(requester)) > self.settings.per_player_in_flight
            {
                return fail("a requester is over its in-flight limit");
            }
        }
        for region in 0..u32::from(REGIONS) {
            let region = RegionId(region);
            let queued = self.outboxes.get(&region).map_or(0, VecDeque::len);
            let occupancy = self.core.occupancy(region);
            if occupancy < queued || occupancy > self.core.outbox_capacity() {
                return fail(format!(
                    "region {} holds {queued} results, occupancy {occupancy}",
                    region.0
                ));
            }
        }
        Ok(())
    }

    fn settle_all(&mut self, report: &mut Report) -> Result<(), String> {
        for _ in 0..=self.settings.queue.saturating_mul(4).saturating_add(8) {
            if self.running.is_empty() && self.outboxes.values().all(VecDeque::is_empty) {
                break;
            }
            while !self.running.is_empty() {
                self.step(
                    Op::Complete {
                        index: 0,
                        fail: false,
                    },
                    report,
                )?;
            }
            for region in 0..REGIONS {
                self.step(
                    Op::Drain {
                        region,
                        max: usize::MAX,
                    },
                    report,
                )?;
            }
        }
        if self.admission.alive() != 0
            || self.core.tasks() != 0
            || self.core.tickets() != 0
            || self.core.nodes() != 0
            || self.core.pinned() != 0
        {
            return fail(format!(
                "work left after settling: {} alive, {} tasks, {} tickets, {} nodes, {} pinned",
                self.admission.alive(),
                self.core.tasks(),
                self.core.tickets(),
                self.core.nodes(),
                self.core.pinned()
            ));
        }
        if self.fate.values().any(|f| *f == Fate::Alive) {
            return fail("a ticket was never answered");
        }
        Ok(())
    }

    pub fn run(&mut self, ops: &[Op]) -> Result<Report, String> {
        let mut report = Report::default();
        for op in ops {
            self.step(*op, &mut report)?;
        }
        self.settle_all(&mut report)?;
        Ok(report)
    }
}

pub fn run_bytes(generator: &dyn Generator, data: &[u8]) -> Result<Report, String> {
    let (settings, ops) = decode(data);
    Model::new(generator, settings).run(&ops)
}

pub fn distinct_positions(ops: &[Op]) -> BTreeSet<ChunkPos> {
    ops.iter()
        .filter_map(|op| match op {
            Op::Request { x, z, .. } => Some(ChunkPos::new(*x, *z)),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::flat;

    fn noise(len: usize, mut state: u64) -> Vec<u8> {
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn long_random_runs_reach_every_path() -> Result<(), String> {
        let generator = flat().ok_or("no flat generator")?;
        let mut total = Report::default();
        for seed in 1..40u64 {
            let report = run_bytes(generator, &noise(6000, seed.wrapping_mul(0x9E37_79B9)))?;
            total.admitted += report.admitted;
            total.busy += report.busy;
            total.delivered += report.delivered;
            total.generated += report.generated;
        }
        assert!(total.admitted > 1000, "{total:?}");
        assert!(total.busy > 100, "{total:?}");
        assert!(total.generated > 500, "{total:?}");
        assert!(total.delivered > total.generated / 2, "{total:?}");
        Ok(())
    }

    #[test]
    fn long_random_staged_runs_reach_every_path() -> Result<(), String> {
        let generator = crate::testkit::spill().ok_or("no spill generator")?;
        let mut total = Report::default();
        for seed in 1..25u64 {
            let report = run_bytes(generator, &noise(4000, seed.wrapping_mul(0x51_7CC1_B727)))?;
            total.admitted += report.admitted;
            total.delivered += report.delivered;
            total.generated += report.generated;
            total.stages += report.stages;
        }
        assert!(total.generated > 20, "{total:?}");
        assert!(total.stages > 1000, "{total:?}");
        assert!(total.delivered > 1000, "{total:?}");
        Ok(())
    }

    #[test]
    fn decoding_is_bounded() {
        let (settings, ops) = decode(&[255; 100_000]);
        assert!(ops.len() <= MAX_OPS);
        assert!(settings.queue <= 40 && settings.outbox <= 6);
        assert_eq!(decode(&[]).1, Vec::new());
    }
}
