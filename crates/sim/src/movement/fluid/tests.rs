use super::*;
use crate::movement::physics::{StepOutcome, step};
use crate::movement::testkit::{TestResult, TestWorld};

const UNLOADED: &str = "unloaded";

fn water(depth: u8) -> Fluid {
    Fluid::new(FluidKind::Water, depth)
}

fn lake() -> TestWorld {
    let mut world = TestWorld::flat();
    world.pool((-8, -6, -8), (8, -1, 8), FluidKind::Water);
    world
}

fn run(b: &mut Body, c: &Controls, world: &TestWorld, ticks: usize) {
    for _ in 0..ticks {
        assert_eq!(step(b, c, world), StepOutcome::Moved);
    }
}

fn swim(pitch: f32) -> Controls {
    Controls {
        raw_move: Vec2 { x: 0.0, y: 1.0 },
        yaw: -90.0,
        pitch,
        ..Controls::default()
    }
}

#[test]
fn flow_runs_toward_lower_levels() -> TestResult {
    let mut world = TestWorld::flat();
    world.set_fluid(0, 0, 0, water(0));
    world.set_fluid(1, 0, 0, water(1));
    assert_eq!(
        flow(&world, BlockPos::new(0, 0, 0), water(0)).ok_or(UNLOADED)?,
        vec3(1.0, 0.0, 0.0)
    );
    world.set_fluid(-1, 0, 0, water(1));
    assert_eq!(
        flow(&world, BlockPos::new(0, 0, 0), water(0)).ok_or(UNLOADED)?,
        Vec3::default()
    );
    world.set_fluid(0, 0, 1, water(1));
    assert_eq!(
        flow(&world, BlockPos::new(0, 0, 0), water(0)).ok_or(UNLOADED)?,
        vec3(0.0, 0.0, 1.0)
    );
    Ok(())
}

#[test]
fn flow_falls_into_a_drop_and_stops_at_walls() -> TestResult {
    let mut world = TestWorld::flat();
    world.floor_top = -5;
    world.set_fluid(0, 0, 0, water(2));
    world.set_fluid(1, -1, 0, water(8));
    assert_eq!(
        flow(&world, BlockPos::new(0, 0, 0), water(2)).ok_or(UNLOADED)?,
        vec3(1.0, 0.0, 0.0)
    );
    world.set(1, 0, 0, Shape::Full);
    assert_eq!(
        flow(&world, BlockPos::new(0, 0, 0), water(2)).ok_or(UNLOADED)?,
        Vec3::default()
    );
    world.set(1, 0, 0, TestWorld::slab());
    assert_eq!(
        flow(&world, BlockPos::new(0, 0, 0), water(2)).ok_or(UNLOADED)?,
        vec3(1.0, 0.0, 0.0)
    );
    Ok(())
}

#[test]
fn lava_does_not_steer_water() -> TestResult {
    let mut world = TestWorld::flat();
    world.set_fluid(0, 0, 0, water(0));
    world.set_fluid(1, 0, 0, Fluid::new(FluidKind::Lava, 4));
    assert_eq!(
        flow(&world, BlockPos::new(0, 0, 0), water(0)).ok_or(UNLOADED)?,
        Vec3::default()
    );
    Ok(())
}

#[test]
fn falling_water_beside_a_wall_pulls_down() -> TestResult {
    let mut world = TestWorld::flat();
    world.set_fluid(0, 3, 0, water(8));
    assert_eq!(
        flow(&world, BlockPos::new(0, 3, 0), water(8)).ok_or(UNLOADED)?,
        Vec3::default()
    );
    world.set(1, 4, 0, Shape::Full);
    assert_eq!(
        flow(&world, BlockPos::new(0, 3, 0), water(8)).ok_or(UNLOADED)?,
        vec3(0.0, -1.0, 0.0)
    );
    Ok(())
}

