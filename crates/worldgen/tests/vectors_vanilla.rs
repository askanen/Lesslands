#![forbid(unsafe_code)]

mod common;

use common::{array, f64_of, i64_of, same, ulps};
use lesslands_worldgen::climate::Warm;
use lesslands_worldgen::density::{Evaluator, Grid, Instance, Precision};
use lesslands_worldgen::vanilla::{BiomeList, CLIMATE, Name, OVERWORLD, Overworld, ROUTER};
use serde_json::Value;

const VECTORS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/worldgen/deepslate-26.3/"
);

const FIELDS: [(&str, Name); 7] = [
    ("temperature", ROUTER.temperature),
    ("vegetation", ROUTER.vegetation),
    ("continents", ROUTER.continents),
    ("erosion", ROUTER.erosion),
    ("depth", ROUTER.depth),
    ("ridges", ROUTER.ridges),
    ("final_density", ROUTER.final_density),
];

fn load(name: &str) -> Value {
    let dir =
        std::env::var("LESSLANDS_DEEPSLATE_26_3").map_or(VECTORS.to_string(), |d| format!("{d}/"));
    let path = format!("{dir}{name}.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn instance(names: &[Name], precision: Precision, seed: i64) -> Instance {
    let overworld = Overworld::new().expect("overworld graph");
    Instance::new(overworld.compile(names, precision).expect("compile"), seed)
}

fn router_values(precision: Precision, seed: i64, points: &[[i32; 3]]) -> Vec<Vec<f64>> {
    let names: Vec<Name> = FIELDS.iter().map(|(_, n)| *n).collect();
    let instance = instance(&names, precision, seed);
    let mut evaluator = Evaluator::new();
    let mut out = vec![Vec::new(); FIELDS.len()];
    for [x, y, z] in points {
        evaluator
            .run(&instance, &Grid::point(*x, *y, *z).expect("grid"))
            .expect("run");
        for (i, values) in out.iter_mut().enumerate() {
            values.push(evaluator.output(i).expect("output")[0]);
        }
    }
    out
}

fn points(file: &Value) -> Vec<[i32; 3]> {
    array(&file["points"])
        .iter()
        .map(|p| {
            let p: Vec<i32> = array(p)
                .iter()
                .map(|v| i32::try_from(i64_of(v)).expect("coordinate"))
                .collect();
            [p[0], p[1], p[2]]
        })
        .collect()
}

#[test]
fn router_matches_deepslate_exactly() {
    let file = load("router");
    assert_eq!(i64_of(&file["noise"]["min_y"]), i64::from(OVERWORLD.min_y));
    assert_eq!(
        i64_of(&file["noise"]["height"]),
        i64::from(OVERWORLD.height)
    );
    let at = points(&file);
    let mut checked = 0;
    for seeded in array(&file["seeds"]) {
        let seed = i64_of(&seeded["seed"]);
        let ours = router_values(Precision::Double, seed, &at);
        for (i, (field, _)) in FIELDS.iter().enumerate() {
            let expected = array(&seeded["fields"][*field]);
            assert_eq!(expected.len(), at.len(), "{field}");
            for (k, value) in expected.iter().enumerate() {
                let want = f64_of(value);
                let got = ours[i][k];
                assert!(
                    same(got, want),
                    "seed {seed} {field} at {:?}: {got} != {want} ({} ulps)",
                    at[k],
                    ulps(got, want)
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 1000, "{checked}");
}

#[test]
fn single_precision_router_stays_close() {
    let file = load("router");
    let at = points(&file);
    let mut worst = vec![0.0f64; FIELDS.len()];
    for seeded in array(&file["seeds"]) {
        let seed = i64_of(&seeded["seed"]);
        let ours = router_values(Precision::Single, seed, &at);
        for (i, (field, _)) in FIELDS.iter().enumerate() {
            for (k, value) in array(&seeded["fields"][*field]).iter().enumerate() {
                let diff = (ours[i][k] - f64_of(value)).abs();
                worst[i] = worst[i].max(diff);
            }
        }
    }
    for ((field, _), diff) in FIELDS.iter().zip(&worst) {
        println!("single precision, {field}: largest difference {diff:e}");
        let bound = if *field == "final_density" {
            1e-3
        } else {
            1e-5
        };
        assert!(*diff < bound, "{field}: {diff}");
    }
}

fn top_solid(density: &[f64], height: usize, column: usize) -> Option<i32> {
    let values = &density[column * height..(column + 1) * height];
    values
        .iter()
        .rposition(|d| *d > 0.0)
        .map(|top| OVERWORLD.min_y + top as i32)
}

fn heights(precision: Precision, seed: i64, chunk: [i32; 2], stride: usize) -> Vec<Option<i32>> {
    thread_local! {
        static EVALUATOR: std::cell::RefCell<Evaluator> = std::cell::RefCell::new(Evaluator::new());
    }
    let instance = instance(&[ROUTER.final_density], precision, seed);
    let height = OVERWORLD.height as usize;
    let grid = Grid::new(
        [chunk[0] * 16, OVERWORLD.min_y, chunk[1] * 16],
        [1, 1, 1],
        [16, OVERWORLD.height as u32, 16],
    )
    .expect("grid");
    EVALUATOR.with(|e| {
        let mut evaluator = e.borrow_mut();
        evaluator.run(&instance, &grid).expect("run");
        let density = evaluator.output(0).expect("output");
        let mut out = Vec::new();
        for dz in (0..16).step_by(stride) {
            for dx in (0..16).step_by(stride) {
                out.push(top_solid(density, height, dx * 16 + dz));
            }
        }
        out
    })
}

fn height_agreement(precision: Precision) -> (usize, usize) {
    let file = load("height");
    let stride = usize::try_from(i64_of(&file["stride"])).expect("stride");
    let chunks: Vec<[i32; 2]> = array(&file["chunks"])
        .iter()
        .map(|c| {
            let c = array(c);
            [
                i32::try_from(i64_of(&c[0])).expect("cx"),
                i32::try_from(i64_of(&c[1])).expect("cz"),
            ]
        })
        .collect();
    let mut exact = 0;
    let mut total = 0;
    for seeded in array(&file["seeds"]) {
        let seed = i64_of(&seeded["seed"]);
        for (chunk, expected) in chunks.iter().zip(array(&seeded["heights"])) {
            let ours = heights(precision, seed, *chunk, stride);
            for (got, want) in ours.iter().zip(array(expected)) {
                let want = want.as_i64().map(|v| i32::try_from(v).expect("y"));
                total += 1;
                if *got == want {
                    exact += 1;
                } else if precision == Precision::Double {
                    panic!("seed {seed} chunk {chunk:?}: {got:?} != {want:?}");
                }
            }
        }
    }
    (exact, total)
}

#[test]
fn noise_heights_match_deepslate_exactly() {
    let (exact, total) = height_agreement(Precision::Double);
    assert_eq!(exact, total);
    assert!(total >= 500, "{total}");
}

#[test]
fn single_precision_heights_mostly_agree() {
    let (exact, total) = height_agreement(Precision::Single);
    println!("single precision heights: {exact} of {total} exact");
    assert!(exact * 100 >= total * 97, "{exact} of {total}");
}

struct BiomeCase {
    seed: i64,
    queries: Vec<([i32; 3], String)>,
}

fn biome_cases() -> Vec<BiomeCase> {
    let file = load("biomes");
    let palette: Vec<String> = array(&file["palette"])
        .iter()
        .map(|v| v.as_str().expect("name").to_string())
        .collect();
    let levels: Vec<i32> = array(&file["levels"])
        .iter()
        .map(|v| i32::try_from(i64_of(v)).expect("level"))
        .collect();
    let mut cases = Vec::new();
    for seeded in array(&file["seeds"]) {
        let mut queries = Vec::new();
        for chunk in array(&seeded["chunks"]) {
            let cx = i32::try_from(i64_of(&chunk["cx"])).expect("cx");
            let cz = i32::try_from(i64_of(&chunk["cz"])).expect("cz");
            for qy in &levels {
                let names = array(&chunk["levels"][qy.to_string()]);
                for (index, name) in names.iter().enumerate() {
                    let (dx, dz) = ((index % 4) as i32, (index / 4) as i32);
                    let name = &palette[usize::try_from(i64_of(name)).expect("index")];
                    queries.push(([cx * 4 + dx, *qy, cz * 4 + dz], name.clone()));
                }
            }
            let surface = &chunk["surface"];
            for (index, (y, name)) in array(&surface["y"])
                .iter()
                .zip(array(&surface["biomes"]))
                .enumerate()
            {
                let (dx, dz) = ((index % 4) as i32, (index / 4) as i32);
                let y = y
                    .as_i64()
                    .map_or(OVERWORLD.min_y, |v| i32::try_from(v).expect("y"));
                let name = &palette[usize::try_from(i64_of(name)).expect("index")];
                queries.push(([cx * 4 + dx, y >> 2, cz * 4 + dz], name.clone()));
            }
        }
        cases.push(BiomeCase {
            seed: i64_of(&seeded["seed"]),
            queries,
        });
    }
    cases
}

fn climate(instance: &Instance, evaluator: &mut Evaluator, q: [i32; 3]) -> [f64; 6] {
    evaluator
        .run(
            instance,
            &Grid::point(q[0] * 4, q[1] * 4, q[2] * 4).expect("grid"),
        )
        .expect("run");
    let mut out = [0.0; 6];
    for (i, v) in out.iter_mut().enumerate() {
        *v = evaluator.output(i).expect("output")[0];
    }
    out
}

#[test]
fn biomes_match_deepslate_exactly_with_its_search_order() {
    let list = BiomeList::<f64>::unquantized().expect("list");
    assert_eq!(list.len(), 7594);
    let mut warm = Warm::default();
    let mut evaluator = Evaluator::new();
    let mut checked = 0;
    for case in biome_cases() {
        let instance = instance(&CLIMATE, Precision::Double, case.seed);
        for (q, expected) in &case.queries {
            let target = BiomeList::<f64>::target(climate(&instance, &mut evaluator, *q));
            let got = list.find(&target, &mut warm).java_name();
            assert_eq!(got, expected, "seed {} quart {q:?}", case.seed);
            checked += 1;
        }
    }
    assert!(checked > 2000, "{checked}");
}

#[test]
fn quantized_biomes_agree_with_deepslate() {
    let list = BiomeList::<i64>::quantized().expect("list");
    let mut evaluator = Evaluator::new();
    let mut agree = 0;
    let mut total = 0;
    for precision in [Precision::Double, Precision::Single] {
        for case in biome_cases() {
            let instance = instance(&CLIMATE, precision, case.seed);
            for (q, expected) in &case.queries {
                let target = BiomeList::<i64>::target(climate(&instance, &mut evaluator, *q));
                let got = list.find(&target, &mut Warm::default()).java_name();
                total += 1;
                if got == expected {
                    agree += 1;
                }
            }
        }
        println!("{precision:?} quantized biomes: {agree} of {total} agree with deepslate");
        assert!(agree * 1000 >= total * 995, "{agree} of {total}");
        agree = 0;
        total = 0;
    }
}

#[test]
fn bedrock_biome_ids_follow_dragonfly_and_the_biome_definitions() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/data/worldgen/bds-1.26.70/biome_ids.json"
    );
    let text = std::fs::read_to_string(path).expect("biome ids");
    let ids: Value = serde_json::from_str(&text).expect("json");
    let definitions = lesslands_world::Vanilla::load().expect("vanilla data");
    for biome in lesslands_worldgen::vanilla::biomes::BIOMES {
        let (name, id) = biome.bedrock();
        let java = biome.java_name().trim_start_matches("minecraft:");
        let entry = array(&ids["biomes"])
            .iter()
            .find(|e| e["java"].as_str() == Some(java))
            .unwrap_or_else(|| panic!("{java} missing from biome_ids.json"));
        assert_eq!(entry["bedrock"].as_str(), Some(name), "{java}");
        assert_eq!(i64_of(&entry["id"]), i64::from(id), "{java}");
        let defined = definitions
            .biomes
            .iter()
            .find(|b| b.id.0 == id)
            .unwrap_or_else(|| panic!("{name} ({id}) missing from the biome definitions"));
        assert_eq!(defined.name.trim_start_matches("minecraft:"), name);
    }
}
