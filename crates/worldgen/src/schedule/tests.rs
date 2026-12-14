use super::*;
use crate::pipeline::{self, Output};
use crate::testkit::{TestResult, chunk, spill};

const R: RegionId = RegionId(0);

fn settings(threads: usize, outbox: usize) -> Settings {
    Settings {
        threads,
        outbox,
        cache_bytes: 1 << 20,
        radius_limit: 1000,
        ..Settings::default()
    }
}

fn req(x: i32, z: i32, requester: u64) -> ChunkRequest {
    ChunkRequest {
        pos: ChunkPos::new(x, z),
        requester: RequesterId(requester),
        region: R,
    }
}

fn pump(s: &mut Scheduler) -> Vec<Action> {
    let mut out = Vec::new();
    s.pump(&mut out);
    out
}

fn runs(actions: &[Action]) -> Vec<ChunkPos> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Run(w) => Some(w.job.pos),
            Action::Deliver { .. } => None,
        })
        .collect()
}

fn finish(pos: ChunkPos) -> Job {
    Job::new(Stage::Finish, pos)
}

fn complete(s: &mut Scheduler, pos: ChunkPos) -> Result<Option<Action>, &'static str> {
    Ok(s.done(
        finish(pos),
        Ok(Output::Chunk(chunk(pos).ok_or("no flat generator")?)),
    ))
}

#[test]
fn duplicate_requests_share_one_task() -> TestResult {
    let mut s = Scheduler::new(&settings(1, 16));
    s.interest(RequesterId(1), ChunkPos::new(0, 0), None);
    s.request(Ticket(1), req(3, 3, 1));
    s.request(Ticket(2), req(3, 3, 2));
    s.request(Ticket(2), req(9, 9, 2));
    assert_eq!(s.tasks(), 1);
    assert_eq!(runs(&pump(&mut s)), vec![ChunkPos::new(3, 3)]);
    assert!(pump(&mut s).is_empty());
    let pos = ChunkPos::new(3, 3);
    let Some(Action::Deliver { tickets, ready, .. }) = complete(&mut s, pos)? else {
        return Err("no delivery".into());
    };
    assert_eq!(tickets, vec![Ticket(1), Ticket(2)]);
    assert!(matches!(ready, ChunkReady::Generated(ref c) if c.pos() == pos));
    assert_eq!((s.tasks(), s.tickets(), s.running()), (0, 0, 0));
    assert_eq!(s.occupancy(R), 1);
    s.drained(R, 1);
    assert_eq!(s.occupancy(R), 0);
    Ok(())
}

#[test]
fn cancelled_before_start_never_runs() {
    let mut s = Scheduler::new(&settings(1, 16));
    s.request(Ticket(1), req(0, 0, 1));
    s.request(Ticket(2), req(0, 0, 2));
    s.cancel(Ticket(1));
    assert_eq!(s.tasks(), 1);
    s.cancel(Ticket(2));
    s.cancel(Ticket(2));
    assert_eq!((s.tasks(), s.tickets()), (0, 0));
    assert!(pump(&mut s).is_empty());
    assert_eq!(s.occupancy(R), 0);
}

#[test]
fn cancelled_while_running_lands_in_the_cache() -> TestResult {
    let mut s = Scheduler::new(&settings(1, 16));
    let pos = ChunkPos::new(5, -5);
    s.request(Ticket(1), req(5, -5, 1));
    assert_eq!(runs(&pump(&mut s)), vec![pos]);
    s.cancel(Ticket(1));
    assert_eq!(s.tasks(), 1);
    assert_eq!(complete(&mut s, pos)?, None);
    assert_eq!((s.tasks(), s.running(), s.occupancy(R)), (0, 0, 0));
    assert!(s.cached(pos));
    s.request(Ticket(2), req(5, -5, 1));
    let actions = pump(&mut s);
    assert!(runs(&actions).is_empty());
    assert!(matches!(
        actions.as_slice(),
        [Action::Deliver { ready: ChunkReady::Generated(c), tickets, .. }]
            if c.pos() == pos && tickets == &[Ticket(2)]
    ));
    Ok(())
}

