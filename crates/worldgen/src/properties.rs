#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lesslands_types::ChunkPos;
use lesslands_world::{ChunkReady, ChunkRequest, ChunkSource, RegionId, RequesterId, Ticket};
use proptest::prelude::*;
use proptest::test_runner::Config;

use crate::check::{self, Model, Op};
use crate::schedule::{Action, Scheduler};
use crate::service::Service;
use crate::settings::Settings;
use crate::testkit::{flat, patterned, spill};

fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

fn open(threads: usize, cache_bytes: usize) -> Settings {
    Settings {
        threads,
        per_player_rate: 10_000,
        per_player_burst: 10_000,
        per_player_in_flight: 4096,
        queue: 4096,
        cache_bytes,
        outbox: 64,
        ..Settings::default()
    }
}

struct Static(&'static dyn crate::generator::Generator);

impl crate::generator::Generator for Static {
    fn generate(
        &self,
        pos: ChunkPos,
    ) -> Result<lesslands_world::Chunk, crate::generator::GenerateError> {
        self.0.generate(pos)
    }

    fn staged(&self) -> Option<&dyn crate::pipeline::Staged> {
        self.0.staged()
    }
}

pub fn generate_all(
    threads: usize,
    order: &[ChunkPos],
) -> Result<BTreeMap<ChunkPos, ChunkReady>, String> {
    let generator = patterned().ok_or("no test generator")?;
    generate_with(Static(generator), threads, 0, order)
}

fn generate_with(
    generator: Static,
    threads: usize,
    cache_bytes: usize,
    order: &[ChunkPos],
) -> Result<BTreeMap<ChunkPos, ChunkReady>, String> {
    let service = Service::start(open(threads, cache_bytes), Arc::new(generator))
        .map_err(|e| e.to_string())?;
    let region = RegionId(0);
    for (i, pos) in order.iter().enumerate() {
        let requester = RequesterId(i as u64 % 7);
        service.update_interest(requester, ChunkPos::new(0, 0), None);
        service
            .request(ChunkRequest {
                pos: *pos,
                requester,
                region,
            })
            .map_err(|e| e.to_string())?;
    }
    let mut out = BTreeMap::new();
    let mut batch = Vec::new();
    let give_up = Instant::now() + Duration::from_secs(30);
    while out.len() < order.len() {
        if Instant::now() > give_up {
            return Err(format!("{} of {} chunks", out.len(), order.len()));
        }
        service.drain_ready(region, 16, &mut batch);
        for ready in batch.drain(..) {
            if out.insert(ready.pos(), ready).is_some() {
                return Err("a chunk came twice".into());
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    if service.in_flight() != 0 {
        return Err("work left in flight".into());
    }
    Ok(out)
}

fn positions(max: usize) -> impl Strategy<Value = Vec<ChunkPos>> {
    prop::collection::btree_set((-40i32..40, -40i32..40), 1..max)
        .prop_map(|set| set.into_iter().map(|(x, z)| ChunkPos::new(x, z)).collect())
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn arbitrary_operations_keep_every_invariant(data in prop::collection::vec(any::<u8>(), 0..1500)) {
        let generator = flat().unwrap();
        let result = check::run_bytes(generator, &data);
        prop_assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn arbitrary_operations_keep_every_invariant_with_stages(data in prop::collection::vec(any::<u8>(), 0..1500)) {
        let generator = spill().unwrap();
        let result = check::run_bytes(generator, &data);
        prop_assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn dispatch_follows_the_priority_of_the_nearest_requester(
        spots in positions(200),
        centers in prop::collection::vec((-50i32..50, -50i32..50, prop::option::of((-3i8..=3, -3i8..=3))), 1..4),
    ) {
        let settings = Settings { threads: 256, outbox: 1 << 16, ..Settings::default() };
        let mut s = Scheduler::new(&settings);
        for (i, (x, z, heading)) in centers.iter().enumerate() {
            let heading = heading.map(|(a, b)| (f32::from(a), f32::from(b)));
            s.interest(RequesterId(i as u64), ChunkPos::new(*x, *z), heading);
        }
        for (i, pos) in spots.iter().enumerate() {
            for r in 0..centers.len() {
                s.request(
                    Ticket((i * centers.len() + r) as u64),
                    ChunkRequest { pos: *pos, requester: RequesterId(r as u64), region: RegionId(0) },
                );
            }
        }
        let mut out = Vec::new();
        s.pump(&mut out);
        let keys: Vec<u128> = out
            .iter()
            .map(|a| match a {
                Action::Run(w) => (0..centers.len()).map(|r| s.priority(RequesterId(r as u64), w.job.pos)).min().unwrap(),
                Action::Deliver { .. } => panic!("nothing is cached"),
            })
            .collect();
        prop_assert_eq!(keys.len(), spots.len());
        prop_assert!(keys.windows(2).all(|w| w[0] <= w[1]));
    }
}

proptest! {
    #![proptest_config(config(6))]

    #[test]
    fn one_thread_equals_many_and_order_does_not_matter(
        spots in positions(160).prop_shuffle(),
        threads in 2usize..9,
    ) {
        let mut sorted = spots.clone();
        sorted.sort();
        let alone = generate_all(1, &sorted).unwrap();
        let crowd = generate_all(threads, &spots).unwrap();
        prop_assert_eq!(alone.len(), spots.len());
        prop_assert!(alone == crowd);
        let generator = patterned().unwrap();
        for (pos, ready) in &alone {
            prop_assert_eq!(ready, &ChunkReady::Generated(crate::generator::Generator::generate(generator, *pos).unwrap()));
        }
    }
}

proptest! {
    #![proptest_config(config(6))]

    #[test]
    fn staged_chunks_do_not_depend_on_threads_order_or_neighbours(
        spots in prop::collection::btree_set((-12i32..12, -12i32..12), 1..60)
            .prop_map(|set| set.into_iter().map(|(x, z)| ChunkPos::new(x, z)).collect::<Vec<_>>())
            .prop_shuffle(),
        threads in 2usize..9,
        cached in any::<bool>(),
    ) {
        let generator = spill().unwrap();
        let cache = if cached { 8 << 20 } else { 0 };
        let mut sorted = spots.clone();
        sorted.sort();
        let alone = generate_with(Static(generator), 1, cache, &sorted).unwrap();
        let crowd = generate_with(Static(generator), threads, cache, &spots).unwrap();
        prop_assert_eq!(alone.len(), spots.len());
        prop_assert!(alone == crowd);
        for (pos, ready) in &alone {
            let fresh = crate::pipeline::alone(generator, *pos).unwrap();
            prop_assert_eq!(ready, &ChunkReady::Generated(fresh));
        }
    }
}

proptest! {
    #![proptest_config(config(3))]

    #[test]
    fn decorated_chunks_do_not_depend_on_threads_or_order(
        spots in prop::collection::btree_set((-6i32..6, -6i32..6), 1..14)
            .prop_map(|set| set.into_iter().map(|(x, z)| ChunkPos::new(x, z)).collect::<Vec<_>>())
            .prop_shuffle(),
        threads in 2usize..7,
    ) {
        let generator = crate::vanilla::features::hills::Hills::shared().unwrap();
        let mut sorted = spots.clone();
        sorted.sort();
        let alone = generate_with(Static(generator), 1, 0, &sorted).unwrap();
        let crowd = generate_with(Static(generator), threads, 32 << 20, &spots).unwrap();
        prop_assert!(alone == crowd);
        let first = spots[0];
        let fresh = crate::pipeline::alone(generator, first).unwrap();
        prop_assert_eq!(&alone[&first], &ChunkReady::Generated(fresh));
    }
}

#[test]
fn shuffled_operations_deliver_the_same_chunks() {
    let generator = patterned().unwrap();
    let ops: Vec<Op> = (0..60)
        .map(|i| Op::Request {
            requester: (i % 3) as u8,
            x: (i * 7 % 23) - 11,
            z: (i * 5 % 19) - 9,
            region: 0,
        })
        .collect();
    let settings = Settings {
        threads: 2,
        queue: 4096,
        per_player_in_flight: 4096,
        per_player_burst: 4096,
        outbox: 4,
        cache_bytes: 1 << 20,
        ..Settings::default()
    };
    let mut forward = Model::new(generator, settings);
    forward.run(&ops).unwrap();
    let mut reversed_ops = ops.clone();
    reversed_ops.reverse();
    let mut backward = Model::new(generator, settings);
    backward.run(&reversed_ops).unwrap();
    assert_eq!(forward.received(), backward.received());
    let wanted: BTreeSet<ChunkPos> = check::distinct_positions(&ops);
    assert_eq!(
        forward.received().keys().copied().collect::<BTreeSet<_>>(),
        wanted
    );
}
