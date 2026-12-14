use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

use lesslands_types::ChunkPos;
use lesslands_world::{
    ChunkReady, ChunkRequest, ChunkSource, RegionId, RequesterId, SourceBusy, Ticket,
};

use crate::admission::Admission;
use crate::generator::{GenerateError, Generator};
use crate::pipeline::{self, Job, Output};
use crate::schedule::{Action, Scheduler};
use crate::settings::{MAX_REQUESTERS, Settings};

pub const MESSAGES_PER_PUMP: usize = 1024;

type Heading = Option<(f32, f32)>;

enum Msg {
    Request(Ticket, ChunkRequest),
    Cancel(Ticket),
    Release(RequesterId),
    Drained(RegionId, usize),
    Done(Job, Result<Output, GenerateError>),
    Wake,
    Stop,
}

#[derive(Default)]
struct Shared {
    admission: Mutex<Option<Admission>>,
    outboxes: Mutex<HashMap<RegionId, VecDeque<ChunkReady>>>,
    interest: Mutex<HashMap<RequesterId, (ChunkPos, Heading)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Service {
    shared: Arc<Shared>,
    inbox: Sender<Msg>,
    next_ticket: AtomicU64,
    epoch: Instant,
    threads: usize,
    worker: Option<JoinHandle<()>>,
}

impl Service {
    pub fn start(settings: Settings, generator: Arc<dyn Generator>) -> io::Result<Self> {
        let settings = settings.sanitized();
        let threads = settings.resolved_threads();
        let pool = rayon_core::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("worldgen-{i}"))
            .panic_handler(|_| {})
            .build()
            .map_err(io::Error::other)?;
        let shared = Arc::new(Shared {
            admission: Mutex::new(Some(Admission::new(&settings))),
            ..Shared::default()
        });
        let (tx, rx) = mpsc::channel();
        let worker = {
            let shared = Arc::clone(&shared);
            let tx = tx.clone();
            let core = Scheduler::with_stages(&settings, generator.staged().is_some());
            std::thread::Builder::new()
                .name("worldgen".into())
                .spawn(move || {
                    Worker {
                        core,
                        shared,
                        pool,
                        generator,
                        tx,
                        actions: Vec::new(),
                    }
                    .run(&rx);
                })?
        };
        Ok(Self {
            shared,
            inbox: tx,
            next_ticket: AtomicU64::new(1),
            epoch: Instant::now(),
            threads,
            worker: Some(worker),
        })
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    fn send(&self, msg: Msg) -> bool {
        self.inbox.send(msg).is_ok()
    }

