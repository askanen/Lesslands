use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use lesslands_auth::{AuthError, Jwks, VerifiedIdentity, verify_login};
use lesslands_net::nethernet::limits::AddressKey;
use lesslands_net::session::SessionId;

pub const MAX_WORKERS: usize = 64;
pub const MAX_QUEUE: usize = 4096;
pub const MAX_PER_IP: usize = 64;
pub const MAX_PENDING: usize = 64;
pub const AUTO_WORKERS_CAP: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginLimits {
    pub workers: usize,
    pub queue: usize,
    pub per_ip: usize,
    pub pending_per_address: usize,
    pub pending_per_account: usize,
}

impl Default for LoginLimits {
    fn default() -> Self {
        Self {
            workers: 0,
            queue: 64,
            per_ip: 4,
            pending_per_address: 4,
            pending_per_account: 2,
        }
    }
}

impl LoginLimits {
    pub fn sanitized(self) -> Self {
        Self {
            workers: if self.workers == 0 {
                auto_workers()
            } else {
                self.workers.min(MAX_WORKERS)
            },
            queue: self.queue.clamp(1, MAX_QUEUE),
            per_ip: self.per_ip.clamp(1, MAX_PER_IP),
            pending_per_address: self.pending_per_address.clamp(1, MAX_PENDING),
            pending_per_account: self.pending_per_account.clamp(1, MAX_PENDING),
        }
    }
}

pub fn auto_workers() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 2)
        .clamp(1, AUTO_WORKERS_CAP)
}

pub(crate) type Verifier =
    Arc<dyn Fn(&[u8], &Jwks, u64) -> Result<VerifiedIdentity, AuthError> + Send + Sync>;

pub(crate) fn mojang() -> Verifier {
    Arc::new(|request, jwks, unix| verify_login(request, jwks, unix).map(|l| l.identity))
}

pub(crate) struct Job {
    pub session: SessionId,
    pub ticket: u64,
    pub address: AddressKey,
    pub request: Vec<u8>,
    pub jwks: Arc<Jwks>,
    pub unix: u64,
    pub cancelled: Arc<AtomicBool>,
}

#[derive(Debug)]
pub(crate) struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> (Self, Arc<AtomicBool>) {
        let flag = Arc::new(AtomicBool::new(false));
        (Self(Arc::clone(&flag)), flag)
    }
}

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug)]
pub(crate) enum Outcome {
    Verified(Box<VerifiedIdentity>),
    Refused(AuthError),
    Crashed,
    Cancelled,
}

#[derive(Debug)]
pub(crate) struct Done {
    pub session: SessionId,
    pub ticket: u64,
    pub address: AddressKey,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Busy;

pub(crate) struct Pool {
    jobs: Option<SyncSender<Job>>,
    results: Receiver<Done>,
    workers: Vec<JoinHandle<()>>,
    in_flight: usize,
    capacity: usize,
    per_address: HashMap<AddressKey, usize>,
    per_address_limit: usize,
}

impl Pool {
    pub fn new(limits: LoginLimits, verifier: Verifier) -> std::io::Result<Self> {
        let limits = limits.sanitized();
        let (job_tx, job_rx) = mpsc::sync_channel(limits.queue);
        let (done_tx, done_rx) = mpsc::channel();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let mut workers = Vec::with_capacity(limits.workers);
        for n in 0..limits.workers {
            let jobs = Arc::clone(&job_rx);
            let done = done_tx.clone();
            let verifier = Arc::clone(&verifier);
            let spawned = std::thread::Builder::new()
                .name(format!("login-{n}"))
                .spawn(move || work(&jobs, &done, &verifier));
            match spawned {
                Ok(handle) => workers.push(handle),
                Err(e) if workers.is_empty() => return Err(e),
                Err(e) => {
                    crate::warn!("login worker {n}: {e}; running with {}", workers.len());
                    break;
                }
            }
        }
        Ok(Self {
            jobs: Some(job_tx),
            results: done_rx,
            workers,
            in_flight: 0,
            capacity: limits.queue,
            per_address: HashMap::new(),
            per_address_limit: limits.per_ip,
        })
    }

