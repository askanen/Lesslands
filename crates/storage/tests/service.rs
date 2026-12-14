#![forbid(unsafe_code)]

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use common::*;
use lesslands_storage::store::Identity;
use lesslands_storage::{Opened, Options, Settings, Storage, StoreError, WorldStore};
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::{ChunkReady, ChunkSource, RequesterId, SourceBusy};

#[test]
fn edits_and_generated_chunks_survive_a_restart() -> TestResult {
    let dir = TempDir::new("restart");
    let (states, blocks, flat) = vanilla()?;
    let stone = states.default_state("minecraft:stone").ok_or("stone")?;
    let lines = Arc::new(Lines::default());
    let edited_pos = ChunkPos::new(-40, 7);
    let mut edited = flat.generate(edited_pos);
    edited.set_block(3, 20, 4, stone)?;
    {
        let storage = Storage::start(
            open(dir.path(), &blocks, lines.log())?,
            Settings::default(),
            lines.log(),
        )?;
        let inner = Inner::new(flat.clone());
        let source = storage.source(inner.clone());
        let saver = storage.saver();
        source.request(req(-40, 7, 1))?;
        source.request(req(5, 5, 1))?;
        let first = collect(&source, 2)?;
        assert!(first.iter().all(|r| matches!(r, ChunkReady::Generated(_))));
        assert_eq!(source.in_flight(), 0);
        assert!(saver.save_generated(&flat.generate(ChunkPos::new(5, 5))));
        assert!(saver.save(edited.clone()));
        let round = saver.flush();
        wait_for(|| saver.backlog() == 0 && saver.generated_backlog() == 0)?;
        wait_for(|| !saver.reports().is_empty() || round == 0)?;
        source.request(req(-40, 7, 2))?;
        assert_eq!(
            collect(&source, 1)?,
            vec![ChunkReady::Loaded(edited.clone())]
        );
        let stats = storage.close();
        assert_eq!(stats.saved, 2);
        assert_eq!(stats.failed, 0);
    }
    let storage = Storage::start(
        open(dir.path(), &blocks, lines.log())?,
        Settings::default(),
        lines.log(),
    )?;
    let inner = Inner::new(flat.clone());
    let source = storage.source(inner.clone());
    source.request(req(-40, 7, 1))?;
    source.request(req(5, 5, 1))?;
    source.request(req(6, 5, 1))?;
    let mut got = collect(&source, 3)?;
    got.sort_by_key(|r| (r.pos().x, r.pos().z));
    assert_eq!(
        got,
        vec![
            ChunkReady::Loaded(edited),
            ChunkReady::Loaded(flat.generate(ChunkPos::new(5, 5))),
            ChunkReady::Generated(flat.generate(ChunkPos::new(6, 5))),
        ]
    );
    assert_eq!(inner.requested(), vec![ChunkPos::new(6, 5)]);
    assert_eq!(lines.count(lesslands_storage::Severity::Error), 0);
    Ok(())
}

#[test]
fn unsaved_chunks_are_served_from_memory_before_they_reach_the_disk() -> TestResult {
    let dir = TempDir::new("pending");
    let (states, blocks, flat) = vanilla()?;
    let stone = states.default_state("minecraft:stone").ok_or("stone")?;
    let lines = Arc::new(Lines::default());
    let storage = Storage::start(
        open(dir.path(), &blocks, lines.log())?,
        Settings::default(),
        lines.log(),
    )?;
    let source = storage.source(Inner::new(flat.clone()));
    let saver = storage.saver();
    for n in 0..50 {
        let mut chunk = flat.generate(ChunkPos::new(n, 0));
        chunk.set_block(0, 0, 0, stone)?;
        saver.save(chunk.clone());
        source.request(req(n, 0, 1))?;
        assert_eq!(collect(&source, 1)?, vec![ChunkReady::Loaded(chunk)]);
    }
    assert_eq!(storage.close().saved, 50);
    Ok(())
}

#[test]
fn disk_hits_skip_the_generation_rate_but_count_in_flight() -> TestResult {
    let dir = TempDir::new("limits");
    let (_, blocks, flat) = vanilla()?;
    let lines = Arc::new(Lines::default());
    let storage = Storage::start(
        open(dir.path(), &blocks, lines.log())?,
        Settings {
            per_player_in_flight: 4,
            queue: 100,
        },
        lines.log(),
    )?;
    let inner = Inner::new(flat.clone());
    let source = storage.source(inner.clone());
    let saver = storage.saver();
    for n in 0..8 {
        saver.save_generated(&flat.generate(ChunkPos::new(n, 1)));
    }
    saver.flush();
    wait_for(|| saver.generated_backlog() == 0)?;
    inner.refuse.store(true, Ordering::SeqCst);

    for n in 0..4 {
        source.request(req(n, 9, 1))?;
    }
    assert_eq!(source.request(req(9, 9, 1)), Err(SourceBusy::InFlight));
    wait_for(|| source.in_flight() == 4)?;
    std::thread::sleep(std::time::Duration::from_millis(50));
    let mut none = Vec::new();
    source.drain_ready(R, 10, &mut none);
    assert!(none.is_empty(), "deferred misses wait for the generator");

    for n in 0..4 {
        source.request(req(n, 1, 2))?;
    }
    let hits = collect(&source, 4)?;
    assert!(hits.iter().all(|r| matches!(r, ChunkReady::Loaded(_))));
    assert_eq!(source.request(req(4, 1, 2)).map(|_| ()), Ok(()));
    assert!(matches!(
        collect(&source, 1)?.as_slice(),
        [ChunkReady::Loaded(_)]
    ));

    inner.refuse.store(false, Ordering::SeqCst);
    let generated = collect(&source, 4)?;
    assert!(
        generated
            .iter()
            .all(|r| matches!(r, ChunkReady::Generated(_)))
    );
    wait_for(|| source.in_flight() == 0)?;
    source.request(req(20, 20, 1))?;
    collect(&source, 1)?;
    Ok(())
}