#[test]
fn failures_and_wrong_chunks_are_refused() -> TestResult {
    let mut s = Scheduler::new(&settings(2, 16));
    s.request(Ticket(1), req(1, 0, 1));
    s.request(Ticket(2), req(2, 0, 1));
    assert_eq!(runs(&pump(&mut s)).len(), 2);
    assert!(matches!(
        s.done(finish(ChunkPos::new(1, 0)), Err(GenerateError::Panicked)),
        Some(Action::Deliver {
            ready: ChunkReady::Refused(_, RefuseReason::Failed),
            ..
        })
    ));
    let wrong = chunk(ChunkPos::new(7, 7)).ok_or("no flat generator")?;
    assert!(matches!(
        s.done(finish(ChunkPos::new(2, 0)), Ok(Output::Chunk(wrong))),
        Some(Action::Deliver {
            ready: ChunkReady::Refused(_, RefuseReason::Failed),
            ..
        })
    ));
    assert!(!s.cached(ChunkPos::new(7, 7)));
    assert_eq!(
        s.done(finish(ChunkPos::new(2, 0)), Err(GenerateError::Panicked)),
        None
    );
    assert_eq!(s.running(), 0);
    Ok(())
}

#[test]
fn nearest_first_then_the_travel_direction() {
    let mut s = Scheduler::new(&settings(64, 4096));
    s.interest(RequesterId(1), ChunkPos::new(10, 10), None);
    let mut n = 0;
    for x in (0..=20).rev() {
        for z in 0..=20 {
            n += 1;
            s.request(Ticket(n), req(x, z, 1));
        }
    }
    let order = runs(&pump(&mut s));
    assert_eq!(order.len(), 128);
    let d2 = |p: &ChunkPos| (p.x - 10).pow(2) + (p.z - 10).pow(2);
    assert!(
        order
            .windows(2)
            .all(|w| matches!(w, [a, b] if d2(a) <= d2(b)))
    );
    assert_eq!(order.first(), Some(&ChunkPos::new(10, 10)));

    let mut s = Scheduler::new(&settings(1, 4096));
    s.interest(RequesterId(1), ChunkPos::new(0, 0), Some((1.0, 0.0)));
    s.request(Ticket(1), req(-3, 0, 1));
    s.request(Ticket(2), req(4, 0, 1));
    s.request(Ticket(3), req(0, 3, 1));
    assert!(
        s.priority(RequesterId(1), ChunkPos::new(4, 0))
            < s.priority(RequesterId(1), ChunkPos::new(-3, 0))
    );
    assert_eq!(
        runs(&pump(&mut s)),
        vec![ChunkPos::new(4, 0), ChunkPos::new(0, 3)]
    );
}

#[test]
fn moving_re_keys_the_queue() -> TestResult {
    let mut s = Scheduler::new(&settings(1, 4096));
    s.interest(RequesterId(1), ChunkPos::new(0, 0), None);
    for (n, x) in (0..10).enumerate() {
        s.request(Ticket(n as u64), req(x * 10, 0, 1));
    }
    assert_eq!(
        runs(&pump(&mut s)),
        vec![ChunkPos::new(0, 0), ChunkPos::new(10, 0)]
    );
    s.interest(RequesterId(1), ChunkPos::new(90, 0), Some((1.0, 0.0)));
    assert!(pump(&mut s).is_empty());
    complete(&mut s, ChunkPos::new(0, 0))?;
    assert_eq!(runs(&pump(&mut s)), vec![ChunkPos::new(90, 0)]);
    complete(&mut s, ChunkPos::new(10, 0))?;
    assert_eq!(runs(&pump(&mut s)), vec![ChunkPos::new(80, 0)]);
    Ok(())
}

