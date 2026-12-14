#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::time::Duration;

use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::player_auth_input::{
    InputFlag, InputFlags, InputMode, InteractionModel, PlayMode, PlayerAuthInput,
};
use proptest::prelude::*;
use proptest::test_runner::Config;

use crate::budget::Budgets;
use crate::config::{
    BlockConfig, BudgetConfig, CLIENT_TICK, GuardConfig, LatencyConfig, MAX_TRACKED_ACCOUNTS,
    MovementConfig, RecidivismConfig,
};
use crate::latency::{LatencyTracker, Recidivism};
use crate::movement::{MoveContext, MovementGuard, all_finite};
use crate::player::PlayerGuard;
use crate::verdict::{Reason, Verdict};
use crate::window::{EventWindow, TokenBucket, WINDOW_CAPACITY};

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

fn duration() -> impl Strategy<Value = Duration> {
    prop_oneof![
        3 => (0u64..120_000).prop_map(Duration::from_millis),
        2 => (any::<u64>(), 0u32..1_000_000_000).prop_map(|(s, n)| Duration::new(s, n)),
        1 => Just(Duration::MAX),
        1 => Just(Duration::ZERO),
    ]
}

fn small_duration() -> impl Strategy<Value = Duration> {
    (0u64..400_000).prop_map(Duration::from_micros)
}

fn reason() -> impl Strategy<Value = Reason> {
    prop::sample::select(vec![
        Reason::PacketRate,
        Reason::ChunkRequests,
        Reason::ActionsPerTick,
        Reason::LatencySpikes,
        Reason::NonFinite,
        Reason::OutOfRange,
        Reason::Speed,
        Reason::Flight,
        Reason::Teleport,
        Reason::TickReplayed,
        Reason::TickAhead,
        Reason::Corrections,
        Reason::Malformed,
        Reason::InflatedBytes,
        Reason::LifeState,
    ])
}

fn verdict() -> impl Strategy<Value = Verdict> {
    prop_oneof![
        Just(Verdict::Accept),
        reason().prop_map(Verdict::Drop),
        reason().prop_map(Verdict::Rollback),
        reason().prop_map(Verdict::Kick),
        (reason(), duration()).prop_map(|(r, d)| Verdict::Block(r, d)),
    ]
}

fn xuid() -> impl Strategy<Value = u64> {
    prop_oneof![any::<u64>(), 0u64..8]
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn worst_is_associative(a in verdict(), b in verdict(), c in verdict()) {
        prop_assert_eq!(a.worst(b).worst(c), a.worst(b.worst(c)));
    }

    #[test]
    fn worst_is_commutative_on_severity_and_exactly_when_unambiguous(a in verdict(), b in verdict()) {
        prop_assert_eq!(a.worst(b).severity(), b.worst(a).severity());
        if a.severity() != b.severity() || a == b {
            prop_assert_eq!(a.worst(b), b.worst(a));
        } else {
            prop_assert_eq!(a.worst(b), a);
            prop_assert_eq!(b.worst(a), b);
        }
    }

    #[test]
    fn worst_is_idempotent_has_accept_as_identity_and_picks_an_operand(a in verdict(), b in verdict()) {
        prop_assert_eq!(a.worst(a), a);
        prop_assert_eq!(a.worst(Verdict::Accept), a);
        prop_assert_eq!(Verdict::Accept.worst(a), a);
        let w = a.worst(b);
        prop_assert!(w == a || w == b);
        prop_assert_eq!(w.severity(), a.severity().max(b.severity()));
    }

    #[test]
    fn worst_of_a_sequence_is_its_most_severe_first_element(items in prop::collection::vec(verdict(), 0..12)) {
        let folded = items.iter().copied().fold(Verdict::Accept, Verdict::worst);
        let top = items.iter().map(|v| v.severity()).max().unwrap_or(0);
        prop_assert_eq!(folded.severity(), top);
        let first = items.iter().copied().find(|v| v.severity() == top).unwrap_or(Verdict::Accept);
        prop_assert_eq!(folded, first);
        let reversed = items.iter().rev().copied().fold(Verdict::Accept, Verdict::worst);
        prop_assert_eq!(reversed.severity(), top);
    }

    #[test]
    fn verdict_accessors_are_consistent(v in verdict()) {
        prop_assert_eq!(v.is_accept(), v.severity() == 0);
        prop_assert_eq!(v.reason().is_none(), v.is_accept());
        prop_assert!(v.severity() <= 4);
    }
}

