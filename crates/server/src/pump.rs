use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::task::Poll;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lesslands_net::session::{NetCommand, NetEvent};
use tokio::sync::mpsc;

use crate::console::Control;
use crate::game::{Clock, Game};
use crate::metrics::{REPORT_INTERVAL, TickStats};
use crate::outbox::{Flush, Outbox};

pub const MAX_EVENTS_PER_WAKE: usize = 1024;
pub const SHUTDOWN_FLUSH: Duration = Duration::from_secs(2);
pub const SHUTDOWN_LINGER: Duration = Duration::from_millis(250);
pub const NET_STOP_WAIT: Duration = Duration::from_secs(5);

pub trait Service {
    fn event(&mut self, event: NetEvent, clock: Clock);
    fn tick(&mut self, clock: Clock);
    fn list(&self) -> Vec<String>;
    fn give(&mut self, _player: &str, _item: &str, _count: u32) -> Result<String, String> {
        Err("not supported".into())
    }
    fn shutdown(&mut self, clock: Clock);
    fn outbox(&mut self) -> &mut Outbox;
    fn save_all(&mut self) {}
}

impl Service for Game {
    fn event(&mut self, event: NetEvent, clock: Clock) {
        self.handle_event(event, clock);
    }

    fn tick(&mut self, clock: Clock) {
        Game::tick(self, clock);
    }

    fn list(&self) -> Vec<String> {
        self.players()
    }

    fn give(&mut self, player: &str, item: &str, count: u32) -> Result<String, String> {
        Game::give(self, player, item, count)
    }

    fn shutdown(&mut self, clock: Clock) {
        Game::shutdown(self, clock.now);
    }

    fn outbox(&mut self) -> &mut Outbox {
        Game::outbox(self)
    }

    fn save_all(&mut self) {
        Game::save_all(self);
    }
}

pub struct Link {
    pub events: mpsc::Receiver<NetEvent>,
    pub commands: mpsc::Sender<NetCommand>,
    pub controls: Receiver<Control>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Stopped,
    NetworkGone,
}

pub fn clock() -> Clock {
    Clock {
        now: Instant::now(),
        unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    }
}

pub fn run<S: Service>(service: &mut S, link: Link, tick: Duration) -> std::io::Result<Exit> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    let Link {
        mut events,
        commands,
        controls,
    } = link;
    let mut next_tick = Instant::now() + tick;
    let mut stats = TickStats::default();
    let mut period_start = Instant::now();
    let mut idle = Duration::ZERO;
    let mut next_report = period_start + REPORT_INTERVAL;
    let exit = loop {
        match controls.try_recv() {
            Ok(Control::Stop) | Err(TryRecvError::Disconnected) => break Exit::Stopped,
            Ok(Control::List) => {
                let players = service.list();
                crate::info!("{} player(s) online: {}", players.len(), players.join(", "));
                continue;
            }
            Ok(Control::Tps) => {
                log_stats(&stats);
                continue;
            }
            Ok(Control::Give {
                player,
                item,
                count,
            }) => {
                match service.give(&player, &item, count) {
                    Ok(done) => crate::info!("{done}"),
                    Err(problem) => crate::info!("give: {problem}"),
                }
                continue;
            }
            Ok(Control::SaveAll) => {
                service.save_all();
                continue;
            }
            Err(TryRecvError::Empty) => {}
        }
        let pending = !service.outbox().is_empty();
        let waited = Instant::now();
        let wake = wait(&runtime, &mut events, &commands, pending, next_tick);
        idle += waited.elapsed();
        match wake {
            Wake::Event(Some(event)) => {
                service.event(event, clock());
                for _ in 1..MAX_EVENTS_PER_WAKE {
                    match events.try_recv() {
                        Ok(event) => service.event(event, clock()),
                        Err(_) => break,
                    }
                }
            }
            Wake::Event(None) => break Exit::NetworkGone,
            Wake::Room | Wake::Deadline => {}
        }
        let now = Instant::now();
        if now >= next_tick {
            service.tick(clock());
            let done = Instant::now();
            let busy = done
                .saturating_duration_since(period_start)
                .saturating_sub(idle);
            stats.record(
                done.saturating_duration_since(now),
                busy,
                now.saturating_duration_since(next_tick),
            );
            period_start = done;
            idle = Duration::ZERO;
            if done >= next_report {
                log_stats(&stats);
                next_report = done + REPORT_INTERVAL;
            }
            next_tick += tick;
            if next_tick <= now {
                next_tick = now + tick;
            }
        }
        if service.outbox().flush(&commands) == Flush::Closed {
            break Exit::NetworkGone;
        }
    };
    if exit == Exit::Stopped {
        service.shutdown(clock());
        let flush_until = Instant::now() + SHUTDOWN_FLUSH;
        while service.outbox().flush(&commands) == Flush::Pending && Instant::now() < flush_until {
            if let Wake::Event(None) = wait(&runtime, &mut events, &commands, true, flush_until) {
                break;
            }
        }
        drain_for(&runtime, &mut events, SHUTDOWN_LINGER);
    }
    drop(commands);
    drain_for(&runtime, &mut events, NET_STOP_WAIT);
    Ok(exit)
}

fn log_stats(stats: &TickStats) {
    match stats.report() {
        Some(report) => crate::info!("{report}"),
        None => crate::info!("no tick yet"),
    }
}

enum Wake {
    Event(Option<NetEvent>),
    Room,
    Deadline,
}

fn wait(
    runtime: &tokio::runtime::Runtime,
    events: &mut mpsc::Receiver<NetEvent>,
    commands: &mpsc::Sender<NetCommand>,
    pending: bool,
    deadline: Instant,
) -> Wake {
    runtime.block_on(async {
        let mut event = pin!(events.recv());
        let mut room = pin!(commands.reserve());
        let mut sleep = pin!(tokio::time::sleep_until(tokio::time::Instant::from_std(
            deadline
        )));
        poll_fn(|cx| {
            if let Poll::Ready(event) = event.as_mut().poll(cx) {
                return Poll::Ready(Wake::Event(event));
            }
            if pending && room.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Wake::Room);
            }
            if sleep.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Wake::Deadline);
            }
            Poll::Pending
        })
        .await
    })
}

fn drain_for(
    runtime: &tokio::runtime::Runtime,
    events: &mut mpsc::Receiver<NetEvent>,
    duration: Duration,
) {
    runtime.block_on(async {
        let _ =
            tokio::time::timeout(duration, async { while events.recv().await.is_some() {} }).await;
    });
}