#[test]
fn contact_follows_the_surface_height() -> TestResult {
    let mut world = TestWorld::flat();
    let body = Body::at_feet(vec3(0.5, 0.0, 0.5));
    assert!(
        !touching(&world, &body.bounds, FluidKind::Water)
            .ok_or(UNLOADED)?
            .touching
    );
    world.set_fluid(0, 0, 0, water(6));
    assert!(
        !touching(&world, &body.bounds, FluidKind::Water)
            .ok_or(UNLOADED)?
            .touching
    );
    world.set_fluid(0, 0, 0, water(5));
    let contact = touching(&world, &body.bounds, FluidKind::Water).ok_or(UNLOADED)?;
    assert!(contact.touching);
    assert_eq!(contact.push, Vec3::default());
    assert!(
        !touching(&world, &body.bounds, FluidKind::Lava)
            .ok_or(UNLOADED)?
            .touching
    );
    world.set_fluid(0, 0, 0, Fluid::new(FluidKind::Lava, 0));
    assert!(
        touching(&world, &body.bounds, FluidKind::Lava)
            .ok_or(UNLOADED)?
            .touching
    );
    assert!(
        !touching(&world, &body.bounds, FluidKind::Water)
            .ok_or(UNLOADED)?
            .touching
    );
    Ok(())
}

#[test]
fn push_has_the_vanilla_strength() -> TestResult {
    let mut world = TestWorld::flat();
    world.set_fluid(0, 0, 0, water(0));
    world.set_fluid(1, 0, 0, water(1));
    let body = Body::at_feet(vec3(0.5, 0.0, 0.5));
    let contact = touching(&world, &body.bounds, FluidKind::Water).ok_or(UNLOADED)?;
    assert_eq!(contact.push, vec3(WATER_FLOW_STRENGTH, 0.0, 0.0));
    Ok(())
}

#[test]
fn eye_is_under_water_only_below_the_surface() -> TestResult {
    let mut world = TestWorld::flat();
    let mut body = Body::at_feet(vec3(0.5, 0.0, 0.5));
    world.set_fluid(0, 0, 0, water(0));
    assert_eq!(eye_fluid(&world, &body).ok_or(UNLOADED)?, None);
    world.set_fluid(0, 1, 0, water(4));
    assert_eq!(eye_fluid(&world, &body).ok_or(UNLOADED)?, None);
    world.set_fluid(0, 1, 0, water(2));
    assert_eq!(
        eye_fluid(&world, &body).ok_or(UNLOADED)?,
        Some(FluidKind::Water)
    );
    world.set_fluid(0, 1, 0, Fluid::new(FluidKind::Lava, 0));
    assert_eq!(
        eye_fluid(&world, &body).ok_or(UNLOADED)?,
        Some(FluidKind::Lava)
    );
    body.sneaking = true;
    body.fit_height();
    world.set_fluid(0, 1, 0, water(7));
    assert_eq!(eye_fluid(&world, &body).ok_or(UNLOADED)?, None);
    world.set_fluid(0, 1, 0, water(6));
    assert_eq!(
        eye_fluid(&world, &body).ok_or(UNLOADED)?,
        Some(FluidKind::Water)
    );
    Ok(())
}

#[test]
fn any_liquid_sees_partial_blocks() -> TestResult {
    let mut world = TestWorld::flat();
    world.set_fluid(2, 0, 0, water(7));
    let low = Aabb::new(vec3(2.1, 0.0, 0.1), vec3(2.4, 0.2, 0.4));
    let high = Aabb::new(vec3(2.1, 0.3, 0.1), vec3(2.4, 0.9, 0.4));
    assert_eq!(any_liquid(&world, &low), Some(true));
    assert_eq!(any_liquid(&world, &high), Some(false));
    Ok(())
}

#[test]
fn huge_or_unloaded_scans_are_refused() {
    let mut world = lake();
    let huge = Aabb::new(vec3(-50.0, -50.0, -50.0), vec3(50.0, 50.0, 50.0));
    assert_eq!(touching(&world, &huge, FluidKind::Water), None);
    assert_eq!(any_liquid(&world, &huge), None);
    world.loaded = -1;
    let body = Body::at_feet(vec3(0.5, -3.0, 0.5));
    assert_eq!(touching(&world, &body.bounds, FluidKind::Water), None);
    assert_eq!(eye_fluid(&world, &body), None);
}

#[test]
fn the_sine_table_matches_known_angles() {
    assert_eq!(mc_sin(0.0), 0.0);
    assert!((mc_sin(PI / 2.0) - 1.0).abs() < 1e-6);
    assert!((mc_sin(-PI / 6.0) + 0.5).abs() < 1e-3);
}