fn model_count(times: &[Duration], now: Duration, window: Duration) -> u32 {
    times
        .iter()
        .rev()
        .take(WINDOW_CAPACITY)
        .filter(|t| now.saturating_sub(**t) <= window)
        .count() as u32
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn event_window_matches_a_naive_model_on_any_timings(
        events in prop::collection::vec((duration(), duration()), 0..100),
        probes in prop::collection::vec((duration(), duration()), 0..6),
        clear_at in proptest::option::of(0usize..100),
    ) {
        let mut w = EventWindow::new();
        let mut times: Vec<Duration> = Vec::new();
        for (i, (now, window)) in events.iter().enumerate() {
            if clear_at == Some(i) {
                w.clear();
                times.clear();
            }
            times.push(*now);
            let counted = w.record(*now, *window);
            prop_assert_eq!(counted, model_count(&times, *now, *window));
            prop_assert!(counted >= 1 && counted as usize <= WINDOW_CAPACITY);
        }
        for (now, window) in probes {
            prop_assert_eq!(w.count(now, window), model_count(&times, now, window));
        }
    }

    #[test]
    fn event_window_counts_never_exceed_its_capacity(
        count in 0usize..200,
        step in 0u64..5,
    ) {
        let mut w = EventWindow::new();
        let window = Duration::from_secs(3600);
        let mut last = 0;
        for i in 0..count {
            last = w.record(Duration::from_millis(i as u64 * step), window);
        }
        prop_assert_eq!(last as usize, count.min(WINDOW_CAPACITY));
    }

    #[test]
    fn token_buckets_never_grant_more_than_burst_plus_refill(
        rate in prop_oneof![0u32..50, any::<u32>()],
        burst in prop_oneof![0u32..50, any::<u32>()],
        start in duration(),
        takes in prop::collection::vec((duration(), prop_oneof![0u32..4, any::<u32>()]), 0..60),
    ) {
        let mut bucket = TokenBucket::new(rate, burst, start);
        let mut granted: u128 = 0;
        let mut horizon = start;
        for (now, count) in takes {
            horizon = horizon.max(now);
            if bucket.take(now, count) {
                granted += u128::from(count);
            }
            let elapsed = horizon.saturating_sub(start).as_nanos();
            let allowance = u128::from(burst) * 1_000_000_000 + elapsed * u128::from(rate);
            prop_assert!(granted * 1_000_000_000 <= allowance);
        }
    }

    #[test]
    fn token_buckets_start_full_and_refill_at_their_rate(
        rate in 1u32..1000,
        burst in 1u32..500,
        start in small_duration(),
    ) {
        let mut b = TokenBucket::new(rate, burst, start);
        prop_assert!(b.take(start, burst));
        prop_assert!(!b.take(start, 1));
        let one_token = Duration::from_nanos(1_000_000_000u64.div_ceil(u64::from(rate)));
        prop_assert!(b.take(start + one_token, 1));
        prop_assert!(!b.take(start + one_token, 1));
        let long = start + Duration::from_secs(u64::from(burst) / u64::from(rate) + 2);
        prop_assert!(b.take(long, burst));
        prop_assert!(!b.take(long, 1));
    }
}

