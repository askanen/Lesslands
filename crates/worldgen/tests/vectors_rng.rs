#![forbid(unsafe_code)]

mod common;

use common::{array, f64_of, i64_of, load, u64_of};
use lesslands_worldgen::rng::{JavaRandom, Xoroshiro, hash_halves, md5};
use serde_json::Value;

fn draws<T>(seed: i64, count: usize, mut draw: impl FnMut(&mut Xoroshiro) -> T) -> Vec<T> {
    let mut random = Xoroshiro::from_seed(seed);
    (0..count).map(|_| draw(&mut random)).collect()
}

fn java_draws<T>(seed: i64, count: usize, mut draw: impl FnMut(&mut JavaRandom) -> T) -> Vec<T> {
    let mut random = JavaRandom::new(seed);
    (0..count).map(|_| draw(&mut random)).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn xoroshiro_matches_deepslate() {
    let file = load("rng");
    let cases = array(&file["xoroshiro"]);
    let mut checked = 0usize;
    for case in cases {
        let seed = i64_of(&case["seed"]);
        let upgraded = Xoroshiro::from_seed(seed).state();
        assert_eq!(
            upgraded,
            (u64_of(&case["upgraded_lo"]), u64_of(&case["upgraded_hi"])),
            "seed {seed}"
        );

        let longs: Vec<i64> = array(&case["next_long"]).iter().map(i64_of).collect();
        assert_eq!(
            draws(seed, longs.len(), Xoroshiro::next_long),
            longs,
            "seed {seed}"
        );
        checked += longs.len();

        let ints: Vec<i32> = array(&case["next_int_unbounded"])
            .iter()
            .map(|v| i32::try_from(i64_of(v)).expect("int"))
            .collect();
        assert_eq!(
            draws(seed, ints.len(), Xoroshiro::next_int),
            ints,
            "seed {seed}"
        );
        checked += ints.len();

        let bounded = case["next_int"].as_object().expect("next_int");
        for (bound, values) in bounded {
            let bound: i32 = bound.parse().expect("bound");
            let expected: Vec<i32> = array(values)
                .iter()
                .map(|v| i32::try_from(i64_of(v)).expect("int"))
                .collect();
            let got = draws(seed, expected.len(), |r| r.next_int_bounded(bound));
            assert_eq!(got, expected, "seed {seed} bound {bound}");
            checked += expected.len();
        }

        let floats: Vec<f64> = array(&case["next_float"]).iter().map(f64_of).collect();
        let got: Vec<f64> = draws(seed, floats.len(), |r| f64::from(r.next_float()));
        assert_eq!(got, floats, "seed {seed}");
        checked += floats.len();

        let doubles: Vec<f64> = array(&case["next_double"]).iter().map(f64_of).collect();
        assert_eq!(
            draws(seed, doubles.len(), Xoroshiro::next_double),
            doubles,
            "seed {seed}"
        );
        checked += doubles.len();

        let fork = Xoroshiro::from_seed(seed).fork().state();
        assert_eq!(
            fork,
            (u64_of(&case["fork"]["lo"]), u64_of(&case["fork"]["hi"])),
            "seed {seed}"
        );
        let positional = Xoroshiro::from_seed(seed).fork_positional();
        assert_eq!(
            positional.seed_key(),
            (
                u64_of(&case["fork_positional"]["lo"]),
                u64_of(&case["fork_positional"]["hi"])
            ),
            "seed {seed}"
        );

        for entry in array(&case["from_hash_of"]) {
            let name = entry["name"].as_str().expect("name");
            assert_eq!(
                hex(&md5(name.as_bytes())),
                entry["md5"].as_str().expect("md5"),
                "{name}"
            );
            assert_eq!(
                hash_halves(name),
                (u64_of(&entry["hash_lo"]), u64_of(&entry["hash_hi"])),
                "{name}"
            );
            let mut derived = positional.from_hash_of(name);
            assert_eq!(
                derived.state(),
                (u64_of(&entry["lo"]), u64_of(&entry["hi"])),
                "{name}"
            );
            assert_eq!(derived.next_long(), i64_of(&entry["first_long"]), "{name}");
            checked += 1;
        }
    }
    assert!(checked >= 370, "only {checked} values checked");
}

#[test]
fn xoroshiro_at_agrees_with_deepslate_low_bits_where_it_does_not_overflow() {
    let file = load("rng");
    let mut compared = 0;
    for case in array(&file["xoroshiro"]) {
        let seed = i64_of(&case["seed"]);
        let positional = Xoroshiro::from_seed(seed).fork_positional();
        for entry in array(&case["at_defect"]) {
            let x = i32::try_from(i64_of(&entry["x"])).expect("x");
            let y = i32::try_from(i64_of(&entry["y"])).expect("y");
            let z = i32::try_from(i64_of(&entry["z"])).expect("z");
            if i64::from(x) * 3_129_871 != i64::from(x.wrapping_mul(3_129_871)) {
                continue;
            }
            let digits = entry["lo"].as_str().expect("lo");
            let big = digits.parse::<u128>().expect("lo fits u128");
            let (ours, hi) = positional.at(x, y, z).state();
            assert_eq!(hi, positional.seed_key().1);
            assert_eq!(
                ours & 0xffff_ffff_ffff,
                (big as u64) & 0xffff_ffff_ffff,
                "at {x} {y} {z}"
            );
            compared += 1;
        }
    }
    assert!(compared > 0);
}

fn ints(v: &Value) -> Vec<i32> {
    array(v)
        .iter()
        .map(|v| i32::try_from(i64_of(v)).expect("int"))
        .collect()
}

#[test]
fn java_random_matches_the_specification() {
    let file = load("rng");
    let mut checked = 0usize;
    for case in array(&file["legacy"]) {
        let seed = i64_of(&case["seed"]);
        let booleans: Vec<bool> = array(&case["next_boolean"])
            .iter()
            .map(|v| v.as_bool().expect("bool"))
            .collect();
        assert_eq!(
            java_draws(seed, booleans.len(), JavaRandom::next_boolean),
            booleans
        );
        let unbounded = ints(&case["next_int_unbounded"]);
        assert_eq!(
            java_draws(seed, unbounded.len(), JavaRandom::next_int),
            unbounded
        );
        let longs: Vec<i64> = array(&case["next_long"]).iter().map(i64_of).collect();
        assert_eq!(java_draws(seed, longs.len(), JavaRandom::next_long), longs);
        let floats: Vec<f64> = array(&case["next_float"]).iter().map(f64_of).collect();
        assert_eq!(
            java_draws(seed, floats.len(), |r| f64::from(r.next_float())),
            floats
        );
        let doubles: Vec<f64> = array(&case["next_double"]).iter().map(f64_of).collect();
        assert_eq!(
            java_draws(seed, doubles.len(), JavaRandom::next_double),
            doubles
        );
        checked += booleans.len() + unbounded.len() + longs.len() + floats.len() + doubles.len();
        for bound in [2, 3, 64, 100, 256, 1_000_003, 2_147_483_647] {
            let expected = ints(&case[format!("next_int_{bound}").as_str()]);
            assert_eq!(
                java_draws(seed, expected.len(), |r| r.next_int_bounded(bound)),
                expected
            );
            checked += expected.len();
        }
        let mut forked = JavaRandom::new(seed);
        assert_eq!(
            forked.fork_positional().seed(),
            i64_of(&case["fork_positional_seed"])
        );
    }
    assert!(checked >= 370, "only {checked} values checked");
}
