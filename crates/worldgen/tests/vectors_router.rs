#![forbid(unsafe_code)]

mod common;

use common::{Pack, ROUTER_FIELDS, array, f64s, i64_of, load, same, synthetic_pack, ulps};
use lesslands_worldgen::density::{Evaluator, Grid, Instance, Program, SplineRounding};
use serde_json::Value;

fn instance(pack: &Pack, rounding: SplineRounding, seed: i64) -> Instance {
    let program =
        Program::compile(&pack.graph, &pack.roots(), pack.options(rounding)).expect("compile");
    Instance::new(program, seed)
}

fn block_points(file: &Value) -> Vec<[i32; 3]> {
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

fn router_values(
    pack: &Pack,
    rounding: SplineRounding,
    seed: i64,
    at: &[[i32; 3]],
) -> Vec<Vec<f64>> {
    let instance = instance(pack, rounding, seed);
    let mut evaluator = Evaluator::new();
    let mut fields = vec![Vec::new(); pack.router.len()];
    for [x, y, z] in at {
        evaluator
            .run(&instance, &Grid::point(*x, *y, *z).expect("grid"))
            .expect("run");
        for (root, out) in fields.iter_mut().enumerate() {
            out.push(evaluator.output(root).expect("output")[0]);
        }
    }
    fields
}

#[test]
fn synthetic_router_matches_deepslate_exactly() {
    let pack = synthetic_pack();
    let file = load("router");
    assert_eq!(
        pack.cell_width,
        i32::try_from(i64_of(&file["noise"]["size_horizontal"])).expect("size") * 4
    );
    let at = block_points(&file);
    let mut checked = 0;
    for seeded in array(&file["seeds"]) {
        let seed = i64_of(&seeded["seed"]);
        let fields = router_values(&pack, SplineRounding::Deepslate, seed, &at);
        for name in ROUTER_FIELDS {
            let expected = f64s(&seeded["fields"][name]);
            let got = &fields[pack.field(name)];
            for (i, (a, b)) in got.iter().zip(&expected).enumerate() {
                assert!(
                    same(*a, *b),
                    "seed {seed} {name} at {:?}: got {a:e}, expected {b:e}",
                    at[i]
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 2000, "{checked}");
}

#[test]
fn single_precision_splines_stay_close_to_deepslate() {
    let pack = synthetic_pack();
    let file = load("router");
    let at = block_points(&file);
    let mut differing = 0;
    let mut total = 0;
    let mut worst = 0.0f64;
    for seeded in array(&file["seeds"]) {
        let seed = i64_of(&seeded["seed"]);
        let fields = router_values(&pack, SplineRounding::Single, seed, &at);
        for name in ROUTER_FIELDS {
            let expected = f64s(&seeded["fields"][name]);
            for (a, b) in fields[pack.field(name)].iter().zip(&expected) {
                total += 1;
                if ulps(*a, *b) != 0 {
                    differing += 1;
                    worst = worst.max((a - b).abs());
                }
            }
        }
    }
    println!(
        "single rounding: {differing} of {total} router values differ from deepslate, worst {worst:e}"
    );
    assert!(worst < 1e-5, "{worst}");
}

#[test]
fn batch_over_a_chunk_matches_points() {
    let pack = synthetic_pack();
    let instance = instance(&pack, SplineRounding::Deepslate, 12345);
    let grid = Grid::new([-21, -70, 37], [1, 3, 2], [7, 20, 5]).expect("grid");
    let mut batch = Evaluator::new();
    batch.run(&instance, &grid).expect("run");
    let mut point = Evaluator::new();
    for lane in 0..grid.lanes() {
        let [x, y, z] = grid.position(lane).expect("lane");
        point
            .run(&instance, &Grid::point(x, y, z).expect("point"))
            .expect("run");
        for root in 0..pack.router.len() {
            let a = batch.output(root).expect("output")[lane];
            let b = point.output(root).expect("output")[0];
            assert!(
                same(a, b),
                "{} at {x} {y} {z}: {a:e} vs {b:e}",
                pack.router[root].0
            );
        }
    }
}

#[test]
fn column_heights_match_deepslate() {
    let pack = synthetic_pack();
    let file = load("height");
    let stride = i32::try_from(i64_of(&file["stride"])).expect("stride");
    let per_side = 16 / stride;
    let chunks: Vec<(i32, i32)> = array(&file["chunks"])
        .iter()
        .map(|c| {
            let c = array(c);
            (
                i32::try_from(i64_of(&c[0])).expect("cx"),
                i32::try_from(i64_of(&c[1])).expect("cz"),
            )
        })
        .collect();
    let final_density = pack.field("final_density");
    let program = Program::compile(
        &pack.graph,
        &[pack.router[final_density].1],
        pack.options(SplineRounding::Deepslate),
    )
    .expect("compile");
    let mut evaluator = Evaluator::new();
    let mut columns = 0;
    for seeded in array(&file["seeds"]) {
        let seed = i64_of(&seeded["seed"]);
        let instance = Instance::new(program.clone(), seed);
        let heights = array(&seeded["heights"]);
        for ((cx, cz), expected) in chunks.iter().zip(heights) {
            let expected = array(expected);
            let count = u32::try_from(per_side).expect("count");
            let grid = Grid::new(
                [cx * 16, pack.min_y, cz * 16],
                [stride, 1, stride],
                [count, u32::try_from(pack.height).expect("height"), count],
            )
            .expect("grid");
            evaluator.run(&instance, &grid).expect("run");
            let values = evaluator.output(0).expect("output");
            for ix in 0..per_side {
                for iz in 0..per_side {
                    let index = usize::try_from(iz * per_side + ix).expect("index");
                    let want = expected[index].as_i64();
                    let x = cx * 16 + ix * stride;
                    let z = cz * 16 + iz * stride;
                    let top = (0..pack.height).rev().find_map(|dy| {
                        let y = pack.min_y + dy;
                        let lane = grid.lane_of(x, y, z).expect("lane");
                        (values[lane] > 0.0).then_some(i64::from(y))
                    });
                    assert_eq!(top, want, "seed {seed} column {x} {z}");
                    columns += 1;
                }
            }
        }
    }
    assert!(columns >= 200, "{columns}");
}