fn budget_config() -> impl Strategy<Value = BudgetConfig> {
    (
        prop_oneof![0u32..300, any::<u32>()],
        prop_oneof![0u32..300, any::<u32>()],
        prop_oneof![0u32..300, any::<u32>()],
        prop_oneof![0u32..300, any::<u32>()],
        prop_oneof![0u32..80, any::<u32>()],
        (duration(), duration(), prop_oneof![0u32..12, any::<u32>()]),
        (any::<u32>(), any::<u32>()),
    )
        .prop_map(|(a, b, c, d, e, (f, g, h), (i, j))| BudgetConfig {
            packets_per_second: a,
            packet_burst: b,
            chunk_requests_per_second: c,
            chunk_request_burst: d,
            actions_per_tick: e,
            inflate_bytes_per_second: i,
            inflate_burst_bytes: j,
            strike_interval: f,
            strike_window: g,
            strikes_to_kick: h,
        })
}

#[derive(Debug, Clone, Copy)]
enum BudgetOp {
    Packet,
    Chunks(u32),
    Actions(u64, u32),
    Inflate(u64),
    Malformed,
}

fn budget_op() -> impl Strategy<Value = BudgetOp> {
    prop_oneof![
        Just(BudgetOp::Packet),
        prop_oneof![0u32..80, any::<u32>()].prop_map(BudgetOp::Chunks),
        (0u64..4, prop_oneof![0u32..40, any::<u32>()]).prop_map(|(t, c)| BudgetOp::Actions(t, c)),
        prop_oneof![0u64..4_000_000, any::<u64>()].prop_map(BudgetOp::Inflate),
        Just(BudgetOp::Malformed),
    ]
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn budgets_never_panic_and_a_kick_is_final(
        cfg in budget_config(),
        start in duration(),
        ops in prop::collection::vec((budget_op(), duration()), 0..120),
    ) {
        let mut budgets = Budgets::new(&cfg, start);
        let sane = cfg.sanitized();
        let mut kicked: Option<Verdict> = None;
        let mut current_tick: Option<u64> = None;
        let mut tick_total = 0u64;
        let mut overruns = 0u32;
        for (op, now) in ops {
            if let (None, BudgetOp::Actions(tick, _)) = (kicked, op)
                && current_tick != Some(tick)
            {
                current_tick = Some(tick);
                tick_total = 0;
            }
            let v = match op {
                BudgetOp::Packet => budgets.on_packet(now),
                BudgetOp::Chunks(n) => budgets.on_chunk_requests(now, n),
                BudgetOp::Actions(tick, n) => {
                    let v = budgets.on_actions(now, tick, n);
                    if v.is_accept() {
                        tick_total += u64::from(n);
                        prop_assert!(tick_total <= u64::from(sane.actions_per_tick));
                    }
                    v
                }
                BudgetOp::Inflate(n) => {
                    let v = budgets.on_inflate(now, n);
                    if v.is_accept() {
                        prop_assert!(n <= u64::from(sane.inflate_burst_bytes));
                        budgets.spend_inflate(now, n);
                    }
                    v
                }
                BudgetOp::Malformed => {
                    let v = budgets.on_malformed(now);
                    prop_assert!(!v.is_accept());
                    v
                }
            };
            if let Some(k) = kicked {
                prop_assert_eq!(v, k);
            }
            match v {
                Verdict::Accept => {}
                Verdict::Rollback(r) | Verdict::Kick(r) => {
                    overruns += 1;
                    let expected = match op {
                        BudgetOp::Packet => Reason::PacketRate,
                        BudgetOp::Chunks(_) => Reason::ChunkRequests,
                        BudgetOp::Actions(..) => Reason::ActionsPerTick,
                        BudgetOp::Inflate(_) => Reason::InflatedBytes,
                        BudgetOp::Malformed => Reason::Malformed,
                    };
                    if kicked.is_none() {
                        prop_assert_eq!(r, expected);
                    }
                    if let Verdict::Kick(_) = v {
                        kicked.get_or_insert(v);
                    }
                }
                other => prop_assert!(false, "unexpected {:?}", other),
            }
        }
        prop_assert!(kicked.is_none() || overruns >= 1);
    }

    #[test]
    fn budgets_accept_traffic_at_the_configured_rate(
        packets_per_second in 1u32..400,
        seconds in 1u64..6,
        offset in (0u64..1_000_000_000).prop_map(Duration::from_secs),
    ) {
        let cfg = BudgetConfig {
            packets_per_second,
            packet_burst: packets_per_second,
            ..BudgetConfig::default()
        };
        let mut budgets = Budgets::new(&cfg, offset);
        let interval = Duration::from_nanos(1_000_000_000u64.div_ceil(u64::from(packets_per_second)));
        let mut now = offset;
        for _ in 0..u64::from(packets_per_second) * seconds {
            prop_assert_eq!(budgets.on_packet(now), Verdict::Accept);
            now = now.saturating_add(interval);
        }
    }

    #[test]
    fn actions_within_the_per_tick_cap_are_accepted_and_reset_each_tick(
        cap in 1u32..64,
        ticks in 1u64..10,
    ) {
        let cfg = BudgetConfig { actions_per_tick: cap, ..BudgetConfig::default() };
        let mut budgets = Budgets::new(&cfg, Duration::ZERO);
        for tick in 0..ticks {
            let now = Duration::from_millis(tick * 50);
            prop_assert_eq!(budgets.on_actions(now, tick, cap), Verdict::Accept);
            prop_assert_eq!(budgets.on_actions(now, tick, 1), Verdict::Rollback(Reason::ActionsPerTick));
        }
    }

    #[test]
    fn sustained_flooding_always_ends_in_a_kick(
        pps in 1u32..200,
        gap_ms in 250u64..2000,
    ) {
        let cfg = BudgetConfig { packets_per_second: pps, packet_burst: pps, ..BudgetConfig::default() };
        let mut budgets = Budgets::new(&cfg, Duration::ZERO);
        let mut now = Duration::ZERO;
        for _ in 0..pps {
            let _ = budgets.on_packet(now);
        }
        let mut kicked = false;
        for _ in 0..40 {
            now += Duration::from_millis(gap_ms.min(250));
            for _ in 0..pps {
                if matches!(budgets.on_packet(now), Verdict::Kick(_)) {
                    kicked = true;
                }
            }
        }
        prop_assert!(kicked);
    }
}