#[test]
fn still_water_sinks_slowly_to_the_floor() {
    let world = lake();
    let mut b = Body::at_feet(vec3(0.5, -2.0, 0.5));
    run(&mut b, &Controls::default(), &world, 10);
    assert!(b.in_water && b.medium == Medium::Water);
    assert!(b.velocity.y < 0.0 && b.velocity.y > -0.03);
    run(&mut b, &Controls::default(), &world, 200);
    assert_eq!(b.feet().y, -6.0);
    assert!(b.on_ground);
}

#[test]
fn holding_jump_rises_and_bobs_at_the_surface() {
    let world = lake();
    let mut b = Body::at_feet(vec3(0.5, -5.0, 0.5));
    let up = Controls {
        jump_held: true,
        ..Controls::default()
    };
    run(&mut b, &up, &world, 60);
    let mut highest = f32::MIN;
    let mut lowest = f32::MAX;
    for _ in 0..60 {
        run(&mut b, &up, &world, 1);
        highest = highest.max(b.feet().y);
        lowest = lowest.min(b.feet().y);
    }
    assert!(highest > -1.0 && highest < 0.5, "{highest}");
    assert!(lowest > -1.5, "{lowest}");
}

#[test]
fn sprint_swimming_lowers_the_box_and_follows_the_pitch() {
    let world = lake();
    let mut b = Body::at_feet(vec3(-6.5, -3.0, 0.5));
    let start = Controls {
        sprint_start: true,
        swim_start: true,
        ..swim(45.0)
    };
    run(&mut b, &start, &world, 1);
    assert!(b.swimming && b.swim_pose());
    assert!((b.bounds.max.y - b.bounds.min.y - CRAWLING_HEIGHT).abs() < 1e-4);
    assert_eq!(b.eye_height(), COMPACT_EYE_HEIGHT);
    let y = b.feet().y;
    run(&mut b, &swim(45.0), &world, 10);
    assert!(b.feet().y < y - 0.5);
    let y = b.feet().y;
    run(&mut b, &swim(-45.0), &world, 15);
    assert!(b.feet().y > y + 0.5);
    let horizontal = b.velocity.x;
    assert!(horizontal > 0.1, "{horizontal}");
    let stop = Controls {
        swim_stop: true,
        ..swim(0.0)
    };
    run(&mut b, &stop, &world, 1);
    assert!(!b.swimming);
    assert!((b.bounds.max.y - b.bounds.min.y - STANDING_HEIGHT).abs() < 1e-4);
}

#[test]
fn swimming_on_land_keeps_the_standing_box() {
    let world = TestWorld::flat();
    let mut b = Body::at_feet(vec3(0.5, 0.0, 0.5));
    b.on_ground = true;
    let start = Controls {
        sprint_start: true,
        swim_start: true,
        ..swim(0.0)
    };
    run(&mut b, &start, &world, 1);
    assert!(b.swimming && !b.swim_pose());
    assert_eq!(b.bounds.max.y - b.bounds.min.y, STANDING_HEIGHT);
}

#[test]
fn the_swim_pose_survives_a_short_gap_then_stands_up() {
    let mut world = TestWorld::flat();
    world.pool((0, 0, -2), (3, 0, 2), FluidKind::Water);
    let mut b = Body::at_feet(vec3(1.5, 0.2, 0.5));
    let start = Controls {
        sprint_start: true,
        swim_start: true,
        ..swim(0.0)
    };
    run(&mut b, &start, &world, 1);
    assert!(b.swim_pose());
    let (mut grace, mut stood) = (false, false);
    for _ in 0..120 {
        run(&mut b, &swim(0.0), &world, 1);
        grace |= !b.in_water && b.swim_pose();
        stood |= !b.in_water && !b.swim_pose() && b.pose_height() == STANDING_HEIGHT;
    }
    assert!(b.feet().x > 4.3, "{:?}", b.feet());
    assert!(grace && stood);
}

#[test]
fn a_ceiling_keeps_the_player_crawling_after_a_swim() {
    let mut world = TestWorld::flat();
    world.pool((0, 0, -1), (1, 0, 1), FluidKind::Water);
    for x in 0..8 {
        world.set(x, 1, 0, Shape::Full);
    }
    let mut b = Body::at_feet(vec3(0.5, 0.0, 0.5));
    let start = Controls {
        sprint_start: true,
        swim_start: true,
        ..swim(0.0)
    };
    run(&mut b, &start, &world, 1);
    run(&mut b, &swim(0.0), &world, 40);
    assert!(!b.swim_pose());
    assert!(b.crawling);
    assert!((b.bounds.max.y - b.bounds.min.y - CRAWLING_HEIGHT).abs() < 1e-4);
    assert!(b.bounds.max.y <= 1.0);
}

