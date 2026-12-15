#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use proptest::prelude::*;
use proptest::test_runner::Config;

use super::Difficulty;
use super::fall::{FallTracker, fall_damage};
use super::hunger::{MAX_EXHAUSTION, MAX_FOOD};
use super::motion::MotionTracker;
use super::vitals::tests::starve;
use super::vitals::{DamageSource, INVULNERABILITY_TICKS, Life, LifeError, MAX_HEALTH, Vitals};
use crate::movement::aabb::vec3;
use crate::movement::physics::{Body, Controls, step};
use crate::movement::testkit::TestWorld;
use crate::movement::world::Medium;

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

fn difficulty() -> impl Strategy<Value = Difficulty> {
    prop_oneof![
        Just(Difficulty::Peaceful),
        Just(Difficulty::Easy),
        Just(Difficulty::Normal),
        Just(Difficulty::Hard),
    ]
}

fn source() -> impl Strategy<Value = DamageSource> {
    prop_oneof![
        (0.0f32..64.0).prop_map(DamageSource::fall),
        Just(DamageSource::Void),
        Just(DamageSource::Starvation),
        Just(DamageSource::Drowning),
        any::<u64>().prop_map(|attacker| DamageSource::Attack { attacker }),
    ]
}

fn amount() -> impl Strategy<Value = f32> {
    prop_oneof![
        0.0f32..30.0,
        Just(f32::NAN),
        Just(f32::INFINITY),
        Just(-1.0f32),
        Just(f32::MAX),
        Just(0.0f32),
    ]
}

#[derive(Debug, Clone)]
enum Op {
    Damage(DamageSource, f32, u64),
    Heal(f32),
    Exhaust(f32),
    Eat(u32, f32),
    Tick(u32, f32),
    Respawn,
    Act,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (source(), amount(), 0u64..30).prop_map(|(s, a, dt)| Op::Damage(s, a, dt)),
        amount().prop_map(Op::Heal),
        amount().prop_map(Op::Exhaust),
        (any::<u32>(), amount()).prop_map(|(f, s)| Op::Eat(f, s)),
        (1u32..200, prop_oneof![Just(0.0f32), Just(-100.0f32)]).prop_map(|(n, y)| Op::Tick(n, y)),
        Just(Op::Respawn),
        Just(Op::Act),
    ]
}