fn latency_config() -> impl Strategy<Value = LatencyConfig> {
    (
        duration(),
        duration(),
        duration(),
        prop_oneof![0u32..14, any::<u32>()],
    )
        .prop_map(|(spike, ceiling, window, spikes_to_kick)| LatencyConfig {
            spike,
            ceiling,
            window,
            spikes_to_kick,
        })
}

fn recidivism_config() -> impl Strategy<Value = RecidivismConfig> {
    (
        prop_oneof![0u32..8, any::<u32>()],
        duration(),
        duration(),
        prop_oneof![0usize..10, any::<usize>()],
    )
        .prop_map(
            |(kicks_to_block, memory, block_duration, tracked_accounts)| RecidivismConfig {
                kicks_to_block,
                memory,
                block_duration,
                tracked_accounts,
            },
        )
}

fn movement_config() -> impl Strategy<Value = MovementConfig> {
    let f = prop_oneof![
        2 => any::<u32>().prop_map(f32::from_bits),
        2 => -5.0f32..5.0,
        1 => Just(f32::NAN),
        1 => Just(f32::INFINITY),
        1 => Just(0.0f32),
    ];
    (
        prop::array::uniform5(f),
        (any::<u64>(), any::<u64>(), any::<u64>()),
        (duration(), prop_oneof![0u32..14, any::<u32>()]),
        (duration(), prop_oneof![0u32..30, any::<u32>()]),
        (any::<bool>(), any::<u64>(), duration(), duration()),
    )
        .prop_map(
            |(fl, (ahead, lag, gap), (sw, sk), (cw, ck), (enforce, grace, resend, timeout))| {
                MovementConfig {
                    enforce,
                    max_horizontal_speed: fl[0],
                    max_teleport_distance: fl[1],
                    max_abs_coordinate: fl[2],
                    move_vector_limit: fl[3],
                    pitch_limit: fl[4],
                    max_ticks_ahead: ahead,
                    max_tick_lag: lag,
                    max_tick_gap: gap,
                    strike_window: sw,
                    strikes_to_kick: sk,
                    correction_window: cw,
                    corrections_to_kick: ck,
                    correction_grace_ticks: grace,
                    teleport_resend: resend,
                    teleport_timeout: timeout,
                }
            },
        )
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn sanitizing_configs_is_idempotent_and_bounded(
        budgets in budget_config(),
        latency in latency_config(),
        recidivism in recidivism_config(),
        movement in movement_config(),
        reach in any::<f32>(),
        creative_reach in any::<f32>(),
    ) {
        let blocks = BlockConfig { reach, creative_reach };
        let cfg = GuardConfig { budgets, latency, recidivism, movement, blocks };
        let once = cfg.sanitized();
        prop_assert_eq!(once.blocks, once.blocks.sanitized());
        for v in [once.blocks.reach, once.blocks.creative_reach] {
            prop_assert!(v.is_finite() && v > 0.0);
        }
        prop_assert_eq!(once.budgets, once.budgets.sanitized());
        prop_assert_eq!(once.latency, once.latency.sanitized());
        prop_assert_eq!(once.recidivism, once.recidivism.sanitized());
        let m = once.movement;
        prop_assert_eq!(m.sanitized().max_tick_gap, m.max_tick_gap);
        prop_assert_eq!(m.sanitized().max_horizontal_speed, m.max_horizontal_speed);
        for v in [m.max_horizontal_speed, m.max_teleport_distance, m.max_abs_coordinate, m.move_vector_limit, m.pitch_limit] {
            prop_assert!(v.is_finite() && v > 0.0);
        }
        prop_assert!(once.budgets.packets_per_second >= 1 && once.budgets.packet_burst >= 1);
        prop_assert!((1..=WINDOW_CAPACITY as u32).contains(&once.budgets.strikes_to_kick));
        prop_assert!((1..=WINDOW_CAPACITY as u32).contains(&m.strikes_to_kick));
        prop_assert!((1..=WINDOW_CAPACITY as u32).contains(&m.corrections_to_kick));
        prop_assert!((5..=10).contains(&once.latency.spikes_to_kick));
        prop_assert!((1..=MAX_TRACKED_ACCOUNTS).contains(&once.recidivism.tracked_accounts));
        prop_assert!(m.teleport_timeout >= m.teleport_resend);
        prop_assert!(once.budgets.inflate_burst_bytes >= crate::config::MIN_INFLATE_BYTES);
        prop_assert!(once.recidivism.kicks_to_block >= 1);
    }

    #[test]
    fn latency_tracker_never_panics_and_a_kick_is_final(
        cfg in latency_config(),
        samples in prop::collection::vec((duration(), duration()), 0..80),
    ) {
        let sane = cfg.sanitized();
        let mut tracker = LatencyTracker::new(&cfg);
        let mut kicked = false;
        let mut spikes = 0u32;
        for (now, rtt) in samples {
            let v = tracker.on_sample(now, rtt);
            prop_assert!(tracker.spikes(now) as usize <= WINDOW_CAPACITY);
            if kicked {
                prop_assert_eq!(v, Verdict::Kick(Reason::LatencySpikes));
                continue;
            }
            if rtt <= sane.spike && rtt <= sane.ceiling {
                prop_assert_eq!(v, Verdict::Accept);
            } else {
                spikes += 1;
            }
            match v {
                Verdict::Accept => {}
                Verdict::Kick(Reason::LatencySpikes) => {
                    prop_assert!(spikes >= sane.spikes_to_kick);
                    kicked = true;
                }
                other => prop_assert!(false, "unexpected {:?}", other),
            }
        }
    }

    #[test]
    fn latency_tracker_tolerates_isolated_spikes(
        spacing_secs in 61u64..600,
        count in 1usize..40,
    ) {
        let mut tracker = LatencyTracker::new(&LatencyConfig::default());
        for i in 0..count {
            let now = Duration::from_secs(i as u64 * spacing_secs);
            prop_assert_eq!(tracker.on_sample(now, Duration::from_secs(2)), Verdict::Accept);
        }
    }

    #[test]
    fn recidivism_never_panics_and_blocks_are_consistent(
        cfg in recidivism_config(),
        events in prop::collection::vec((xuid(), duration(), verdict()), 0..120),
    ) {
        let sane = cfg.sanitized();
        let mut r = Recidivism::new(&cfg);
        for (addr, now, v) in events {
            let out = r.on_kick(addr, now, v);
            prop_assert!(r.tracked() <= sane.tracked_accounts);
            match v {
                Verdict::Kick(reason) => match out {
                    Verdict::Kick(again) => prop_assert_eq!(again, reason),
                    Verdict::Block(again, length) => {
                        prop_assert_eq!(again, reason);
                        prop_assert_eq!(length, sane.block_duration);
                        let left = r.blocked_for(addr, now);
                        prop_assert!(left.is_none_or(|l| l <= sane.block_duration));
                        prop_assert!(now.checked_add(sane.block_duration).is_none() || left.is_some());
                    }
                    other => prop_assert!(false, "unexpected {:?}", other),
                },
                other => prop_assert_eq!(out, other),
            }
        }
    }

    #[test]
    fn repeated_kicks_on_one_account_block_it_and_the_block_expires(
        kicks_to_block in 1u32..6,
        account in any::<u64>(),
        start in small_duration(),
    ) {
        let cfg = RecidivismConfig { kicks_to_block, ..RecidivismConfig::default() };
        let mut r = Recidivism::new(&cfg);
        let kick = Verdict::Kick(Reason::Speed);
        let mut now = start;
        for i in 0..kicks_to_block {
            let out = r.on_kick(account, now, kick);
            if i + 1 == kicks_to_block {
                prop_assert_eq!(out, Verdict::Block(Reason::Speed, cfg.block_duration));
            } else {
                prop_assert_eq!(out, kick);
            }
            now += Duration::from_secs(1);
        }
        prop_assert!(r.blocked_for(account, now).is_some());
        let later = now + cfg.block_duration;
        prop_assert!(r.blocked_for(account, later).is_none());
        prop_assert!(r.blocked_for(account ^ 1, now).is_none());
    }

    #[test]
    fn self_inflicted_kicks_never_block(
        account in any::<u64>(),
        reasons in prop::collection::vec(prop::sample::select(vec![
            Reason::LatencySpikes, Reason::Corrections, Reason::TickAhead, Reason::TickReplayed,
        ]), 0..60),
    ) {
        let mut r = Recidivism::new(&RecidivismConfig { kicks_to_block: 1, ..RecidivismConfig::default() });
        for (i, reason) in reasons.into_iter().enumerate() {
            let now = Duration::from_secs(i as u64);
            prop_assert_eq!(r.on_kick(account, now, Verdict::Kick(reason)), Verdict::Kick(reason));
            prop_assert!(r.blocked_for(account, now).is_none());
        }
    }
}

