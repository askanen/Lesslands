#![forbid(unsafe_code)]

mod common;

use std::sync::LazyLock;

use common::{Pack, synthetic_pack};
use lesslands_worldgen::density::{Evaluator, Grid, Instance, Program, SplineRounding};
use lesslands_worldgen::noise::{NoiseParams, NormalNoise};
use lesslands_worldgen::rng::{JavaRandom, Xoroshiro};
use proptest::prelude::*;
use proptest::test_runner::Config;

const RADIUS: i32 = 30_000_000;

static PACK: LazyLock<Pack> = LazyLock::new(synthetic_pack);

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

fn rounding() -> impl Strategy<Value = SplineRounding> {
    prop_oneof![
        Just(SplineRounding::Single),
        Just(SplineRounding::Deepslate)
    ]
}

fn program(rounding: SplineRounding) -> Program {
    Program::compile(&PACK.graph, &PACK.roots(), PACK.options(rounding)).expect("compile")
}

proptest! {
    #![proptest_config(config(64))]

    #[test]
    fn router_is_finite_and_deterministic_anywhere(
        seed in any::<i64>(),
        x in -RADIUS..=RADIUS,
        y in -2048i32..2048,
        z in -RADIUS..=RADIUS,
        rounding in rounding(),
    ) {
        let instance = Instance::new(program(rounding), seed);
        let grid = Grid::new([x, y, z], [1, 1, 1], [3, 9, 2]).expect("grid");
        let mut first = Evaluator::new();
        let mut second = Evaluator::new();
        first.run(&instance, &grid).expect("run");
        second.run(&instance, &grid).expect("run");
        for root in 0..PACK.router.len() {
            let a = first.output(root).expect("output");
            let b = second.output(root).expect("output");
            prop_assert!(a.iter().all(|v| v.is_finite()), "{} not finite", PACK.router[root].0);
            prop_assert_eq!(a, b);
        }
    }

    #[test]
    fn router_batches_equal_points(
        seed in any::<i64>(),
        origin in (-RADIUS..=RADIUS - 64, -128i32..320, -RADIUS..=RADIUS - 64),
        step in (1i32..5, 1i32..9, 1i32..5),
        count in (1u32..6, 1u32..12, 1u32..6),
        rounding in rounding(),
    ) {
        let instance = Instance::new(program(rounding), seed);
        let grid = Grid::new([origin.0, origin.1, origin.2], [step.0, step.1, step.2], [count.0, count.1, count.2])
            .expect("grid");
        let mut batch = Evaluator::new();
        batch.run(&instance, &grid).expect("run");
        let mut point = Evaluator::new();
        for lane in 0..grid.lanes() {
            let [x, y, z] = grid.position(lane).expect("lane");
            point.run(&instance, &Grid::point(x, y, z).expect("point")).expect("run");
            for root in 0..PACK.router.len() {
                let a = batch.output(root).expect("output")[lane];
                let b = point.output(root).expect("output")[0];
                prop_assert!(a == b, "{} at {} {} {}: {} vs {}", PACK.router[root].0, x, y, z, a, b);
            }
        }
    }

    #[test]
    fn noise_never_panics_and_stays_bounded(
        seed in any::<i64>(),
        first in -16i32..4,
        amplitudes in proptest::collection::vec(prop_oneof![Just(0.0), Just(0.5), Just(1.0), Just(2.0)], 1..8),
        x in any::<f64>(),
        y in any::<f64>(),
        z in any::<f64>(),
    ) {
        let params = NoiseParams::new(first, amplitudes).expect("parameters");
        let noise = NormalNoise::new(&mut Xoroshiro::from_seed(seed).fork_positional().from_hash_of("p"), &params);
        let value = noise.sample(x, y, z);
        if x.is_finite() && y.is_finite() && z.is_finite() && x.abs() < 1e12 && y.abs() < 1e12 && z.abs() < 1e12 {
            prop_assert!(value.abs() <= noise.max_value() + 1e-9, "{} > {}", value, noise.max_value());
        }
    }

    #[test]
    fn bounded_draws_stay_in_range(seed in any::<i64>(), bound in any::<i32>()) {
        let mut xoroshiro = Xoroshiro::from_seed(seed);
        let mut java = JavaRandom::new(seed);
        for _ in 0..16 {
            let a = xoroshiro.next_int_bounded(bound);
            let b = java.next_int_bounded(bound);
            if bound > 0 {
                prop_assert!((0..bound).contains(&a));
                prop_assert!((0..bound).contains(&b));
            } else {
                prop_assert_eq!((a, b), (0, 0));
            }
            let d = xoroshiro.next_double();
            prop_assert!((0.0..1.0).contains(&d));
            let f = java.next_float();
            prop_assert!((0.0..1.0).contains(&f));
        }
    }
}
