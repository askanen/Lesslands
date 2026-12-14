#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::collections::VecDeque;
use std::sync::LazyLock;
use std::time::Duration;

use lesslands_guard::{Reason, Verdict};
use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::movement::CorrectPlayerMovePrediction;
use lesslands_proto::packets::player_auth_input::{InputFlag, InputFlags, PlayerAuthInput};
use lesslands_types::ChunkPos;
use lesslands_world::{BlockStates, FlatGenerator, Region};

use crate::movement::constants::PLAYER_HEIGHT_OFFSET;
use crate::movement::physics::{Body, Controls, step};
use crate::movement::testkit::input_for;
use crate::movement::world::{SolidBlocks, WorldView};
use crate::player::{InputContext, Player, PlayerConfig};

const GROUND: f32 = -60.0;

struct Field {
    region: Region,
    solids: SolidBlocks,
}

static FIELD: LazyLock<Field> = LazyLock::new(|| {
    let states = BlockStates::vanilla().unwrap();
    let generator = FlatGenerator::vanilla(&states).unwrap();
    let mut region = Region::whole_world(4096);
    for x in -4..=12 {
        for z in -4..=4 {
            region
                .load_or_generate(ChunkPos::new(x, z), &generator)
                .unwrap();
        }
    }
    Field {
        region,
        solids: SolidBlocks::from_states(&states),
    }
});

fn view() -> WorldView<'static> {
    WorldView::new(&FIELD.region, &FIELD.solids)
}

fn config(enforce: bool) -> PlayerConfig {
    let mut config = PlayerConfig::default();
    config.guard.movement.enforce = enforce;
    config
}

fn at(tick: u64) -> InputContext {
    InputContext {
        now: Duration::from_millis(50 * tick),
        server_tick: tick,
    }
}

fn sprint(t: u64) -> Controls {
    Controls {
        raw_move: Vec2 { x: 0.0, y: 1.0 },
        yaw: -90.0,
        sprint_start: t == 0,
        ..Controls::default()
    }
}

struct Client {
    body: Body,
    tick: u64,
    past: VecDeque<(u64, Body, Controls)>,
}

impl Client {
    fn apply(&mut self, c: &CorrectPlayerMovePrediction, world: &WorldView<'_>) {
        let Some(i) = self.past.iter().position(|(t, _, _)| *t == c.tick) else {
            return;
        };
        let (_, mut body, _) = self.past[i];
        let feet = Vec3 {
            x: c.position.x,
            y: c.position.y - PLAYER_HEIGHT_OFFSET,
            z: c.position.z,
        };
        body.bounds = Body::at_feet(feet).bounds;
        body.velocity = c.delta;
        body.on_ground = c.on_ground;
        self.past[i].1 = body;
        for j in i + 1..self.past.len() {
            let controls = self.past[j].2;
            step(&mut body, &controls, world);
            self.past[j].1 = body;
        }
        self.body = body;
    }
}

struct Run {
    corrections: usize,
    refusals: usize,
    kicked: Option<Verdict>,
    reports: usize,
}

fn run(rtt_ticks: u64, glitch: Option<(u64, f32)>, ticks: u64, enforce: bool) -> Run {
    run_with(rtt_ticks, glitch, ticks, enforce, true)
}