#[test]
fn a_nearer_requester_raises_a_shared_task() {
    let mut s = Scheduler::new(&settings(1, 4096));
    s.interest(RequesterId(1), ChunkPos::new(0, 0), None);
    s.interest(RequesterId(2), ChunkPos::new(50, 0), None);
    s.request(Ticket(1), req(48, 0, 1));
    s.request(Ticket(2), req(5, 0, 1));
    s.request(Ticket(3), req(48, 0, 2));
    assert_eq!(
        runs(&pump(&mut s)),
        vec![ChunkPos::new(48, 0), ChunkPos::new(5, 0)]
    );
}

#[test]
fn full_outboxes_hold_new_work() -> TestResult {
    let mut s = Scheduler::new(&settings(8, 2));
    for n in 0..5 {
        s.request(Ticket(n), req(n as i32, 0, 1));
    }
    let first = runs(&pump(&mut s));
    assert_eq!(first.len(), 2);
    for pos in first {
        assert!(matches!(
            complete(&mut s, pos)?,
            Some(Action::Deliver { .. })
        ));
    }
    assert!(pump(&mut s).is_empty());
    s.drained(R, 1);
    assert_eq!(runs(&pump(&mut s)).len(), 1);
    s.drained(R, 1);
    assert_eq!(runs(&pump(&mut s)).len(), 1);
    assert!(pump(&mut s).is_empty());
    Ok(())
}

#[test]
fn the_radius_limit_refuses_at_once() {
    let mut s = Scheduler::new(&settings(1, 16));
    s.request(Ticket(1), req(1001, 0, 1));
    s.request(Ticket(2), req(0, -1001, 1));
    s.request(Ticket(3), req(1000, -1000, 1));
    let actions = pump(&mut s);
    let refused = actions
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::Deliver {
                    ready: ChunkReady::Refused(_, RefuseReason::OutsideLimit),
                    ..
                }
            )
        })
        .count();
    assert_eq!(refused, 2);
    assert_eq!(runs(&actions), vec![ChunkPos::new(1000, -1000)]);
}

#[test]
fn release_drops_every_ticket_of_a_requester() {
    let mut s = Scheduler::new(&settings(1, 16));
    s.interest(RequesterId(1), ChunkPos::new(0, 0), None);
    for n in 0..4 {
        s.request(Ticket(n), req(n as i32, 0, 1));
    }
    s.request(Ticket(9), req(3, 0, 2));
    assert_eq!(
        runs(&pump(&mut s)),
        vec![ChunkPos::new(0, 0), ChunkPos::new(1, 0)]
    );
    s.release(RequesterId(1));
    assert_eq!(s.tickets(), 1);
    assert_eq!(s.tasks(), 3);
    assert_eq!(s.priority(RequesterId(1), ChunkPos::new(0, 0)), NO_INTEREST);
}

#[test]
fn hostile_headings_are_ignored() {
    let mut s = Scheduler::new(&settings(1, 16));
    let pos = ChunkPos::new(3, 4);
    s.interest(RequesterId(1), ChunkPos::new(0, 0), None);
    let plain = s.priority(RequesterId(1), pos);
    for heading in [
        (f32::NAN, 1.0),
        (f32::INFINITY, 0.0),
        (0.0, 0.0),
        (1e-30, 0.0),
    ] {
        s.interest(RequesterId(1), ChunkPos::new(0, 0), Some(heading));
        assert_eq!(s.priority(RequesterId(1), pos), plain);
    }
    s.interest(
        RequesterId(1),
        ChunkPos::new(i32::MIN, i32::MIN),
        Some((1.0, 1.0)),
    );
    let far = s.priority(RequesterId(1), ChunkPos::new(i32::MAX, i32::MAX));
    assert!(far < NO_INTEREST);
}

