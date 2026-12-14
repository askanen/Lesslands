use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::player_auth_input::{
    InputFlag, InputFlags, InputMode, InteractionModel, PlayMode,
};
use lesslands_proto::packets::{PlayerAuthInput, RequestChunkRadius};

use crate::args::Options;
use crate::authority::{Authority, Player};
use crate::client::Client;
use crate::http::{self, Reply};
use crate::util::Rng;

pub const LEGIT_SEED: u64 = 999_999;
pub const RADIUS_EVERY: Duration = Duration::from_secs(1);
pub const STATUS_EVERY: Duration = Duration::from_secs(2);

pub fn input(position: Vec3, tick: u64, flags: InputFlags) -> PlayerAuthInput {
    PlayerAuthInput {
        pitch: 0.0,
        yaw: 0.0,
        position,
        move_vector: Vec2 { x: 0.0, y: 0.0 },
        head_yaw: 0.0,
        input_flags: flags,
        input_mode: InputMode::Mouse,
        play_mode: PlayMode::Normal,
        interaction_model: InteractionModel::Crosshair,
        interact_pitch: 0.0,
        interact_yaw: 0.0,
        tick,
        delta: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        item_interaction: None,
        item_stack_request: None,
        block_actions: None,
        vehicle_rotation: None,
        client_predicted_vehicle: None,
        analogue_move_vector: Vec2 { x: 0.0, y: 0.0 },
        camera_orientation: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        raw_move_vector: Vec2 { x: 0.0, y: 0.0 },
    }
}

#[derive(Debug, Default)]
pub struct LegitReport {
    pub joined_after: Option<Duration>,
    pub join_errors: Vec<String>,
    pub ending: Option<String>,
    pub messages: u64,
    pub probes: u64,
    pub corrections: u64,
    pub max_gap: Duration,
    pub rtts: Vec<Duration>,
    pub radius_lost: u64,
    pub status_ok: u64,
    pub status_failed: Vec<String>,
}

impl LegitReport {
    pub fn print(&self) {
        println!("legitimate client:");
        match self.joined_after {
            Some(t) => println!(
                "  joined after                                 {} ms",
                t.as_millis()
            ),
            None => println!("  never joined"),
        }
        for e in self.join_errors.iter().take(5) {
            println!("  join attempt failed: {e}");
        }
        println!(
            "  at the end                                   {}",
            self.ending.as_deref().unwrap_or("still connected")
        );
        println!(
            "  game messages received                       {}",
            self.messages
        );
        println!(
            "  latency probes answered                      {}",
            self.probes
        );
        println!(
            "  movement corrections                         {}",
            self.corrections
        );
        println!(
            "  longest silence from the server              {} ms",
            self.max_gap.as_millis()
        );
        let mut rtts = self.rtts.clone();
        rtts.sort_unstable();
        let at = |p: usize| {
            let rank = (rtts.len() * p).div_ceil(100).max(1) - 1;
            rtts.get(rank).map_or(0, Duration::as_millis)
        };
        println!(
            "  chunk radius round trips                     {} (p50 {} ms, p99 {} ms, max {} ms, unanswered {})",
            rtts.len(),
            at(50),
            at(99),
            rtts.last().map_or(0, Duration::as_millis),
            self.radius_lost
        );
        println!(
            "  GET /v1/join from its address                {} served, {} failed",
            self.status_ok,
            self.status_failed.len()
        );
        for e in self.status_failed.iter().take(5) {
            println!("  status request failed: {e}");
        }
    }

    pub fn served(&self) -> bool {
        self.joined_after.is_some()
            && self.ending.is_none()
            && self.radius_lost <= 1
            && self.status_failed.is_empty()
    }
}

pub fn spawn(
    opts: &Options,
    stop: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
) -> std::io::Result<JoinHandle<LegitReport>> {
    let opts = opts.clone();
    std::thread::Builder::new()
        .name("legit".into())
        .spawn(move || {
            let prober = {
                let (opts, stop) = (opts.clone(), Arc::clone(&stop));
                std::thread::Builder::new()
                    .name("legit-status".into())
                    .spawn(move || probe_status(&opts, &stop))
                    .ok()
            };
            let mut report = run(&opts, &stop, &ready);
            if let Some((ok, failed)) = prober.and_then(|p| p.join().ok()) {
                report.status_ok = ok;
                report.status_failed = failed;
            }
            report
        })
}

fn probe_status(opts: &Options, stop: &AtomicBool) -> (u64, Vec<String>) {
    let mut ok = 0;
    let mut failed = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        match http::blocking_exchange(
            opts.legit_source,
            opts.signaling(),
            http::STATUS,
            Duration::from_secs(3),
        ) {
            Reply::Status(200, _) => ok += 1,
            other => failed.push(format!(
                "{} after {} ms",
                other.label(),
                started.elapsed().as_millis()
            )),
        }
        let next = started + STATUS_EVERY;
        while !stop.load(Ordering::Relaxed) && Instant::now() < next {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    (ok, failed)
}

fn run(opts: &Options, stop: &AtomicBool, ready: &AtomicBool) -> LegitReport {
    let mut report = LegitReport::default();
    let started = Instant::now();
    let mut rng = Rng::seeded(LEGIT_SEED);
    let (authority, player) = match (Authority::new(), Player::new(LEGIT_SEED)) {
        (Ok(a), Ok(p)) => (a, p),
        _ => {
            report
                .join_errors
                .push("cannot build the test identity".into());
            return report;
        }
    };
    let mut client = loop {
        if stop.load(Ordering::Relaxed) {
            return report;
        }
        let joined = Client::join(
            &authority,
            &player,
            opts.legit_source,
            opts.signaling(),
            opts.udp(),
            &mut rng,
        )
        .and_then(|mut c| c.spawn(&authority, &player).map(|()| c));
        match joined {
            Ok(c) => break c,
            Err(e) => {
                report.join_errors.push(e.to_string());
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    };
    report.joined_after = Some(started.elapsed());
    ready.store(true, Ordering::Relaxed);
    let position = client.position.unwrap_or(Vec3 {
        x: 0.5,
        y: 0.0,
        z: 0.5,
    });
    let mut tick = 0u64;
    let mut next_input = Instant::now();
    let mut next_radius = Instant::now() + RADIUS_EVERY;
    let mut flags = InputFlags::default();
    flags.insert(InputFlag::HandledTeleport);
    while !stop.load(Ordering::Relaxed) && client.alive() {
        let now = Instant::now();
        report.max_gap = report
            .max_gap
            .max(now.saturating_duration_since(client.last_message));
        if now >= next_input {
            tick += 1;
            let _ = client.send(&[input(position, tick, flags).into()]);
            flags = InputFlags::default();
            next_input += Duration::from_millis(50);
        }
        if now >= next_radius {
            if client.radius_sent.is_some() {
                report.radius_lost += 1;
            }
            client.radius_sent = Some(Instant::now());
            let _ = client.send(&[RequestChunkRadius {
                chunk_radius: 4,
                max_chunk_radius: 4,
            }
            .into()]);
            next_radius += RADIUS_EVERY;
        }
        client.step(Duration::from_millis(5));
    }
    report.ending = client.ending.as_ref().map(ToString::to_string);
    report.messages = client.messages;
    report.probes = client.probes;
    report.corrections = client.corrections;
    report.rtts = std::mem::take(&mut client.radius_rtts);
    report
}