    pub fn ready(&self) -> usize {
        lock(&self.shared.outboxes)
            .values()
            .map(VecDeque::len)
            .sum()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.send(Msg::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl ChunkSource for Service {
    fn request(&self, req: ChunkRequest) -> Result<Ticket, SourceBusy> {
        let ticket = Ticket(self.next_ticket.fetch_add(1, Ordering::Relaxed));
        let now = self.epoch.elapsed();
        {
            let mut admission = lock(&self.shared.admission);
            let admission = admission.as_mut().ok_or(SourceBusy::Closed)?;
            admission.admit(req.requester, ticket, now)?;
        }
        if self.send(Msg::Request(ticket, req)) {
            Ok(ticket)
        } else {
            if let Some(a) = lock(&self.shared.admission).as_mut() {
                a.settle(ticket);
            }
            Err(SourceBusy::Closed)
        }
    }

    fn update_interest(&self, requester: RequesterId, center: ChunkPos, heading: Heading) {
        let wake = {
            let mut pending = lock(&self.shared.interest);
            let was_empty = pending.is_empty();
            if pending.len() < MAX_REQUESTERS || pending.contains_key(&requester) {
                pending.insert(requester, (center, heading));
            }
            was_empty && !pending.is_empty()
        };
        if wake {
            self.send(Msg::Wake);
        }
    }

    fn cancel(&self, ticket: Ticket) {
        let alive = lock(&self.shared.admission)
            .as_mut()
            .is_some_and(|a| a.settle(ticket));
        if alive {
            self.send(Msg::Cancel(ticket));
        }
    }

    fn release(&self, requester: RequesterId) {
        lock(&self.shared.interest).remove(&requester);
        let known = lock(&self.shared.admission)
            .as_mut()
            .is_some_and(|a| a.release(requester));
        if known {
            self.send(Msg::Release(requester));
        }
    }

    fn drain_ready(&self, region: RegionId, max: usize, out: &mut Vec<ChunkReady>) {
        let n = {
            let mut outboxes = lock(&self.shared.outboxes);
            let Some(queue) = outboxes.get_mut(&region) else {
                return;
            };
            let n = max.min(queue.len());
            out.extend(queue.drain(..n));
            if queue.is_empty() {
                outboxes.remove(&region);
            }
            n
        };
        if n > 0 {
            self.send(Msg::Drained(region, n));
        }
    }

    fn in_flight(&self) -> usize {
        lock(&self.shared.admission)
            .as_ref()
            .map_or(0, Admission::alive)
    }
}

struct Worker {
    core: Scheduler,
    shared: Arc<Shared>,
    pool: rayon_core::ThreadPool,
    generator: Arc<dyn Generator>,
    tx: Sender<Msg>,
    actions: Vec<Action>,
}

impl Worker {
    fn run(mut self, rx: &Receiver<Msg>) {
        while let Ok(first) = rx.recv() {
            let mut next = Some(first);
            let mut handled = 0;
            while let Some(msg) = next.take() {
                if !self.handle(msg) {
                    self.close();
                    return;
                }
                handled += 1;
                if handled < MESSAGES_PER_PUMP {
                    next = rx.try_recv().ok();
                }
            }
            let pending = std::mem::take(&mut *lock(&self.shared.interest));
            for (requester, (center, heading)) in pending {
                self.core.interest(requester, center, heading);
            }
            loop {
                self.core.pump(&mut self.actions);
                if self.actions.is_empty() {
                    break;
                }
                self.apply();
            }
        }
        self.close();
    }

    fn close(&self) {
        lock(&self.shared.admission).take();
    }

    fn handle(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::Request(ticket, req) => self.core.request(ticket, req),
            Msg::Cancel(ticket) => self.core.cancel(ticket),
            Msg::Release(requester) => self.core.release(requester),
            Msg::Drained(region, n) => self.core.drained(region, n),
            Msg::Done(job, result) => {
                if let Some(action) = self.core.done(job, result) {
                    self.actions.push(action);
                }
            }
            Msg::Wake => {}
            Msg::Stop => return false,
        }
        true
    }

    fn apply(&mut self) {
        let actions = std::mem::take(&mut self.actions);
        for action in actions {
            match action {
                Action::Run(work) => {
                    let generator = Arc::clone(&self.generator);
                    let tx = self.tx.clone();
                    self.pool.spawn(move || {
                        let result = pipeline::run(generator.as_ref(), &work);
                        let _ = tx.send(Msg::Done(work.job, result));
                    });
                }
                Action::Deliver {
                    region,
                    ready,
                    tickets,
                } => {
                    let wanted = {
                        let admission = lock(&self.shared.admission);
                        admission
                            .as_ref()
                            .is_some_and(|a| tickets.iter().any(|t| a.is_alive(*t)))
                    };
                    if wanted {
                        lock(&self.shared.outboxes)
                            .entry(region)
                            .or_default()
                            .push_back(ready);
                    } else {
                        self.core.drained(region, 1);
                    }
                    if let Some(a) = lock(&self.shared.admission).as_mut() {
                        for ticket in tickets {
                            a.settle(ticket);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{TestResult, flat};
    use lesslands_world::{Chunk, FlatGenerator, RefuseReason};
    use std::sync::Condvar;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    const R: RegionId = RegionId(0);
    const WAIT: Duration = Duration::from_secs(20);

    struct Gate {
        flat: &'static FlatGenerator,
        open: Mutex<bool>,
        signal: Condvar,
        calls: AtomicUsize,
    }

    impl Gate {
        fn new() -> Option<Arc<Self>> {
            Some(Arc::new(Self {
                flat: flat()?,
                open: Mutex::new(false),
                signal: Condvar::new(),
                calls: AtomicUsize::new(0),
            }))
        }

        fn open(&self) {
            *lock(&self.open) = true;
            self.signal.notify_all();
        }
    }

    impl Generator for Gate {
        fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let mut open = lock(&self.open);
            while !*open {
                open = self
                    .signal
                    .wait(open)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            Ok(self.flat.generate(pos))
        }
    }

    struct Shared(Arc<Gate>);

    impl Generator for Shared {
        fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
            self.0.generate(pos)
        }
    }

    fn req(x: i32, z: i32, requester: u64) -> ChunkRequest {
        ChunkRequest {
            pos: ChunkPos::new(x, z),
            requester: RequesterId(requester),
            region: R,
        }
    }

    fn collect(service: &Service, n: usize) -> Result<Vec<ChunkReady>, String> {
        let mut out = Vec::new();
        let give_up = Instant::now() + WAIT;
        while out.len() < n {
            if Instant::now() > give_up {
                return Err(format!("{} of {n} results", out.len()));
            }
            service.drain_ready(R, n - out.len(), &mut out);
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(out)
    }

    fn wait_for(what: impl Fn() -> bool) -> Result<(), String> {
        let give_up = Instant::now() + WAIT;
        while !what() {
            if Instant::now() > give_up {
                return Err("condition never reached".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    #[test]
    fn flat_chunks_come_back_through_the_pool() -> TestResult {
        let generator = flat().ok_or("no flat generator")?;
        let service = Service::start(
            Settings {
                threads: 2,
                per_player_in_flight: 32,
                ..Settings::default()
            },
            Arc::new(generator.clone()),
        )?;
        service.update_interest(RequesterId(1), ChunkPos::new(0, 0), Some((0.0, 1.0)));
        for x in -2..=2 {
            for z in -2..=2 {
                service.request(req(x, z, 1))?;
            }
        }
        let ready = collect(&service, 25)?;
        for r in &ready {
            match r {
                ChunkReady::Generated(chunk) => assert_eq!(chunk, &generator.generate(chunk.pos())),
                other => return Err(format!("{other:?}").into()),
            }
        }
        assert_eq!(service.in_flight(), 0);
        service.request(req(2_000_000, 0, 1))?;
        let refused = collect(&service, 1)?;
        assert_eq!(
            refused,
            vec![ChunkReady::Refused(
                ChunkPos::new(2_000_000, 0),
                RefuseReason::OutsideLimit
            )]
        );
        Ok(())
    }

    #[test]
    fn limits_refuse_instead_of_queueing() -> TestResult {
        let gate = Gate::new().ok_or("no flat generator")?;
        let service = Service::start(
            Settings {
                threads: 1,
                queue: 20,
                ..Settings::default()
            },
            Arc::new(Shared(Arc::clone(&gate))),
        )?;
        for n in 0..16 {
            service.request(req(n, 0, 1))?;
        }
        assert_eq!(service.request(req(99, 0, 1)), Err(SourceBusy::InFlight));
        for n in 0..4 {
            service.request(req(n, 5, 2))?;
        }
        assert_eq!(service.request(req(9, 9, 3)), Err(SourceBusy::Queue));
        assert_eq!(service.in_flight(), 20);
        wait_for(|| gate.calls.load(Ordering::SeqCst) >= 1)?;
        gate.open();
        collect(&service, 20)?;
        assert_eq!(service.in_flight(), 0);
        let mut admitted = 0;
        for n in 0..200 {
            match service.request(req(n, 50, 4)) {
                Ok(_) => admitted += 1,
                Err(SourceBusy::InFlight | SourceBusy::Rate) => {}
                Err(e) => return Err(e.into()),
            }
            if n % 10 == 0 {
                let mut sink = Vec::new();
                wait_for(|| service.in_flight() == 0)?;
                service.drain_ready(R, usize::MAX, &mut sink);
            }
        }
        assert!((64..=96).contains(&admitted), "{admitted} admitted");
        Ok(())
    }

    #[test]
    fn cancelled_requests_never_reach_the_generator() -> TestResult {
        let gate = Gate::new().ok_or("no flat generator")?;
        let service = Service::start(
            Settings {
                threads: 1,
                ..Settings::default()
            },
            Arc::new(Shared(Arc::clone(&gate))),
        )?;
        service.update_interest(RequesterId(1), ChunkPos::new(0, 0), None);
        let tickets: Vec<Ticket> = (0..10)
            .map(|n| service.request(req(n, 0, 1)))
            .collect::<Result<_, _>>()?;
        wait_for(|| gate.calls.load(Ordering::SeqCst) == 1)?;
        for ticket in tickets.iter().skip(2) {
            service.cancel(*ticket);
        }
        service.cancel(*tickets.get(2).ok_or("no ticket")?);
        assert_eq!(service.in_flight(), 2);
        gate.open();
        let ready = collect(&service, 2)?;
        let mut got: Vec<ChunkPos> = ready.iter().map(ChunkReady::pos).collect();
        got.sort();
        assert_eq!(got, vec![ChunkPos::new(0, 0), ChunkPos::new(1, 0)]);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(gate.calls.load(Ordering::SeqCst), 2);
        assert_eq!(service.in_flight(), 0);

        let again = service.request(req(5, 5, 9))?;
        service.release(RequesterId(9));
        service.cancel(again);
        assert_eq!(service.in_flight(), 0);
        Ok(())
    }

    #[test]
    fn a_panicking_generator_refuses_and_stays_up() -> TestResult {
        struct Bomb;
        impl Generator for Bomb {
            #[allow(clippy::panic)]
            fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
                if pos.x == 1 {
                    std::panic::panic_any("boom");
                }
                flat()
                    .map(|f| f.generate(pos))
                    .ok_or(GenerateError::Failed("flat"))
            }
        }
        let service = Service::start(
            Settings {
                threads: 1,
                ..Settings::default()
            },
            Arc::new(Bomb),
        )?;
        service.request(req(1, 0, 1))?;
        assert_eq!(
            collect(&service, 1)?,
            vec![ChunkReady::Refused(
                ChunkPos::new(1, 0),
                RefuseReason::Failed
            )]
        );
        service.request(req(2, 0, 1))?;
        assert!(matches!(
            collect(&service, 1)?.as_slice(),
            [ChunkReady::Generated(c)] if c.pos() == ChunkPos::new(2, 0)
        ));
        Ok(())
    }

    #[test]
    fn dropping_the_service_does_not_wait_for_blocked_work() -> TestResult {
        let gate = Gate::new().ok_or("no flat generator")?;
        let service = Service::start(
            Settings {
                threads: 1,
                ..Settings::default()
            },
            Arc::new(Shared(Arc::clone(&gate))),
        )?;
        service.request(req(0, 0, 1))?;
        wait_for(|| gate.calls.load(Ordering::SeqCst) == 1)?;
        let started = Instant::now();
        drop(service);
        assert!(started.elapsed() < Duration::from_secs(5));
        gate.open();
        Ok(())
    }
}
