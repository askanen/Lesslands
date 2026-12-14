#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lesslands_types::ChunkPos;
use lesslands_world::{BlockStates, ChunkReady, ChunkRequest, ChunkSource, RegionId, RequesterId};
use lesslands_worldgen::decorate::{Area, Logs, Snapshot, WriteLog, window};
use lesslands_worldgen::pipeline::{self, Staged};
use lesslands_worldgen::vanilla::VanillaGenerator;
use lesslands_worldgen::{Service, Settings};

const SIDE: i32 = 8;

fn ms(d: Duration, n: usize) -> f64 {
    d.as_secs_f64() * 1000.0 / n.max(1) as f64
}

#[test]
#[ignore = "benchmark: cargo test --release -p lesslands-worldgen --test bench_features -- --ignored --nocapture"]
fn decorated_chunk_cost() {
    let states = BlockStates::vanilla().expect("states");
    let generator = VanillaGenerator::new(&states, 12345).expect("generator");
    let origin = ChunkPos::new(-40, 20);
    let at = |dx: i32, dz: i32| ChunkPos::new(origin.x + dx, origin.z + dz);

    let start = Instant::now();
    let mut terrain: HashMap<ChunkPos, Arc<Snapshot>> = HashMap::new();
    for dx in -2..SIDE + 2 {
        for dz in -2..SIDE + 2 {
            let pos = at(dx, dz);
            terrain.insert(
                pos,
                Arc::new(Staged::terrain(&generator, pos).expect("terrain")),
            );
        }
    }
    let terrain_time = start.elapsed();
    let terrains = terrain.len();

    let start = Instant::now();
    let mut logs: HashMap<ChunkPos, Arc<WriteLog>> = HashMap::new();
    let mut writes = 0;
    for dx in -1..SIDE + 1 {
        for dz in -1..SIDE + 1 {
            let pos = at(dx, dz);
            let area: Area = window(pos).map(|p| Arc::clone(&terrain[&p]));
            let log = generator.decorate(pos, &area).expect("decorate");
            writes += log.len();
            logs.insert(pos, Arc::new(log));
        }
    }
    let decorate_time = start.elapsed();
    let decorations = logs.len();

    let start = Instant::now();
    for dx in 0..SIDE {
        for dz in 0..SIDE {
            let pos = at(dx, dz);
            let around: Logs = window(pos).map(|p| Arc::clone(&logs[&p]));
            black_box(
                generator
                    .finish(pos, &terrain[&pos], &around)
                    .expect("finish"),
            );
        }
    }
    let finish_time = start.elapsed();
    let finishes = (SIDE * SIDE) as usize;

    let t = ms(terrain_time, terrains);
    let d = ms(decorate_time, decorations);
    let f = ms(finish_time, finishes);
    println!("terrain {t:.2} ms, decorate {d:.2} ms, finish {f:.2} ms per chunk on one thread");
    println!(
        "steady state: {:.2} ms per full chunk per thread, {} writes per decorated chunk",
        t + d + f,
        writes / decorations.max(1)
    );

    let start = Instant::now();
    black_box(pipeline::alone(&generator, at(100, 100)).expect("alone"));
    println!(
        "one chunk alone (25 terrains, 9 decorations): {:.1} ms",
        ms(start.elapsed(), 1)
    );
}

#[test]
#[ignore = "benchmark: cargo test --release -p lesslands-worldgen --test bench_features -- --ignored --nocapture"]
fn decorated_chunk_throughput() {
    let states = BlockStates::vanilla().expect("states");
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let generator = Arc::new(VanillaGenerator::new(&states, 777).expect("generator"));
    let service = Service::start(
        Settings {
            threads,
            per_player_rate: 10_000,
            per_player_burst: 10_000,
            per_player_in_flight: 4096,
            queue: 4096,
            cache_bytes: 512 << 20,
            outbox: 4096,
            ..Settings::default()
        },
        generator,
    )
    .expect("service");
    let requester = RequesterId(1);
    service.update_interest(requester, ChunkPos::new(0, 0), None);
    let radius = 12;
    let mut wanted = 0;
    let start = Instant::now();
    for x in -radius..radius {
        for z in -radius..radius {
            service
                .request(ChunkRequest {
                    pos: ChunkPos::new(x, z),
                    requester,
                    region: RegionId(0),
                })
                .expect("request");
            wanted += 1;
        }
    }
    let mut got = 0;
    let mut batch = Vec::new();
    while got < wanted {
        service.drain_ready(RegionId(0), 256, &mut batch);
        for ready in batch.drain(..) {
            assert!(matches!(ready, ChunkReady::Generated(_)));
            got += 1;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let elapsed = start.elapsed();
    println!(
        "{wanted} decorated chunks on {threads} threads: {:.2} ms per chunk wall, {:.2} ms per chunk per thread",
        ms(elapsed, wanted),
        ms(elapsed, wanted) * threads as f64
    );
}
