#![forbid(unsafe_code)]

mod common;

use common::{array, f64_of, i64_of, same, ulps};
use lesslands_worldgen::density::{Evaluator, Grid, Instance, Precision};
use lesslands_worldgen::terrain::Shape;
use lesslands_worldgen::terrain::field::{SurfaceLevel, SurfaceLevels, compile};
use lesslands_worldgen::terrain::material::{OreVein, Rule};
use lesslands_worldgen::vanilla::dsl::F;
use lesslands_worldgen::vanilla::{OVERWORLD, aquifer, surface_rules};
use serde_json::Value;

const VECTORS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/worldgen/deepslate-26.3/"
);

const SHAPE: Shape = Shape {
    min_y: OVERWORLD.min_y,
    height: OVERWORLD.height,
    sea_level: OVERWORLD.sea_level,
};

fn load(name: &str) -> Value {
    let dir =
        std::env::var("LESSLANDS_DEEPSLATE_26_3").map_or(VECTORS.to_string(), |d| format!("{d}/"));
    let path = format!("{dir}{name}.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn veins(rule: &Rule, out: &mut Vec<OreVein>) {
    match rule {
        Rule::OreVein(vein) => out.push((**vein).clone()),
        Rule::Sequence(rules) => rules.iter().for_each(|r| veins(r, out)),
        Rule::Condition(_, then) => veins(then, out),
        Rule::Block(_) | Rule::Bandlands => {}
    }
}

fn fields() -> Vec<(&'static str, F)> {
    let mut found = Vec::new();
    veins(&surface_rules::overworld(), &mut found);
    assert_eq!(found.len(), 2, "copper and iron veins");
    vec![
        ("barrier", aquifer::barrier()),
        (
            "fluid_level_floodedness",
            aquifer::fluid_level_floodedness(),
        ),
        ("fluid_level_spread", aquifer::fluid_level_spread()),
        ("lava", aquifer::lava()),
        ("exclusion", aquifer::exclusion()),
        ("copper_density", found[0].density.clone()),
        ("iron_density", found[1].density.clone()),
        ("richness", found[0].richness.clone()),
        ("gap", found[0].filler_gap.clone()),
    ]
}

fn ints(v: &Value) -> Vec<i32> {
    array(v)
        .iter()
        .map(|c| i32::try_from(i64_of(c)).expect("coordinate"))
        .collect()
}

#[test]
fn aquifer_and_vein_functions_match_deepslate_exactly() {
    let file = load("terrain");
    let points: Vec<Vec<i32>> = array(&file["points"]).iter().map(ints).collect();
    let fields = fields();
    let roots: Vec<&F> = fields.iter().map(|(_, f)| f).collect();
    let program = compile(&roots, Precision::Double).expect("compile");
    let mut checked = 0;
    let mut positive = 0;
    for seeded in array(&file["seeds"]) {
        let seed = i64_of(&seeded["seed"]);
        let instance = Instance::new(program.clone(), seed);
        let mut evaluator = Evaluator::new();
        for (k, p) in points.iter().enumerate() {
            evaluator
                .run(&instance, &Grid::point(p[0], p[1], p[2]).expect("grid"))
                .expect("run");
            for (i, (name, _)) in fields.iter().enumerate() {
                let want = f64_of(&array(&seeded["fields"][*name])[k]);
                let got = evaluator.output(i).expect("output")[0];
                assert!(
                    same(got, want),
                    "seed {seed} {name} at {p:?}: {got} != {want} ({} ulps)",
                    ulps(got, want)
                );
                if name.ends_with("density") && want > 0.0 {
                    positive += 1;
                }
                checked += 1;
            }
        }
    }
    assert!(checked > 3000, "{checked}");
    assert!(positive >= 64, "{positive}");
}

#[test]
fn preliminary_surface_level_matches_deepslate() {
    let file = load("terrain");
    let columns: Vec<Vec<i32>> = array(&file["columns"]).iter().map(ints).collect();
    let mut checked = 0;
    for seeded in array(&file["seeds"]) {
        let seed = i64_of(&seeded["seed"]);
        let level = SurfaceLevel::new(
            &aquifer::surface_level_density(),
            &aquifer::surface_level_upper_bound(),
            aquifer::SURFACE_LEVEL_LOWER_BOUND,
            aquifer::SURFACE_LEVEL_CELL_HEIGHT,
            SHAPE,
            Precision::Double,
            seed,
        )
        .expect("surface level");
        let mut evaluator = Evaluator::new();
        let mut levels = SurfaceLevels::default();
        for (k, c) in columns.iter().enumerate() {
            let (qx, qz) = (c[0] >> 2, c[1] >> 2);
            assert!(level.fill(&mut evaluator, &mut levels, [qx, qz], [1, 1]));
            let want = i64_of(&array(&seeded["surface_level"])[k]);
            assert_eq!(
                levels.quart(qx, qz).map(i64::from),
                Some(want),
                "seed {seed} at {c:?}"
            );
            checked += 1;
        }
    }
    assert!(checked > 200, "{checked}");
}