fn run_with(
    rtt_ticks: u64,
    glitch: Option<(u64, f32)>,
    ticks: u64,
    enforce: bool,
    announce_sprint: bool,
) -> Run {
    let view = view();
    let spawn = Vec3 {
        x: 0.5,
        y: GROUND,
        z: 0.5,
    };
    let mut player = Player::new(spawn, &config(enforce), Duration::ZERO);
    for i in 0..3u64 {
        let _ = player.guard_mut().latency.on_sample(
            Duration::from_secs(i),
            Duration::from_millis(50 * rtt_ticks),
        );
    }
    let mut client = Client {
        body: Body::at_feet(spawn),
        tick: 1000,
        past: VecDeque::new(),
    };
    let up = rtt_ticks / 2;
    let down = rtt_ticks - up;
    let mut to_server: VecDeque<(u64, PlayerAuthInput)> = VecDeque::new();
    let mut to_client: VecDeque<(u64, CorrectPlayerMovePrediction)> = VecDeque::new();
    client.tick += 1;
    let mut ack = input_for(&client.body, &Controls::default(), client.tick);
    ack.input_flags.insert(InputFlag::HandledTeleport);
    client
        .past
        .push_back((client.tick, client.body, Controls::default()));
    to_server.push_back((up, ack));
    let mut out = Run {
        corrections: 0,
        refusals: 0,
        kicked: None,
        reports: 0,
    };
    for now in 0..ticks {
        while to_client.front().is_some_and(|(at, _)| *at <= now) {
            let (_, c) = to_client.pop_front().unwrap();
            client.apply(&c, &view);
        }
        let c = sprint(now);
        step(&mut client.body, &c, &view);
        if let Some((at, dx)) = glitch
            && at == now
        {
            client.body.bounds = client.body.bounds.offset(Vec3 {
                x: dx,
                y: 0.0,
                z: 0.0,
            });
        }
        client.tick += 1;
        client.past.push_back((client.tick, client.body, c));
        if client.past.len() > 40 {
            client.past.pop_front();
        }
        let mut sent = input_for(&client.body, &c, client.tick);
        if !announce_sprint {
            sent.input_flags = InputFlags::default();
            sent.input_flags.insert(InputFlag::Sprinting);
        }
        to_server.push_back((now + up, sent));
        while to_server.front().is_some_and(|(at, _)| *at <= now) {
            let (_, i) = to_server.pop_front().unwrap();
            let o = player.handle_input(&i, at(now + 1), &view);
            out.refusals += usize::from(!o.verdict.is_accept());
            if let Some(c) = o.correction {
                out.corrections += 1;
                to_client.push_back((now + down, c));
            }
            if matches!(o.verdict, Verdict::Kick(_)) {
                out.kicked = Some(o.verdict);
                return out;
            }
        }
        let tick = player.on_server_tick(at(now + 1), &view);
        if matches!(tick.verdict, Verdict::Kick(_)) {
            out.kicked = Some(tick.verdict);
            return out;
        }
        out.reports += usize::from(player.guard_mut().movement.take_suppressed().is_some());
    }
    out
}

#[test]
fn audit_sim01_latency_alone_is_clean() {
    for rtt in [0, 4, 6, 10, 16] {
        let r = run(rtt, None, 400, true);
        assert_eq!(r.corrections, 0, "rtt {rtt}");
        assert_eq!(r.refusals, 0, "rtt {rtt}");
        assert!(r.kicked.is_none());
    }
}

#[test]
fn audit_sim01_one_glitch_never_cascades_into_a_kick() {
    for rtt in [0u64, 1, 2, 3, 4, 6, 8, 10, 16] {
        for glitch in [0.6f32, 0.75, 0.85, 1.5] {
            let r = run(rtt, Some((60, glitch)), 400, true);
            assert!(
                r.kicked.is_none(),
                "rtt {} ms, glitch {glitch}: {:?}",
                rtt * 50,
                r.kicked
            );
            assert!(
                r.corrections <= 2,
                "rtt {} ms, glitch {glitch}: {} corrections",
                rtt * 50,
                r.corrections
            );
        }
    }
}

#[test]
fn audit_sim02_one_divergence_is_counted_once() {
    for rtt in [0u64, 4, 10, 16] {
        let r = run(rtt, Some((60, 0.4)), 400, true);
        assert_eq!(r.corrections, 1, "rtt {} ms", rtt * 50);
        assert!(r.kicked.is_none());
    }
}

#[test]
fn audit_sim02_a_systematic_mismatch_is_only_logged_by_default() {
    for rtt in [0u64, 2, 6, 10] {
        let r = run_with(rtt, None, 2000, false, false);
        assert!(r.kicked.is_none(), "rtt {} ms", rtt * 50);
        assert!(r.corrections > 0);
    }
}

fn far_input(tick: u64) -> PlayerAuthInput {
    let far = Body::at_feet(Vec3 {
        x: 3.5,
        y: -40.0,
        z: 0.5,
    });
    input_for(&far, &Controls::default(), tick)
}

#[test]
fn audit_sim03_an_unacknowledged_teleport_is_resent_then_kicked() {
    let view = view();
    let high = Vec3 {
        x: 0.5,
        y: -40.0,
        z: 0.5,
    };
    let mut player = Player::new(high, &config(true), Duration::ZERO);
    let mut resent = Vec::new();
    let mut kicked = None;
    for t in 0..2000u64 {
        let o = player.handle_input(&far_input(1000 + t), at(t), &view);
        assert_eq!(o.verdict, Verdict::Accept);
        let tick = player.on_server_tick(at(t), &view);
        if tick.teleport.is_some() {
            resent.push(t);
        }
        if matches!(tick.verdict, Verdict::Kick(_)) {
            kicked = Some((t, tick.verdict));
            break;
        }
    }
    assert_eq!(resent, vec![40, 80, 120, 160]);
    assert_eq!(kicked, Some((200, Verdict::Kick(Reason::Teleport))));
}