#[test]
fn cancel_and_release_reach_the_generator() -> TestResult {
    let dir = TempDir::new("cancel");
    let (_, blocks, flat) = vanilla()?;
    let lines = Arc::new(Lines::default());
    let storage = Storage::start(
        open(dir.path(), &blocks, lines.log())?,
        Settings::default(),
        lines.log(),
    )?;
    let inner = Inner::new(flat);
    let source = storage.source(inner.clone());
    let ticket = source.request(req(1, 1, 1))?;
    wait_for(|| inner.requested().len() == 1)?;
    source.cancel(ticket);
    assert_eq!(inner.cancelled.lock().map(|v| v.len()).unwrap_or(0), 1);
    source.release(RequesterId(1));
    assert_eq!(
        inner.released.lock().map(|v| v.clone()).unwrap_or_default(),
        vec![RequesterId(1)]
    );
    assert_eq!(source.in_flight(), 0);
    drop(storage);
    assert_eq!(source.request(req(2, 2, 1)), Err(SourceBusy::Closed));
    Ok(())
}

#[test]
fn a_world_refuses_another_seed_generator_or_settings() -> TestResult {
    let dir = TempDir::new("identity");
    let (_, blocks, _) = vanilla()?;
    let lines = Arc::new(Lines::default());
    let spawn = BlockPos::new(0, -60, 0);
    let (store, opened) = WorldStore::open(
        dir.path(),
        &identity(),
        spawn,
        Arc::clone(&blocks),
        Options::default(),
        lines.log(),
    )?;
    assert_eq!(opened, Opened::Created);
    assert!(matches!(
        WorldStore::open(
            dir.path(),
            &identity(),
            spawn,
            Arc::clone(&blocks),
            Options::default(),
            lines.log()
        ),
        Err(StoreError::Locked(_))
    ));
    drop(store);
    for (change, field) in [
        (
            Identity {
                seed: 8,
                ..identity()
            },
            "seed",
        ),
        (
            Identity {
                generator: "vanilla".into(),
                ..identity()
            },
            "generator",
        ),
        (
            Identity {
                generator_settings: "minecraft:stone".into(),
                ..identity()
            },
            "generator settings",
        ),
    ] {
        match WorldStore::open(
            dir.path(),
            &change,
            spawn,
            Arc::clone(&blocks),
            Options::default(),
            lines.log(),
        ) {
            Err(StoreError::Mismatch { field: f, .. }) => assert_eq!(f, field),
            other => return Err(format!("{field}: {other:?}").into()),
        }
    }
    let newer = Identity {
        generator_version: 2,
        ..identity()
    };
    let (store, opened) = WorldStore::open(
        dir.path(),
        &newer,
        BlockPos::new(9, 9, 9),
        Arc::clone(&blocks),
        Options::default(),
        lines.log(),
    )?;
    assert_eq!(
        opened,
        Opened::Existing {
            previous_version: 1
        }
    );
    assert_eq!(store.meta().spawn, spawn);
    assert_eq!(store.meta().generator_version, 2);
    assert!(dir.path().join("players").is_dir());
    Ok(())
}

#[test]
fn one_delivery_answers_every_request_for_a_chunk() -> TestResult {
    let dir = TempDir::new("duplicates");
    let (_, blocks, flat) = vanilla()?;
    let lines = Arc::new(Lines::default());
    let storage = Storage::start(
        open(dir.path(), &blocks, lines.log())?,
        Settings::default(),
        lines.log(),
    )?;
    let inner = Inner::new(flat.clone());
    let source = storage.source(inner.clone());
    source.request(req(3, 3, 1))?;
    source.request(req(3, 3, 2))?;
    wait_for(|| inner.requested().len() == 2)?;
    let got = collect(&source, 1)?;
    assert_eq!(
        got,
        vec![ChunkReady::Generated(flat.generate(ChunkPos::new(3, 3)))]
    );
    let mut more = Vec::new();
    source.drain_ready(R, 10, &mut more);
    assert!(
        more.is_empty(),
        "a second copy reached the region: {more:?}"
    );
    assert_eq!(source.in_flight(), 0);

    storage
        .saver()
        .save_generated(&flat.generate(ChunkPos::new(4, 4)));
    source.request(req(4, 4, 1))?;
    source.request(req(4, 4, 2))?;
    assert_eq!(collect(&source, 1)?.len(), 1);
    std::thread::sleep(std::time::Duration::from_millis(30));
    source.drain_ready(R, 10, &mut more);
    assert!(more.is_empty());
    assert_eq!(source.in_flight(), 0);
    Ok(())
}
