use super::*;
use crate::testkit::{TestResult, flat, spill};

#[test]
fn deps_cover_the_window() {
    let pos = ChunkPos::new(-3, 8);
    let finish = Job::new(Stage::Finish, pos).deps(true);
    assert_eq!(finish.len(), 10);
    assert_eq!(finish.first(), Some(&Job::new(Stage::Terrain, pos)));
    assert!(finish.iter().skip(1).all(|j| j.stage == Stage::Decorate));
    let decorate = Job::new(Stage::Decorate, pos).deps(true);
    assert_eq!(decorate.len(), 9);
    assert!(Job::new(Stage::Finish, pos).deps(false).is_empty());
    for job in decorate {
        assert!(job.dependents().contains(&Job::new(Stage::Decorate, pos)));
    }
    for job in finish {
        assert!(job.dependents().contains(&Job::new(Stage::Finish, pos)));
    }
}

#[test]
fn mismatched_work_is_refused() -> TestResult {
    let flat = flat().ok_or("no flat generator")?;
    let spill = spill().ok_or("no spill generator")?;
    let pos = ChunkPos::new(2, 2);
    let terrain = Work {
        job: Job::new(Stage::Terrain, pos),
        input: Input::None,
    };
    assert!(run(flat, &terrain).is_err());
    assert!(matches!(run(spill, &terrain)?, Output::Terrain(s) if s.pos() == pos));
    let bare = Work {
        job: Job::new(Stage::Finish, pos),
        input: Input::None,
    };
    assert!(matches!(run(flat, &bare)?, Output::Chunk(c) if c.pos() == pos));
    assert!(run(spill, &bare).is_err());
    let area: Vec<Arc<Snapshot>> = window(ChunkPos::new(9, 9))
        .into_iter()
        .map(|p| spill.terrain(p).map(Arc::new))
        .collect::<Result<_, _>>()?;
    let area: Area = array(area)?;
    let shifted = Work {
        job: Job::new(Stage::Decorate, pos),
        input: Input::Area(Box::new(area)),
    };
    assert!(run(spill, &shifted).is_err());
    Ok(())
}