fn any_f32() -> impl Strategy<Value = f32> {
    prop_oneof![
        4 => -4.0f32..4.0,
        2 => -100.0f32..100.0,
        2 => any::<u32>().prop_map(f32::from_bits),
        1 => Just(f32::NAN),
        1 => Just(f32::INFINITY),
        1 => Just(f32::NEG_INFINITY),
        1 => Just(f32::MAX),
    ]
}

fn vec3() -> impl Strategy<Value = Vec3> {
    (any_f32(), any_f32(), any_f32()).prop_map(|(x, y, z)| Vec3 { x, y, z })
}

fn vec2() -> impl Strategy<Value = Vec2> {
    (any_f32(), any_f32()).prop_map(|(x, y)| Vec2 { x, y })
}

fn finite_vec2() -> impl Strategy<Value = Vec2> {
    (-1.2f32..1.2, -1.2f32..1.2).prop_map(|(x, y)| Vec2 { x, y })
}

fn input(tick: u64, position: Vec3, pitch: f32, mv: Vec2, flying: bool) -> PlayerAuthInput {
    let mut flags = InputFlags::default();
    if flying {
        flags.insert(InputFlag::StartFlying);
    }
    PlayerAuthInput {
        pitch,
        yaw: 0.0,
        position,
        move_vector: mv,
        head_yaw: 0.0,
        input_flags: flags,
        input_mode: InputMode::Mouse,
        play_mode: PlayMode::Normal,
        interaction_model: InteractionModel::Crosshair,
        interact_pitch: 0.0,
        interact_yaw: 0.0,
        tick,
        delta: Vec3::default(),
        item_interaction: None,
        item_stack_request: None,
        block_actions: None,
        vehicle_rotation: None,
        client_predicted_vehicle: None,
        analogue_move_vector: Vec2::default(),
        camera_orientation: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        raw_move_vector: mv,
    }
}