fn assert_bounds(v: &Vitals) -> Result<(), TestCaseError> {
    let s = v.stats();
    prop_assert!(s.health.is_finite() && (0.0..=MAX_HEALTH).contains(&s.health));
    prop_assert!(s.absorption.is_finite() && s.absorption >= 0.0);
    prop_assert!(s.food <= MAX_FOOD);
    prop_assert!(s.saturation.is_finite() && s.saturation >= 0.0);
    prop_assert!(s.saturation <= f32::from(s.food));
    prop_assert!(s.exhaustion.is_finite() && (0.0..MAX_EXHAUSTION).contains(&s.exhaustion));
    prop_assert_eq!(v.is_alive(), s.health > 0.0);
    Ok(())
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn simulated_drops_deal_the_expected_damage(height in 0.0f32..48.0) {
        let world = TestWorld::flat();
        let mut body = Body::at_feet(vec3(0.5, height, 0.5));
        let mut tracker = MotionTracker::default();
        let mut landings = Vec::new();
        for _ in 0..200 {
            let before = body;
            let _ = step(&mut body, &Controls::default(), &world);
            tracker.record(&before, &body, &world);
            if let Some(d) = tracker.take().landing {
                landings.push(d);
            }
            if body.on_ground {
                break;
            }
        }
        prop_assert!(body.on_ground);
        let landed = landings.iter().copied().fold(0.0f32, f32::max);
        prop_assert!((landed - height).abs() < 1e-4, "{landed} vs {height}");
        let mut v = Vitals::new(false);
        let dealt = v.fall(landed, 0).dealt;
        prop_assert_eq!(dealt, fall_damage(landed).min(MAX_HEALTH));
        if height < 3.5 - 1e-3 {
            prop_assert_eq!(dealt, 0.0);
        } else if height >= 3.5 {
            prop_assert_eq!(fall_damage(landed), (height - 3.0 - 1e-3).ceil().max(1.0));
        }
    }

    #[test]
    fn any_fall_trace_measures_peak_to_landing(
        start in -60.0f32..300.0,
        moves in prop::collection::vec((-4.0f32..1.0, 0u8..12), 1..80),
    ) {
        let mut fall = FallTracker::default();
        let mut y = start;
        let mut peak = start;
        let mut landed = None;
        for (dy, kind) in moves {
            let before = y;
            y += dy;
            let medium = match kind {
                0 => Medium::Water,
                1 => Medium::Climbable,
                _ => Medium::Air,
            };
            let on_ground = kind == 2;
            let got = fall.observe(before, y, on_ground, medium);
            if medium != Medium::Air {
                prop_assert_eq!(got, None);
                peak = y;
                continue;
            }
            peak = peak.max(y);
            if on_ground {
                let expected = (peak - y).max(0.0);
                prop_assert_eq!(got.unwrap_or(0.0), expected);
                landed = got;
                peak = y;
            } else {
                prop_assert_eq!(got, None);
                prop_assert_eq!(fall.distance(y), (peak - y).max(0.0));
            }
        }
        if let Some(d) = landed {
            prop_assert!(d > 0.0);
            prop_assert!(fall_damage(d) >= 0.0);
        }
    }

    #[test]
    fn fall_damage_is_monotonic_and_bounded(a in -10.0f32..5000.0, b in -10.0f32..5000.0) {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        prop_assert!(fall_damage(lo) <= fall_damage(hi));
        prop_assert!(fall_damage(lo) >= 0.0);
        prop_assert_eq!(fall_damage(lo) == 0.0, lo < 3.5);
        prop_assert!(fall_damage(hi) <= (hi - 3.0).max(0.0).ceil());
    }

    #[test]
    fn hunger_and_regeneration_stay_bounded_over_long_traces(
        difficulty in difficulty(),
        ops in prop::collection::vec(op(), 1..120),
    ) {
        let mut v = Vitals::new(false);
        let mut tick = 0u64;
        for op in ops {
            let alive = v.is_alive();
            let before = v.stats();
            match op {
                Op::Damage(source, amount, dt) => {
                    tick += dt;
                    let d = v.damage(source, amount, tick);
                    prop_assert!(d.dealt >= 0.0 && d.dealt.is_finite());
                    prop_assert!(d.dealt <= before.health + before.absorption + 1e-3);
                    if !alive {
                        prop_assert!(!d.hurt());
                    }
                    prop_assert_eq!(d.killed, alive && !v.is_alive());
                }
                Op::Heal(amount) => {
                    let healed = v.heal(amount);
                    prop_assert!(healed >= 0.0);
                    if !alive {
                        prop_assert_eq!(healed, 0.0);
                    }
                }
                Op::Exhaust(points) => v.exhaust(points, difficulty),
                Op::Eat(food, saturation) => {
                    prop_assert_eq!(v.eat(food, saturation).is_ok(), alive);
                }
                Op::Tick(n, y) => {
                    for _ in 0..n {
                        tick += 1;
                        for d in v.tick(tick, difficulty, y) {
                            prop_assert!(d.dealt >= 0.0);
                        }
                    }
                    if difficulty == Difficulty::Peaceful && alive && y == 0.0 && n >= 20 {
                        prop_assert!(v.health() >= before.health);
                    }
                    if !alive {
                        prop_assert_eq!(v.stats(), before);
                    }
                }
                Op::Respawn => {
                    let result = v.respawn();
                    prop_assert_eq!(result.is_ok(), !alive);
                    if !alive {
                        prop_assert_eq!(v.stats(), Vitals::new(false).stats());
                    } else {
                        prop_assert_eq!(result, Err(LifeError::AlreadyAlive));
                    }
                }
                Op::Act => prop_assert_eq!(v.may_act().is_ok(), alive),
            }
            assert_bounds(&v)?;
            if let Life::Dead { since, .. } = v.life() {
                prop_assert!(since <= tick);
                prop_assert_eq!(v.health(), 0.0);
            }
        }
    }

    #[test]
    fn invulnerability_never_lets_more_than_the_largest_hit_through(
        hits in prop::collection::vec((0.0f32..12.0, 0u64..4), 1..20),
    ) {
        let mut v = Vitals::new(false);
        let mut tick = 0u64;
        let mut window_start = None;
        let mut window_dealt = 0.0f32;
        let mut window_max = 0.0f32;
        for (amount, dt) in hits {
            tick += dt;
            if window_start.is_none_or(|s: u64| tick >= s + INVULNERABILITY_TICKS) {
                window_start = Some(tick);
                window_dealt = 0.0;
                window_max = 0.0;
            }
            let d = v.damage(DamageSource::Starvation, amount, tick);
            window_dealt += d.dealt;
            window_max = window_max.max(amount);
            prop_assert!(window_dealt <= window_max + 1e-4, "{window_dealt} > {window_max}");
            if !v.is_alive() {
                break;
            }
        }
    }

    #[test]
    fn starving_long_enough_respects_the_difficulty(difficulty in difficulty(), extra in 0u32..400) {
        let mut v = Vitals::new(false);
        starve(&mut v);
        for t in 0..(80 * 25 + u64::from(extra)) {
            let _ = v.tick(t, difficulty, 0.0);
        }
        match difficulty {
            Difficulty::Peaceful => prop_assert_eq!(v.health(), MAX_HEALTH),
            Difficulty::Easy => prop_assert_eq!(v.health(), 10.0),
            Difficulty::Normal => prop_assert_eq!(v.health(), 1.0),
            Difficulty::Hard => prop_assert!(!v.is_alive()),
        }
    }

    #[test]
    fn natural_regeneration_heals_only_with_enough_food(food_left in 0u32..21, ticks in 0u32..2000) {
        let mut v = Vitals::new(false);
        let _ = v.damage(DamageSource::Starvation, 10.0, 0);
        for _ in 0..(5 + 20 - food_left) {
            v.exhaust(4.0, Difficulty::Normal);
        }
        let food = v.hunger().food();
        prop_assert_eq!(u32::from(food), food_left);
        for t in 0..u64::from(ticks) {
            let _ = v.tick(t + 1, Difficulty::Normal, 0.0);
        }
        if food < 18 {
            prop_assert!(v.health() <= 10.0);
        } else if ticks >= 80 {
            prop_assert!(v.health() > 10.0);
        }
    }
}
