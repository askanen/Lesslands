#![forbid(unsafe_code)]

mod common;

use std::hint::black_box;
use std::time::Instant;

use common::synthetic_pack;
use lesslands_worldgen::density::{Evaluator, Grid, Instance, NodeId, Program, SplineRounding};

fn measure(label: &str, roots: &[NodeId], chunks: i32) {
    let pack = synthetic_pack();
    let program = Program::compile(&pack.graph, roots, pack.options(SplineRounding::Single))
        .expect("compile");
    let instructions = program.instructions();
    let instance = Instance::new(program, 12345);
    let mut evaluator = Evaluator::new();
    let grid = |cx: i32| {
        Grid::new(
            [cx * 16, pack.min_y, 0],
            [1, 1, 1],
            [16, u32::try_from(pack.height).expect("height"), 16],
        )
        .expect("grid")
    };
    evaluator.run(&instance, &grid(-1)).expect("warm up");
    let start = Instant::now();
    let mut samples = 0usize;
    let mut sum = 0.0;
    for cx in 0..chunks {
        let g = grid(cx);
        evaluator.run(&instance, &g).expect("run");
        samples += g.lanes();
        sum += evaluator.output(0).expect("output").iter().sum::<f64>();
    }
    let elapsed = start.elapsed();
    black_box(sum);
    println!(
        "{label}: {} instructions, {samples} samples, {:.1} ns per sample, {:.2} ms per chunk",
        instructions,
        elapsed.as_nanos() as f64 / samples as f64,
        elapsed.as_secs_f64() * 1000.0 / f64::from(chunks)
    );
}

#[test]
#[ignore = "benchmark: cargo test --release -p lesslands-worldgen --test bench_density -- --ignored --nocapture"]
fn density_samples_per_chunk() {
    let pack = synthetic_pack();
    let final_density = pack.router[pack.field("final_density")].1;
    measure("final_density, interpolated cells", &[final_density], 16);
    let sloped = pack.router[pack.field("initial_density_without_jaggedness")].1;
    measure(
        "initial_density_without_jaggedness, every block",
        &[sloped],
        8,
    );
    measure("whole router, 15 outputs, every block", &pack.roots(), 4);
}