fn tick() -> impl Strategy<Value = u64> {
    prop_oneof![0u64..60, any::<u64>(), Just(u64::MAX), Just(0)]
}

#[derive(Debug, Clone)]
struct Step {
    tick: u64,
    position: Vec3,
    pitch: f32,
    mv: Vec2,
    flying: bool,
    now: Duration,
    server: Vec3,
    may_fly: bool,
    teleport_pending: bool,
    correction: bool,
}

fn step_strategy(sane: bool) -> impl Strategy<Value = Step> {
    let position = if sane {
        (-20.0f32..20.0, 0.0f32..20.0, -20.0f32..20.0)
            .prop_map(|(x, y, z)| Vec3 { x, y, z })
            .boxed()
    } else {
        vec3().boxed()
    };
    let server = if sane {
        (-20.0f32..20.0, 0.0f32..20.0, -20.0f32..20.0)
            .prop_map(|(x, y, z)| Vec3 { x, y, z })
            .boxed()
    } else {
        vec3()
            .prop_map(|v| Vec3 {
                x: if v.x.is_finite() { v.x } else { 0.0 },
                y: if v.y.is_finite() { v.y } else { 0.0 },
                z: if v.z.is_finite() { v.z } else { 0.0 },
            })
            .boxed()
    };
    let mv = if sane {
        finite_vec2().boxed()
    } else {
        vec2().boxed()
    };
    let pitch = if sane {
        (-95.0f32..95.0).boxed()
    } else {
        any_f32().boxed()
    };
    (
        tick(),
        position,
        pitch,
        mv,
        any::<bool>(),
        duration(),
        server,
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(
                tick,
                position,
                pitch,
                mv,
                flying,
                now,
                server,
                may_fly,
                teleport_pending,
                correction,
            )| Step {
                tick,
                position,
                pitch,
                mv,
                flying,
                now,
                server,
                may_fly,
                teleport_pending,
                correction,
            },
        )
}