    pub fn submit(&mut self, job: Job) -> Result<(), Busy> {
        if self.in_flight >= self.capacity {
            return Err(Busy);
        }
        let address = job.address;
        if self.in_flight_from(address) >= self.per_address_limit {
            return Err(Busy);
        }
        let jobs = self.jobs.as_ref().ok_or(Busy)?;
        match jobs.try_send(job) {
            Ok(()) => {
                self.in_flight += 1;
                *self.per_address.entry(address).or_insert(0) += 1;
                Ok(())
            }
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => Err(Busy),
        }
    }

    pub fn poll(&mut self) -> Vec<Done> {
        let mut done = Vec::new();
        while let Ok(d) = self.results.try_recv() {
            self.in_flight = self.in_flight.saturating_sub(1);
            if let Some(count) = self.per_address.get_mut(&d.address) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    self.per_address.remove(&d.address);
                }
            }
            done.push(d);
        }
        done
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    pub fn in_flight_from(&self, address: AddressKey) -> usize {
        self.per_address.get(&address).copied().unwrap_or(0)
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.jobs = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn work(jobs: &Mutex<Receiver<Job>>, done: &Sender<Done>, verifier: &Verifier) {
    loop {
        let job = match jobs.lock() {
            Ok(rx) => rx.recv(),
            Err(_) => return,
        };
        let Ok(job) = job else {
            return;
        };
        let outcome = if job.cancelled.load(Ordering::Relaxed) {
            Outcome::Cancelled
        } else {
            match catch_unwind(AssertUnwindSafe(|| {
                verifier(&job.request, &job.jwks, job.unix)
            })) {
                Ok(Ok(identity)) => Outcome::Verified(Box::new(identity)),
                Ok(Err(e)) => Outcome::Refused(e),
                Err(_) => Outcome::Crashed,
            }
        };
        let result = Done {
            session: job.session,
            ticket: job.ticket,
            address: job.address,
            outcome,
        };
        if done.send(result).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn address(n: u8) -> AddressKey {
        AddressKey::from(std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, n)))
    }

    fn job(n: u64, jwks: &Arc<Jwks>) -> Job {
        Job {
            session: SessionId::from_raw(n),
            ticket: n,
            address: address(u8::try_from(n % 256).unwrap_or(0)),
            request: n.to_le_bytes().to_vec(),
            jwks: Arc::clone(jwks),
            unix: 0,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    fn wait_for(pool: &mut Pool, count: usize) -> Result<Vec<Done>, &'static str> {
        let until = Instant::now() + Duration::from_secs(10);
        let mut done = Vec::new();
        while done.len() < count {
            if Instant::now() > until {
                return Err("results never came");
            }
            done.extend(pool.poll());
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(done)
    }

    #[test]
    fn limits_are_bounded() {
        let wild = LoginLimits {
            workers: 1000,
            queue: 0,
            per_ip: 1 << 40,
            pending_per_address: 0,
            pending_per_account: usize::MAX,
        }
        .sanitized();
        assert_eq!(
            wild,
            LoginLimits {
                workers: MAX_WORKERS,
                queue: 1,
                per_ip: MAX_PER_IP,
                pending_per_address: 1,
                pending_per_account: MAX_PENDING,
            }
        );
        let auto = LoginLimits::default().sanitized().workers;
        assert!((1..=AUTO_WORKERS_CAP).contains(&auto));
    }

    #[test]
    fn capacity_counts_unread_results() -> TestResult {
        let jwks = Arc::new(Jwks::from_json(crate::test_keys::jwks_json()?.as_bytes())?);
        let limits = LoginLimits {
            workers: 2,
            queue: 3,
            per_ip: 1,
            ..LoginLimits::default()
        };
        let mut pool = Pool::new(
            limits,
            Arc::new(|_: &[u8], _: &Jwks, _: u64| Err(AuthError::AuthenticationTypeRefused)),
        )?;
        for n in 0..3 {
            assert_eq!(pool.submit(job(n, &jwks)), Ok(()));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(pool.submit(job(3, &jwks)), Err(Busy));
        let done = wait_for(&mut pool, 3)?;
        assert!(
            done.iter()
                .all(|d| matches!(d.outcome, Outcome::Refused(_)) && d.ticket == d.session.get())
        );
        assert_eq!(pool.in_flight(), 0);
        assert_eq!(pool.submit(job(4, &jwks)), Ok(()));
        Ok(())
    }

    #[test]
    fn a_panicking_verifier_is_reported_and_the_worker_survives() -> TestResult {
        let jwks = Arc::new(Jwks::from_json(crate::test_keys::jwks_json()?.as_bytes())?);
        let limits = LoginLimits {
            workers: 1,
            queue: 4,
            per_ip: 1,
            ..LoginLimits::default()
        };
        let mut pool = Pool::new(
            limits,
            Arc::new(|request: &[u8], _: &Jwks, _: u64| {
                if request.first() == Some(&0) {
                    std::panic::resume_unwind(Box::new("boom"));
                }
                Err(AuthError::AuthenticationTypeRefused)
            }),
        )?;
        pool.submit(job(0, &jwks)).map_err(|_| "busy")?;
        pool.submit(job(1, &jwks)).map_err(|_| "busy")?;
        let mut done = wait_for(&mut pool, 2)?;
        done.sort_by_key(|d| d.ticket);
        assert!(matches!(
            done.as_slice(),
            [
                Done {
                    outcome: Outcome::Crashed,
                    ..
                },
                Done {
                    outcome: Outcome::Refused(_),
                    ..
                }
            ]
        ));
        Ok(())
    }

    #[test]
    fn jobs_count_per_address_until_their_result_is_read() -> TestResult {
        let jwks = Arc::new(Jwks::from_json(crate::test_keys::jwks_json()?.as_bytes())?);
        let limits = LoginLimits {
            workers: 1,
            queue: 8,
            per_ip: 2,
            ..LoginLimits::default()
        };
        let mut pool = Pool::new(
            limits,
            Arc::new(|_: &[u8], _: &Jwks, _: u64| Err(AuthError::AuthenticationTypeRefused)),
        )?;
        let same = |n: u64| Job {
            address: address(7),
            ..job(n, &jwks)
        };
        assert_eq!(pool.submit(same(1)), Ok(()));
        assert_eq!(pool.submit(same(2)), Ok(()));
        assert_eq!(pool.submit(same(3)), Err(Busy));
        assert_eq!(pool.submit(job(4, &jwks)), Ok(()));
        assert_eq!(pool.in_flight_from(address(7)), 2);
        let _ = wait_for(&mut pool, 3)?;
        assert_eq!(pool.in_flight_from(address(7)), 0);
        assert_eq!(pool.submit(same(5)), Ok(()));
        Ok(())
    }

    #[test]
    fn cancelled_jobs_are_not_verified() -> TestResult {
        let jwks = Arc::new(Jwks::from_json(crate::test_keys::jwks_json()?.as_bytes())?);
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let mut pool = Pool::new(
            LoginLimits {
                workers: 1,
                ..LoginLimits::default()
            },
            Arc::new(move |_: &[u8], _: &Jwks, _: u64| {
                counted.fetch_add(1, Ordering::Relaxed);
                Err(AuthError::AuthenticationTypeRefused)
            }),
        )?;
        let (cancel, flag) = Cancel::new();
        drop(cancel);
        pool.submit(Job {
            cancelled: flag,
            ..job(1, &jwks)
        })
        .map_err(|_| "busy")?;
        pool.submit(job(2, &jwks)).map_err(|_| "busy")?;
        let mut done = wait_for(&mut pool, 2)?;
        done.sort_by_key(|d| d.ticket);
        assert!(matches!(
            done.as_slice(),
            [
                Done {
                    outcome: Outcome::Cancelled,
                    ..
                },
                Done {
                    outcome: Outcome::Refused(_),
                    ..
                }
            ]
        ));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        Ok(())
    }
}