fn staged(threads: usize, outbox: usize) -> Scheduler {
    Scheduler::with_stages(
        &Settings {
            cache_bytes: 64 << 20,
            ..settings(threads, outbox)
        },
        true,
    )
}

fn stages(actions: &[Action], stage: Stage) -> usize {
    actions
        .iter()
        .filter(|a| matches!(a, Action::Run(w) if w.job.stage == stage))
        .count()
}

struct Drive {
    deliveries: Vec<(ChunkReady, Vec<Ticket>)>,
    ran: Vec<Job>,
}

fn drive(s: &mut Scheduler, first: Vec<Action>) -> Result<Drive, &'static str> {
    let generator = spill().ok_or("no spill generator")?;
    let mut pending = first;
    let mut out = Drive {
        deliveries: Vec::new(),
        ran: Vec::new(),
    };
    for _ in 0..10_000 {
        let mut works = Vec::new();
        for action in pending.drain(..) {
            match action {
                Action::Run(work) => works.push(work),
                Action::Deliver { ready, tickets, .. } => out.deliveries.push((ready, tickets)),
            }
        }
        if works.is_empty() {
            pending = pump(s);
            if pending.is_empty() {
                return Ok(out);
            }
            continue;
        }
        for work in works {
            out.ran.push(work.job);
            let result = pipeline::run(generator, &work);
            if let Some(action) = s.done(work.job, result) {
                pending.push(action);
            }
        }
        pending.extend(pump(s));
    }
    Err("the graph never settled")
}

#[test]
fn a_staged_chunk_waits_for_its_window() -> TestResult {
    let mut s = staged(16, 16);
    let pos = ChunkPos::new(4, -2);
    s.request(Ticket(1), req(4, -2, 1));
    let first = pump(&mut s);
    assert_eq!(stages(&first, Stage::Terrain), 25);
    assert_eq!(
        stages(&first, Stage::Decorate) + stages(&first, Stage::Finish),
        0
    );
    assert_eq!(s.nodes(), 35);
    let run = drive(&mut s, first)?;
    assert_eq!(run.ran.len(), 35);
    let generator = spill().ok_or("no spill generator")?;
    assert_eq!(
        run.deliveries,
        vec![(
            ChunkReady::Generated(pipeline::alone(generator, pos)?),
            vec![Ticket(1)]
        )]
    );
    assert_eq!(
        (s.nodes(), s.pinned(), s.tasks(), s.running()),
        (0, 0, 0, 0)
    );
    assert_eq!(s.stage_cache().len(), 34);
    Ok(())
}

#[test]
fn neighbours_reuse_cached_stages() -> TestResult {
    let mut s = staged(16, 16);
    s.request(Ticket(1), req(0, 0, 1));
    let first = pump(&mut s);
    drive(&mut s, first)?;
    s.request(Ticket(2), req(1, 0, 1));
    let second = pump(&mut s);
    let run = drive(&mut s, second)?;
    let count = |stage| run.ran.iter().filter(|j| j.stage == stage).count();
    assert_eq!(
        (
            count(Stage::Terrain),
            count(Stage::Decorate),
            count(Stage::Finish)
        ),
        (5, 3, 1)
    );
    s.request(Ticket(3), req(0, 0, 1));
    let again = pump(&mut s);
    assert!(runs(&again).is_empty());
    assert_eq!(again.len(), 1);
    Ok(())
}

#[test]
fn cancelling_mid_graph_releases_every_node() -> TestResult {
    let mut s = staged(4, 16);
    s.request(Ticket(1), req(0, 0, 1));
    s.request(Ticket(2), req(2, 0, 1));
    let first = pump(&mut s);
    assert_eq!(runs(&first).len(), s.max_running());
    s.cancel(Ticket(1));
    s.cancel(Ticket(2));
    assert_eq!(s.tasks(), 0);
    let run = drive(&mut s, first)?;
    assert!(run.deliveries.is_empty());
    assert!(run.ran.iter().all(|j| j.stage == Stage::Terrain));
    assert_eq!((s.nodes(), s.pinned(), s.running()), (0, 0, 0));
    assert_eq!(s.stage_cache().len(), s.max_running());
    Ok(())
}