fn run_movement(cfg: &MovementConfig, steps: &[Step]) -> Result<(), TestCaseError> {
    let sane = cfg.sanitized();
    let mut guard = MovementGuard::new(cfg);
    let mut kicked: Option<Reason> = None;
    let mut last_tick: Option<u64> = None;
    for s in steps {
        if s.correction {
            let v = guard.on_correction(s.now);
            if let Some(k) = kicked {
                prop_assert_eq!(v, Verdict::Kick(k));
            }
            if let Verdict::Kick(r) = v {
                kicked.get_or_insert(r);
            }
            continue;
        }
        let packet = input(s.tick, s.position, s.pitch, s.mv, s.flying);
        let ctx = MoveContext {
            now: s.now,
            server_position: s.server,
            may_fly: s.may_fly,
            teleport_pending: s.teleport_pending,
            settling: s.tick % 3 == 0,
        };
        let v = guard.check(&packet, &ctx);
        if let Some(k) = kicked {
            prop_assert_eq!(v, Verdict::Kick(k));
        }
        if !all_finite(&packet) && kicked.is_none() {
            prop_assert_eq!(v, Verdict::Kick(Reason::NonFinite));
        }
        match v {
            Verdict::Kick(r) => {
                kicked.get_or_insert(r);
            }
            Verdict::Accept => {
                prop_assert!(all_finite(&packet));
                let p = packet.position;
                for c in [p.x, p.y, p.z] {
                    prop_assert!(c.abs() <= sane.max_abs_coordinate);
                }
                prop_assert!(packet.pitch.abs() <= sane.pitch_limit);
                prop_assert!(packet.move_vector.x.abs() <= sane.move_vector_limit);
                prop_assert!(packet.move_vector.y.abs() <= sane.move_vector_limit);
                if !s.teleport_pending && !s.may_fly {
                    let (dx, dy, dz) = (p.x - s.server.x, p.y - s.server.y, p.z - s.server.z);
                    prop_assert!(
                        (dx * dx + dy * dy + dz * dz).sqrt() <= sane.max_teleport_distance
                    );
                }
                if !s.may_fly {
                    prop_assert!(!packet.input_flags.contains(InputFlag::StartFlying));
                }
                prop_assert!(last_tick.is_none_or(|l| s.tick > l));
                last_tick = Some(s.tick);
                prop_assert_eq!(guard.last_tick(), Some(s.tick));
                guard.record_step(s.tick);
                let _ = guard.autonomous_steps(s.now);
            }
            Verdict::Drop(Reason::TickReplayed | Reason::TickAhead)
            | Verdict::Rollback(
                Reason::OutOfRange | Reason::Flight | Reason::Teleport | Reason::Speed,
            ) => {}
            other => prop_assert!(false, "unexpected {:?}", other),
        }
        if let (Some(before), Some(after)) = (last_tick, guard.last_tick()) {
            prop_assert!(after >= before);
        }
        if guard.last_tick().is_some() {
            last_tick = guard.last_tick();
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn movement_guard_survives_arbitrary_inputs_and_configs(
        cfg in movement_config(),
        steps in prop::collection::vec(step_strategy(false), 0..60),
    ) {
        run_movement(&cfg, &steps)?;
    }

    #[test]
    fn movement_guard_with_plausible_inputs_keeps_its_invariants(
        steps in prop::collection::vec(step_strategy(true), 0..80),
    ) {
        run_movement(&MovementConfig::default(), &steps)?;
    }

    #[test]
    fn a_player_following_the_rules_is_never_punished(
        moves in prop::collection::vec((-0.6f32..0.6, -0.6f32..0.6), 1..80),
        start_tick in 0u64..1_000_000,
        offset in small_duration(),
    ) {
        let cfg = GuardConfig::default();
        let mut player = PlayerGuard::new(&cfg, offset);
        let mut server = Vec3 { x: 0.0, y: 1.62, z: 0.0 };
        for (i, (dx, dz)) in moves.iter().enumerate() {
            let now = offset + CLIENT_TICK * i as u32;
            let pos = Vec3 { x: server.x + dx, y: 1.62, z: server.z + dz };
            let packet = input(start_tick + i as u64, pos, 0.0, Vec2::default(), false);
            let ctx = MoveContext { now, server_position: server, may_fly: false, teleport_pending: false, settling: false };
            prop_assert_eq!(player.movement.check(&packet, &ctx), Verdict::Accept);
            prop_assert_eq!(player.budgets.on_packet(now), Verdict::Accept);
            prop_assert_eq!(player.latency.on_sample(now, Duration::from_millis(40)), Verdict::Accept);
            server = pos;
        }
    }
}
