use super::*;
use crate::pipeline::Staged;
use crate::testkit::{TestResult, spill, states};

fn area(center: ChunkPos) -> Result<Area, Box<dyn std::error::Error>> {
    let spill = spill().ok_or("no spill generator")?;
    let snapshots: Vec<Arc<Snapshot>> = window(center)
        .into_iter()
        .map(|p| spill.terrain(p).map(Arc::new))
        .collect::<Result<_, _>>()?;
    snapshots.try_into().map_err(|_| "wrong window".into())
}

#[test]
fn window_indices_round_trip() {
    let center = ChunkPos::new(-5, 7);
    for (i, pos) in window(center).into_iter().enumerate() {
        assert_eq!(index(pos.x - center.x, pos.z - center.z), Some(i));
        assert_eq!(offset(i), (pos.x - center.x, pos.z - center.z));
    }
    assert_eq!(index(2, 0), None);
    assert_eq!(index(0, -2), None);
}

#[test]
fn the_view_stays_inside_its_window() -> TestResult {
    let spill = spill().ok_or("no spill generator")?;
    let states = states().ok_or("no states")?;
    let center = ChunkPos::new(3, -2);
    let area = area(center)?;
    let mut view = View::new(&area, spill.traits());
    let glass = states.default_state("minecraft:glass").ok_or("glass")?;
    let (x0, z0) = (center.x * 16 - 16, center.z * 16 - 16);
    assert!(view.set(x0, 0, z0, glass, Rule::Always));
    assert!(view.set(x0 + 47, 319, z0 + 47, glass, Rule::Always));
    assert!(!view.set(x0 - 1, 0, z0, glass, Rule::Always));
    assert!(!view.set(x0, 0, z0 + 48, glass, Rule::Always));
    assert!(!view.set(x0, 320, z0, glass, Rule::Always));
    assert!(!view.set(x0, -65, z0, glass, Rule::Always));
    assert_eq!(view.get(x0, 0, z0), Some(glass));
    assert_eq!(view.get(x0 - 1, 0, z0), None);
    assert_eq!(
        view.height(Heightmap::WorldSurface, x0 + 47, z0 + 47),
        Some(320)
    );
    let log = view.into_log().ok_or("overflow")?;
    assert_eq!(log.len(), 2);
    assert_eq!(log.bucket(0).len(), 1);
    assert_eq!(log.bucket(8).len(), 1);
    Ok(())
}

#[test]
fn rules_are_checked_against_the_view_and_the_merge() -> TestResult {
    let spill = spill().ok_or("no spill generator")?;
    let states = states().ok_or("no states")?;
    let center = ChunkPos::new(0, 0);
    let area = area(center)?;
    let traits = spill.traits();
    let glass = states.default_state("minecraft:glass").ok_or("glass")?;
    let gold = states.default_state("minecraft:gold_block").ok_or("gold")?;
    let air = states.air();
    let mut view = View::new(&area, traits);
    assert!(!view.set(1, 100, 1, glass, Rule::Class(1)));
    assert!(view.set(1, 100, 1, glass, Rule::Class(0)));
    assert!(!view.set(1, 100, 1, gold, Rule::Exact(air)));
    assert!(view.set(1, 100, 1, gold, Rule::Exact(glass)));
    let first = Arc::new(view.into_log().ok_or("overflow")?);
    let empty = Arc::new(WriteLog::new(ChunkPos::new(0, 0)));
    let logs: Logs = window(center).map(|p| {
        if p == center {
            Arc::clone(&first)
        } else {
            Arc::new(WriteLog::new(p))
        }
    });
    let terrain = area.get(4).ok_or("center")?;
    let merged = merge(terrain, &logs, traits);
    assert_eq!(merged.block(1, 100, 1), Some(gold));
    assert_eq!(empty.len(), 0);
    Ok(())
}

#[test]
fn heightmaps_follow_the_writes() -> TestResult {
    let spill = spill().ok_or("no spill generator")?;
    let states = states().ok_or("no states")?;
    let area = area(ChunkPos::new(0, 0))?;
    let mut view = View::new(&area, spill.traits());
    let ground = view.height(Heightmap::WorldSurface, 5, 5).ok_or("height")?;
    let floor = view.height(Heightmap::OceanFloor, 5, 5).ok_or("height")?;
    assert!(ground > MIN_Y && floor <= ground);
    let glass = states.default_state("minecraft:glass").ok_or("glass")?;
    assert!(view.set(5, ground + 10, 5, glass, Rule::Always));
    assert_eq!(
        view.height(Heightmap::WorldSurface, 5, 5),
        Some(ground + 11)
    );
    assert_eq!(view.height(Heightmap::OceanFloor, 5, 5), Some(ground + 11));
    assert_eq!(view.height(Heightmap::WorldSurface, 6, 5), Some(ground));
    Ok(())
}

#[test]
fn merge_order_does_not_depend_on_log_positions() -> TestResult {
    let spill = spill().ok_or("no spill generator")?;
    let center = ChunkPos::new(1, 1);
    let terrain = spill.terrain(center)?;
    let mut logs = Vec::new();
    for n in window(center) {
        logs.push(Arc::new(spill.decorate(n, &area(n)?)?));
    }
    let forward: Logs = logs.clone().try_into().map_err(|_| "window")?;
    logs.reverse();
    let backward: Logs = logs.try_into().map_err(|_| "window")?;
    let a = merge(&terrain, &forward, spill.traits());
    let b = merge(&terrain, &backward, spill.traits());
    assert_eq!(a, b);
    assert_ne!(&a, terrain.chunk());
    Ok(())
}