#[test]
fn a_failed_stage_refuses_every_chunk_that_needs_it() -> TestResult {
    let states = crate::testkit::states().ok_or("no states")?;
    let broken = crate::check::Spill::new(states)
        .ok_or("no spill generator")?
        .breaking_at(ChunkPos::new(1, 1));
    let mut s = staged(64, 16);
    s.request(Ticket(1), req(0, 0, 1));
    s.request(Ticket(2), req(-3, 0, 1));
    s.request(Ticket(3), req(3, 3, 1));
    let mut pending = pump(&mut s);
    let mut deliveries = Vec::new();
    for _ in 0..100 {
        let mut next = Vec::new();
        for action in pending.drain(..) {
            match action {
                Action::Run(work) => {
                    let result = pipeline::run(&broken, &work);
                    next.extend(s.done(work.job, result));
                }
                Action::Deliver { ready, .. } => deliveries.push(ready),
            }
        }
        next.extend(pump(&mut s));
        if next.is_empty() {
            break;
        }
        pending = next;
    }
    deliveries.sort_by_key(ChunkReady::pos);
    assert!(matches!(
        deliveries.as_slice(),
        [
            ChunkReady::Generated(a),
            ChunkReady::Refused(b, RefuseReason::Failed),
            ChunkReady::Refused(c, RefuseReason::Failed),
        ] if a.pos() == ChunkPos::new(-3, 0) && *b == ChunkPos::new(0, 0) && *c == ChunkPos::new(3, 3)
    ));
    assert_eq!(
        (s.nodes(), s.pinned(), s.tasks(), s.running()),
        (0, 0, 0, 0)
    );
    Ok(())
}

#[test]
fn a_full_outbox_also_holds_the_stages_behind_it() -> TestResult {
    let mut s = staged(16, 1);
    s.request(Ticket(1), req(0, 0, 1));
    s.request(Ticket(2), req(10, 0, 1));
    let first = pump(&mut s);
    let run = drive(&mut s, first)?;
    assert_eq!(run.deliveries.len(), 1);
    assert_eq!(
        run.ran.iter().filter(|j| j.stage == Stage::Finish).count(),
        1
    );
    assert!(run.ran.len() <= 35 + s.max_running());
    s.drained(R, 1);
    let rest = pump(&mut s);
    let run = drive(&mut s, rest)?;
    assert_eq!(run.deliveries.len(), 1);
    assert_eq!((s.nodes(), s.pinned(), s.tasks()), (0, 0, 0));
    Ok(())
}

#[test]
fn outside_and_cached_chunks_skip_the_graph() -> TestResult {
    let mut s = staged(4, 16);
    s.request(Ticket(1), req(1001, 0, 1));
    let actions = pump(&mut s);
    assert!(matches!(
        actions.as_slice(),
        [Action::Deliver {
            ready: ChunkReady::Refused(_, RefuseReason::OutsideLimit),
            ..
        }]
    ));
    assert_eq!(s.nodes(), 0);
    let mut s = staged(4, 16);
    s.request(Ticket(1), req(1000, 0, 1));
    let first = pump(&mut s);
    drive(&mut s, first)?;
    assert!(s.cached(ChunkPos::new(1000, 0)));
    s.drained(R, 1);
    s.request(Ticket(2), req(1000, 0, 2));
    assert_eq!(s.nodes(), 1);
    let actions = pump(&mut s);
    assert!(matches!(
        actions.as_slice(),
        [Action::Deliver {
            ready: ChunkReady::Generated(_),
            ..
        }]
    ));
    assert_eq!(s.nodes(), 0);
    Ok(())
}
