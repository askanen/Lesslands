#![forbid(unsafe_code)]

use std::hint::black_box;
use std::time::Instant;

use lesslands_types::ChunkPos;
use lesslands_world::BlockStates;
use lesslands_worldgen::Generator;
use lesslands_worldgen::density::Precision;
use lesslands_worldgen::terrain::Stage;
use lesslands_worldgen::vanilla::VanillaGenerator;

fn measure(label: &str, chunks: i32, mut run: impl FnMut(ChunkPos)) {
    run(ChunkPos::new(-100, -100));
    let start = Instant::now();
    for i in 0..chunks {
        run(ChunkPos::new(i * 7 - 300, i * 3 + 50));
    }
    let elapsed = start.elapsed();
    println!(
        "{label}: {:.2} ms per chunk on one thread",
        elapsed.as_secs_f64() * 1000.0 / f64::from(chunks)
    );
}

#[test]
#[ignore = "benchmark: cargo test --release -p lesslands-worldgen --test bench_vanilla -- --ignored --nocapture"]
fn vanilla_chunk_cost() {
    let states = BlockStates::vanilla().expect("states");
    let start = Instant::now();
    let template = VanillaGenerator::new(&states, 1).expect("generator");
    println!(
        "new generator: {:.1} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    let start = Instant::now();
    black_box(template.reseeded(2));
    println!(
        "reseeded generator: {:.2} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    let start = Instant::now();
    black_box(template.spawn());
    println!(
        "spawn search: {:.1} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    for precision in [Precision::Double, Precision::Single] {
        let generator =
            VanillaGenerator::with_precision(&states, 12345, precision).expect("generator");
        measure(&format!("{precision:?} terrain density"), 64, |pos| {
            black_box(generator.density(pos).expect("density"));
        });
        measure(&format!("{precision:?} quart biomes"), 64, |pos| {
            black_box(generator.quart_biomes(pos).expect("biomes"));
        });
        for stage in [Stage::Noise, Stage::Surface, Stage::Carvers] {
            measure(&format!("{precision:?} terrain to {stage:?}"), 64, |pos| {
                black_box(generator.terrain(pos, stage).expect("terrain"));
            });
        }
        measure(&format!("{precision:?} whole chunk"), 64, |pos| {
            black_box(generator.generate(pos).expect("chunk"));
        });
    }
}
