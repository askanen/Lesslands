#![forbid(unsafe_code)]

mod common;

use common::{array, f64_of, f64s, i64_of, load, points, same, u64_of};
use lesslands_worldgen::noise::{
    BlendedNoise, BlendedParams, ImprovedNoise, NoiseParams, NormalNoise, PerlinNoise,
};
use lesslands_worldgen::rng::Xoroshiro;
use serde_json::Value;

fn random(case: &Value) -> Xoroshiro {
    Xoroshiro::from_state(u64_of(&case["lo"]), u64_of(&case["hi"]))
}

fn params(case: &Value) -> NoiseParams {
    let first = i32::try_from(i64_of(&case["first_octave"])).expect("octave");
    NoiseParams::new(first, f64s(&case["amplitudes"])).expect("parameters")
}

fn compare(what: &str, expected: &[f64], got: impl Iterator<Item = f64>) -> usize {
    let got: Vec<f64> = got.collect();
    assert_eq!(got.len(), expected.len(), "{what}");
    for (i, (a, b)) in got.iter().zip(expected).enumerate() {
        assert!(same(*a, *b), "{what} point {i}: got {a:e}, expected {b:e}");
    }
    got.len()
}

#[test]
fn improved_noise_matches_deepslate() {
    let file = load("noise");
    let at = points(&file["points"]);
    let mut checked = 0;
    for case in array(&file["improved"]) {
        let noise = ImprovedNoise::new(&mut random(case));
        let offsets = f64s(&case["offsets"]);
        assert_eq!([noise.xo, noise.yo, noise.zo].to_vec(), offsets);
        let head: Vec<u64> = array(&case["permutation_head"])
            .iter()
            .map(u64_of)
            .collect();
        let ours: Vec<u64> = noise
            .permutation()
            .iter()
            .take(16)
            .map(|v| u64::from(*v))
            .collect();
        assert_eq!(ours, head);
        checked += compare(
            "improved",
            &f64s(&case["values"]),
            at.iter().map(|[x, y, z]| noise.sample(*x, *y, *z)),
        );
    }
    assert!(checked >= 20);
}

fn octave_case(kind: &str, case: &Value, at: &[[f64; 3]]) -> usize {
    let params = params(case);
    let perlin = PerlinNoise::new(&mut random(case), &params);
    let normal = NormalNoise::new(&mut random(case), &params);
    let label = format!("{kind} {} {:?}", params.first_octave(), params.amplitudes());
    assert!(
        same(perlin.max_value(), f64_of(&case["perlin"]["max_value"])),
        "{label}"
    );
    assert!(
        same(params.perlin_max_value(), perlin.max_value()),
        "{label}"
    );
    assert!(
        same(normal.max_value(), f64_of(&case["normal"]["max_value"])),
        "{label}"
    );
    assert!(
        same(params.normal_max_value(), normal.max_value()),
        "{label}"
    );
    assert!(
        same(
            normal.value_factor(),
            f64_of(&case["normal"]["value_factor"])
        ),
        "{label}"
    );
    compare(
        &format!("{label} perlin"),
        &f64s(&case["perlin"]["values"]),
        at.iter().map(|[x, y, z]| perlin.sample(*x, *y, *z)),
    ) + compare(
        &format!("{label} normal"),
        &f64s(&case["normal"]["values"]),
        at.iter().map(|[x, y, z]| normal.sample(*x, *y, *z)),
    )
}

#[test]
fn octave_and_normal_noise_match_deepslate() {
    let file = load("noise");
    let at = points(&file["points"]);
    let mut checked = 0;
    for case in array(&file["explicit"]) {
        checked += octave_case("explicit", case, &at);
    }
    for case in array(&file["named"]) {
        let name = case["name"].as_str().expect("name");
        let seed = i64_of(&case["seed"]);
        let derived = Xoroshiro::from_seed(seed)
            .fork_positional()
            .from_hash_of(name);
        assert_eq!(
            derived.state(),
            (u64_of(&case["lo"]), u64_of(&case["hi"])),
            "{name}"
        );
        checked += octave_case(name, case, &at);
    }
    assert!(checked >= 600, "{checked}");
}

#[test]
fn blended_noise_matches_deepslate() {
    let file = load("noise");
    let at = points(&file["points"]);
    let mut checked = 0;
    for case in array(&file["blended"]) {
        let params = BlendedParams {
            xz_scale: f64_of(&case["xz_scale"]),
            y_scale: f64_of(&case["y_scale"]),
            xz_factor: f64_of(&case["xz_factor"]),
            y_factor: f64_of(&case["y_factor"]),
            smear_scale_multiplier: f64_of(&case["smear_scale_multiplier"]),
        };
        let seed = i64_of(&case["seed"]);
        let derived = Xoroshiro::from_seed(seed)
            .fork_positional()
            .from_hash_of(case["name"].as_str().expect("name"));
        assert_eq!(derived.state(), (u64_of(&case["lo"]), u64_of(&case["hi"])));
        let noise = BlendedNoise::new(&mut random(case), &params);
        assert!(same(noise.max_value(), f64_of(&case["max_value"])));
        assert!(same(params.max_value(), noise.max_value()));
        checked += compare(
            "blended",
            &f64s(&case["values"]),
            at.iter().map(|[x, y, z]| noise.sample(*x, *y, *z)),
        );
    }
    assert!(checked >= 60);
}

#[test]
fn climate_noises_match_deepslate() {
    let file = load("climate");
    let at = points(&file["points"]);
    let parameters = array(&file["parameters"]);
    let mut checked = 0;
    for seeded in array(&file["seeds"]) {
        let seed = i64_of(&seeded["seed"]);
        let positional = Xoroshiro::from_seed(seed).fork_positional();
        for case in array(&seeded["noises"]) {
            let key = case["key"].as_str().expect("key");
            let name = case["name"].as_str().expect("name");
            let definition = parameters
                .iter()
                .find(|p| p["key"].as_str() == Some(key))
                .expect("parameters");
            let mut derived = positional.from_hash_of(name);
            assert_eq!(
                derived.state(),
                (u64_of(&case["lo"]), u64_of(&case["hi"])),
                "{name}"
            );
            let noise = NormalNoise::new(&mut derived, &params(definition));
            checked += compare(
                name,
                &f64s(&case["values"]),
                at.iter().map(|[x, y, z]| noise.sample(*x, *y, *z)),
            );
        }
    }
    assert!(checked >= 100);
}