#[test]
fn audit_sim03_in_log_mode_the_body_falls_once_the_teleport_expires() {
    let view = view();
    let high = Vec3 {
        x: 0.5,
        y: -40.0,
        z: 0.5,
    };
    let mut player = Player::new(high, &config(false), Duration::ZERO);
    let mut reports = 0;
    for t in 0..600u64 {
        let o = player.handle_input(&far_input(1000 + t), at(t), &view);
        assert!(!matches!(o.verdict, Verdict::Kick(_)));
        let tick = player.on_server_tick(at(t), &view);
        assert!(!matches!(tick.verdict, Verdict::Kick(_)));
        reports += usize::from(player.guard_mut().movement.take_suppressed().is_some());
    }
    assert!(!player.teleport_pending());
    assert!(reports >= 1);
    assert_eq!(player.feet().y, GROUND);
}

fn spawned_high() -> Player {
    let view = view();
    let high = Vec3 {
        x: 0.5,
        y: -40.0,
        z: 0.5,
    };
    let mut player = Player::new(high, &config(true), Duration::ZERO);
    let mut ack = input_for(&Body::at_feet(high), &Controls::default(), 1000);
    ack.input_flags.insert(InputFlag::HandledTeleport);
    assert!(player.handle_input(&ack, at(0), &view).verdict.is_accept());
    assert!(!player.teleport_pending());
    player
}

#[test]
fn a_silent_client_still_falls() {
    let view = view();
    let mut player = spawned_high();
    let lag = player.guard().movement.config().max_tick_lag;
    for t in 1..=lag {
        let tick = player.on_server_tick(at(t), &view);
        assert_eq!(tick.simulated, 0);
    }
    assert_eq!(player.feet().y, -40.0);
    let mut simulated = 0;
    for t in lag + 1..lag + 400 {
        let tick = player.on_server_tick(at(t), &view);
        assert!(tick.verdict.is_accept());
        simulated += tick.simulated;
    }
    assert_eq!(player.feet().y, GROUND);
    assert!(simulated >= 390, "{simulated} steps");
}

#[test]
fn a_slow_client_cannot_slow_its_body_down() {
    let view = view();
    let mut player = spawned_high();
    let lag = player.guard().movement.config().max_tick_lag;
    let mut client = Body::at_feet(Vec3 {
        x: 0.5,
        y: -40.0,
        z: 0.5,
    });
    let mut tick = 1000u64;
    for t in 1..=1200u64 {
        if t % 2 == 0 {
            step(&mut client, &Controls::default(), &view);
            tick += 1;
            let o = player.handle_input(
                &input_for(&client, &Controls::default(), tick),
                at(t),
                &view,
            );
            assert!(
                !matches!(o.verdict, Verdict::Kick(_)),
                "tick {t}: {:?}",
                o.verdict
            );
        }
        let out = player.on_server_tick(at(t), &view);
        assert!(!matches!(out.verdict, Verdict::Kick(_)));
        assert!(
            player.guard().movement.steps() + lag + 1 >= t,
            "server tick {t}: {} steps",
            player.guard().movement.steps()
        );
    }
    assert_eq!(player.feet().y, GROUND);
}

#[test]
fn a_backlog_after_a_long_stall_is_replayed_or_dropped_without_a_kick() {
    let view = view();
    for stall in [60u64, 140, 400] {
        let mut player = spawned_high();
        let mut client = Body::at_feet(Vec3 {
            x: 0.5,
            y: -40.0,
            z: 0.5,
        });
        let mut tick = 1000u64;
        let mut backlog = Vec::new();
        for t in 1..=stall {
            step(&mut client, &Controls::default(), &view);
            tick += 1;
            backlog.push(input_for(&client, &Controls::default(), tick));
            let out = player.on_server_tick(at(t), &view);
            assert!(out.verdict.is_accept());
        }
        for input in &backlog {
            let o = player.handle_input(input, at(stall), &view);
            assert!(
                matches!(
                    o.verdict,
                    Verdict::Accept | Verdict::Drop(Reason::TickReplayed)
                ),
                "stall {stall}: {:?}",
                o.verdict
            );
        }
        for t in stall + 1..stall + 40 {
            step(&mut client, &Controls::default(), &view);
            tick += 1;
            let o = player.handle_input(
                &input_for(&client, &Controls::default(), tick),
                at(t),
                &view,
            );
            assert!(!matches!(o.verdict, Verdict::Kick(_)), "stall {stall}");
            let _ = player.on_server_tick(at(t), &view);
        }
        assert_eq!(player.feet().y, GROUND, "stall {stall}");
    }
}