#[test]
fn pushing_a_wall_from_the_water_hops_out() {
    let mut world = TestWorld::flat();
    world.pool((-8, -2, -8), (3, -1, 8), FluidKind::Water);
    let mut b = Body::at_feet(vec3(0.5, -1.5, 0.5));
    let mut hopped = false;
    let out = Controls {
        jump_held: true,
        ..swim(0.0)
    };
    for _ in 0..80 {
        run(&mut b, &out, &world, 1);
        hopped |= b.velocity.y > 0.2;
    }
    assert!(hopped);
    assert!(b.feet().x > 4.3 && b.feet().y >= 0.0);
}

#[test]
fn lava_is_slower_than_water() {
    let mut lava = TestWorld::flat();
    lava.pool((-8, -3, -8), (8, -1, 8), FluidKind::Lava);
    let mut b = Body::at_feet(vec3(0.5, -3.0, 0.5));
    let mut w = Body::at_feet(vec3(0.5, -3.0, 0.5));
    run(&mut b, &swim(0.0), &lava, 40);
    run(&mut w, &swim(0.0), &lake(), 40);
    assert_eq!(b.medium, Medium::Lava);
    assert!(b.feet().x - 0.5 < (w.feet().x - 0.5) * 0.5);
    assert!(b.velocity.y <= 0.0);
}

#[test]
fn flowing_water_carries_an_idle_player() {
    let mut world = TestWorld::flat();
    for x in 0..8 {
        for z in -2..=2 {
            world.set_fluid(x, 0, z, water(x as u8));
        }
    }
    let mut b = Body::at_feet(vec3(1.5, 0.0, 0.5));
    b.on_ground = true;
    run(&mut b, &Controls::default(), &world, 40);
    assert!(b.feet().x > 3.0, "{:?}", b.feet());
    assert!((b.feet().z - 0.5).abs() < 1e-4);
}

#[test]
fn waterlogged_cells_count_as_water() -> TestResult {
    let mut world = TestWorld::flat();
    world.set(0, 0, 0, TestWorld::slab());
    world.set_fluid(0, 0, 0, water(0));
    let body = Body::at_feet(vec3(0.5, 0.5, 0.5));
    assert!(
        touching(&world, &body.bounds, FluidKind::Water)
            .ok_or(UNLOADED)?
            .touching
    );
    Ok(())
}

#[test]
fn ladders_climb_hold_and_slide() {
    let mut world = TestWorld::flat();
    for y in 0..8 {
        world.set(3, y, 0, Shape::Full);
        world.set(
            2,
            y,
            0,
            crate::movement::world::ladder_box(4).map_or(Shape::Full, Shape::Box),
        );
        world.set_climbable(2, y, 0);
    }
    let mut b = Body::at_feet(vec3(0.5, 0.0, 0.5));
    b.on_ground = true;
    run(&mut b, &walk_east(), &world, 25);
    assert!(b.feet().y > 2.0);
    assert_eq!(b.medium, Medium::Climbable);
    let hold = Controls {
        sneak_down: true,
        sneak_start: true,
        ..Controls::default()
    };
    let held = Controls {
        sneak_down: true,
        ..Controls::default()
    };
    run(&mut b, &hold, &world, 1);
    run(&mut b, &held, &world, 10);
    let y = b.feet().y;
    run(&mut b, &held, &world, 10);
    assert_eq!(b.feet().y, y);
    let release = Controls {
        sneak_stop: true,
        ..Controls::default()
    };
    run(&mut b, &release, &world, 1);
    run(&mut b, &Controls::default(), &world, 3);
    assert!(b.velocity.y >= -(CLIMB_SPEED + GRAVITY) * VERTICAL_DRAG - 1e-6);
}

fn walk_east() -> Controls {
    Controls {
        raw_move: Vec2 { x: 0.0, y: 1.0 },
        yaw: -90.0,
        ..Controls::default()
    }
}
