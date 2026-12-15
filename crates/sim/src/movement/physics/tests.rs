use super::*;
use crate::movement::testkit::{TestResult, TestWorld, walk};
use crate::movement::world::Shape;

fn settle(world: &TestWorld, feet: Vec3) -> Body {
    let mut b = Body::at_feet(feet);
    for _ in 0..3 {
        step(&mut b, &Controls::default(), world);
    }
    b
}

fn run(b: &mut Body, c: &Controls, world: &TestWorld, ticks: usize) {
    for _ in 0..ticks {
        assert_eq!(step(b, c, world), StepOutcome::Moved);
    }
}

#[test]
fn free_fall_follows_gravity_and_drag_then_lands() {
    let world = TestWorld::flat();
    let mut b = Body::at_feet(vec3(0.5, 10.0, 0.5));
    let (mut y, mut vy) = (10.0f32, 0.0f32);
    for _ in 0..12 {
        step(&mut b, &Controls::default(), &world);
        y += vy;
        vy = (vy - GRAVITY) * VERTICAL_DRAG;
        assert_eq!(b.feet().y, y);
        assert_eq!(b.velocity.y, vy);
        assert!(!b.on_ground);
    }
    run(&mut b, &Controls::default(), &world, 40);
    assert_eq!(b.feet().y, 0.0);
    assert!(b.on_ground);
    assert!(b.vertical_collision);
    assert_eq!(b.velocity.y, -0.0784);
}

#[test]
fn long_fall_approaches_terminal_velocity() {
    let world = TestWorld::flat();
    let mut b = Body::at_feet(vec3(0.5, 10_000.0, 0.5));
    run(&mut b, &Controls::default(), &world, 1000);
    assert!((b.velocity.y + 3.92).abs() < 1e-3, "{}", b.velocity.y);
}

#[test]
fn jump_reaches_its_vanilla_apex_once_per_landing() {
    let world = TestWorld::flat();
    let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
    assert!(b.on_ground);
    let jump = Controls {
        jump_start: true,
        jump_held: true,
        ..Controls::default()
    };
    step(&mut b, &jump, &world);
    assert!(!b.on_ground);
    assert_eq!(b.feet().y, JUMP_VELOCITY);
    let mut apex = b.feet().y;
    let mut airborne = 1;
    while !b.on_ground && airborne < 40 {
        let before = b.velocity.y;
        step(&mut b, &jump, &world);
        if !b.on_ground {
            assert!(b.velocity.y < before);
        }
        apex = apex.max(b.feet().y);
        airborne += 1;
    }
    assert!((apex - 1.2522).abs() < 1e-3, "apex {apex}");
    assert_eq!(b.feet().y, 0.0);
    assert_eq!(airborne, 12);
}

#[test]
fn jump_needs_the_start_flag_and_the_ground() {
    let world = TestWorld::flat();
    let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
    let held = Controls {
        jump_held: true,
        ..Controls::default()
    };
    run(&mut b, &held, &world, 5);
    assert_eq!(b.feet().y, 0.0);
    let mut air = Body::at_feet(vec3(0.5, 5.0, 0.5));
    let jump = Controls {
        jump_start: true,
        jump_held: true,
        ..Controls::default()
    };
    step(&mut air, &jump, &world);
    assert!(air.velocity.y < 0.0);
}

#[test]
fn walking_into_a_wall_stops_flush_against_it() {
    let mut world = TestWorld::flat();
    for z in -2..=2 {
        world.set(3, 0, z, Shape::Full);
        world.set(3, 1, z, Shape::Full);
    }
    let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
    run(&mut b, &walk(-90.0), &world, 40);
    assert!((b.feet().x - 2.7).abs() < 1e-5, "x {}", b.feet().x);
    assert_eq!(b.bounds.max.x, 3.0);
    assert!(b.horizontal_collision);
    assert_eq!(b.velocity.x, 0.0);
    assert_eq!(b.feet().y, 0.0);
    assert!(b.on_ground);
}

#[test]
fn full_block_is_too_high_to_step_but_a_slab_is_not() {
    let mut world = TestWorld::flat();
    for z in -2..=2 {
        world.set(3, 0, z, Shape::Full);
        for x in -30..=-3 {
            world.set(x, 0, z, TestWorld::slab());
        }
    }
    let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
    run(&mut b, &walk(-90.0), &world, 40);
    assert_eq!(b.feet().y, 0.0);
    assert!(b.feet().x < 2.71);

    let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
    let mut stepped_at = None;
    for t in 0..40 {
        step(&mut b, &walk(90.0), &world);
        if b.feet().y > 0.0 {
            stepped_at.get_or_insert(t);
        }
    }
    assert!(stepped_at.is_some());
    assert_eq!(b.feet().y, 0.5);
    assert!(b.feet().x < -3.0);
    assert!(b.on_ground);
}

#[test]
fn step_up_is_blocked_by_a_low_ceiling() {
    let mut world = TestWorld::flat();
    for z in -2..=2 {
        world.set(-3, 0, z, TestWorld::slab());
        for x in -4..=-2 {
            world.set(x, 2, z, Shape::Full);
        }
    }
    let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
    run(&mut b, &walk(90.0), &world, 40);
    assert_eq!(b.feet().y, 0.0);
    assert!(b.horizontal_collision);
}

#[test]
fn sprint_is_faster_than_walking_and_sneak_slower() {
    let world = TestWorld::flat();
    let distance = |c: Controls, sprint: bool| {
        let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
        let start = Controls {
            sprint_start: sprint,
            ..c
        };
        step(&mut b, &start, &world);
        run(&mut b, &c, &world, 39);
        (b.feet().z - 0.5, b.sprinting)
    };
    let (walked, walk_sprint) = distance(walk(0.0), false);
    let (sprinted, sprinting) = distance(walk(0.0), true);
    let (sneaked, _) = distance(
        Controls {
            sneak_down: true,
            ..walk(0.0)
        },
        true,
    );
    assert!(!walk_sprint);
    assert!(sprinting);
    assert!((walked / 40.0 - 0.2158).abs() < 0.01, "walk {walked}");
    assert!(sprinted > walked * 1.25);
    assert!(sneaked < walked * 0.35);
}

#[test]
fn sprint_needs_forward_input_and_stops_on_request() {
    let world = TestWorld::flat();
    let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
    let sideways = Controls {
        raw_move: Vec2 { x: 1.0, y: 0.0 },
        sprint_start: true,
        ..Controls::default()
    };
    step(&mut b, &sideways, &world);
    assert!(!b.sprinting);
    let start = Controls {
        sprint_start: true,
        ..walk(0.0)
    };
    step(&mut b, &start, &world);
    assert!(b.sprinting);
    step(&mut b, &walk(0.0), &world);
    assert!(b.sprinting);
    let stop = Controls {
        sprint_stop: true,
        ..walk(0.0)
    };
    step(&mut b, &stop, &world);
    assert!(!b.sprinting);
}

#[test]
fn sneaking_keeps_the_player_on_a_ledge() {
    let mut world = TestWorld::flat();
    world.floor_top = -100;
    world.set(0, 9, 0, Shape::Full);
    let sneak = Controls {
        sneak_start: true,
        sneak_down: true,
        ..walk(-90.0)
    };
    let mut b = settle(&world, vec3(0.5, 10.0, 0.5));
    assert!(b.on_ground);
    run(&mut b, &sneak, &world, 60);
    assert_eq!(b.feet().y, 10.0);
    assert!(b.sneaking);
    assert!(
        b.feet().x <= 1.0 + 0.3 - EDGE_MARGIN + 1e-4,
        "x {}",
        b.feet().x
    );
    assert!(b.feet().x > 1.0);
    assert_eq!(b.network_position().y, 10.0 + PLAYER_HEIGHT_OFFSET);

    let mut b = settle(&world, vec3(0.5, 10.0, 0.5));
    run(&mut b, &walk(-90.0), &world, 30);
    assert!(b.feet().y < 10.0);
}

#[test]
fn a_removed_floor_block_drops_the_player_standing_or_sneaking() {
    for sneak in [false, true] {
        let mut world = TestWorld::flat();
        let pose = Controls {
            sneak_start: sneak,
            sneak_down: sneak,
            ..Controls::default()
        };
        let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
        run(&mut b, &pose, &world, 2);
        assert!(b.on_ground);
        assert_eq!(b.sneaking, sneak);
        world.set(0, -1, 0, Shape::Empty);
        run(&mut b, &pose, &world, 1);
        assert!(!b.on_ground, "sneaking {sneak}");
        assert!(b.feet().y < 0.0, "sneaking {sneak}");
        run(&mut b, &pose, &world, 20);
        assert!(b.on_ground, "sneaking {sneak}");
        assert_eq!(b.feet().y, -1.0, "sneaking {sneak}");
        assert_eq!(b.feet().x, 0.5);
        assert_eq!(b.feet().z, 0.5);
    }
}

#[test]
fn standing_up_needs_head_room() {
    let mut world = TestWorld::flat();
    let crouch = Controls {
        sneak_start: true,
        sneak_down: true,
        ..Controls::default()
    };
    let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
    step(&mut b, &crouch, &world);
    assert!(b.sneaking);
    assert_eq!(b.bounds.max.y, SNEAKING_HEIGHT);
    let mut low = Body::at_feet(vec3(0.5, 0.0, 0.5));
    low.sneaking = true;
    low.bounds.max.y = SNEAKING_HEIGHT;
    world.set(
        0,
        1,
        0,
        Shape::Box(Aabb::new(vec3(0.0, 0.6, 0.0), vec3(1.0, 1.0, 1.0))),
    );
    let release = Controls {
        sneak_stop: true,
        ..Controls::default()
    };
    step(&mut low, &release, &world);
    assert!(low.sneaking);
    world.set(0, 1, 0, Shape::Empty);
    step(&mut low, &release, &world);
    assert!(!low.sneaking);
    assert_eq!(low.bounds.max.y, STANDING_HEIGHT);
}

#[test]
fn unloaded_area_freezes_the_body() {
    let mut world = TestWorld::flat();
    world.loaded = 4;
    let mut b = settle(&world, vec3(4.5, 0.0, 0.5));
    let before = b.feet();
    let mut frozen = false;
    for _ in 0..20 {
        if step(&mut b, &walk(-90.0), &world) == StepOutcome::Frozen {
            frozen = true;
            assert_eq!(b.velocity, Vec3::default());
        }
    }
    assert!(frozen);
    assert!(b.feet().x >= before.x);
    assert!(b.feet().x < 5.0);
}

#[test]
fn penetrating_box_is_pushed_out() {
    let mut world = TestWorld::flat();
    world.set(1, 0, 0, Shape::Full);
    let mut b = Body::at_feet(vec3(0.75, 0.0, 0.5));
    step(&mut b, &Controls::default(), &world);
    assert!(b.bounds.max.x <= 1.0 + 1e-6, "{:?}", b.bounds);
}

#[test]
fn hostile_controls_stay_finite() {
    let world = TestWorld::flat();
    let mut b = settle(&world, vec3(0.5, 0.0, 0.5));
    for c in [
        Controls {
            raw_move: Vec2 {
                x: f32::MAX,
                y: f32::MAX,
            },
            yaw: f32::MAX,
            sprint_start: true,
            jump_start: true,
            jump_held: true,
            ..Controls::default()
        },
        Controls {
            raw_move: Vec2 { x: -1e30, y: 1e-30 },
            yaw: -1e38,
            ..Controls::default()
        },
    ] {
        for _ in 0..50 {
            step(&mut b, &c, &world);
            assert!(crate::movement::aabb::is_finite(b.feet()));
            assert!(crate::movement::aabb::is_finite(b.velocity));
            assert!(b.velocity.x.abs() <= MAX_AXIS_VELOCITY);
        }
    }
}

#[test]
fn walking_on_the_real_flat_world() -> TestResult {
    let flat = crate::movement::testkit::flat()?;
    let view = crate::movement::world::WorldView::new(&flat.region, &flat.solids);
    let mut b = Body::at_feet(vec3(0.5, crate::movement::testkit::SURFACE, 0.5));
    for _ in 0..60 {
        assert_eq!(step(&mut b, &walk(-90.0), &view), StepOutcome::Moved);
    }
    assert_eq!(b.feet().y, crate::movement::testkit::SURFACE);
    assert_eq!(b.bounds.max.x, crate::movement::testkit::WALL_X as f32);
    Ok(())
}

#[test]
fn non_finite_controls_freeze_the_body_instead_of_poisoning_it() {
    let world = TestWorld::flat();
    let mut b = Body::at_feet(vec3(0.5, 3.0, 0.5));
    let before = b;
    let c = Controls {
        raw_move: Vec2 {
            x: f32::MAX,
            y: f32::INFINITY,
        },
        yaw: f32::NAN,
        ..Controls::default()
    };
    assert_eq!(step(&mut b, &c, &world), StepOutcome::Frozen);
    assert_eq!(b.bounds, before.bounds);
    assert_eq!(b.velocity, Vec3::default());
}

#[test]
fn a_nan_impulse_freezes_instead_of_jumping_across_the_world() {
    let mut world = TestWorld::flat();
    world.set(-6, 4, 0, Shape::Full);
    world.set(-5, 4, -2, Shape::Full);
    let mut b = Body::at_feet(vec3(0.0, 4.591_257, -3.711_359));
    b.velocity = vec3(-8.015_711, 0.0, 0.744_812_1);
    let push = |x: f32| Controls {
        raw_move: Vec2 { x, y: 0.0 },
        ..Controls::default()
    };
    for c in [push(f32::MAX), Controls::default()] {
        let before = b;
        assert_eq!(step(&mut b, &c, &world), StepOutcome::Moved);
        assert!((b.feet().x - before.feet().x).abs() <= MAX_AXIS_VELOCITY + 1e-3);
    }
    let before = b;
    assert_eq!(step(&mut b, &push(f32::NAN), &world), StepOutcome::Frozen);
    assert_eq!(b.bounds, before.bounds);
    assert_eq!(b.velocity, Vec3::default());
}

#[test]
fn input_flags_reach_the_controls() {
    use crate::movement::testkit::base_input;
    let mut input = base_input(vec3(0.0, 0.0, 0.0), 1);
    for flag in [
        InputFlag::StartSwimming,
        InputFlag::StopSwimming,
        InputFlag::StartCrawling,
        InputFlag::StopCrawling,
        InputFlag::WantDown,
        InputFlag::WantDownSlow,
        InputFlag::AscendBlock,
        InputFlag::AutoJumpingInWater,
        InputFlag::DescendBlock,
    ] {
        input.input_flags.insert(flag);
    }
    input.pitch = 33.0;
    let c = Controls::from_input(&input);
    assert!(c.swim_start && c.swim_stop && c.crawl_start && c.crawl_stop);
    assert!(c.want_down && c.want_down_slow && c.ascend && c.auto_jump_in_water);
    assert!(c.descend && c.rising() && c.sinking());
    assert_eq!(c.pitch, 33.0);
    input.pitch = f32::NAN;
    assert_eq!(Controls::from_input(&input).pitch, 0.0);
}

#[test]
fn input_flag_bits_match_the_protocol() {
    for (flag, bit) in [
        (InputFlag::Ascend, 0),
        (InputFlag::Descend, 1),
        (InputFlag::AscendBlock, 21),
        (InputFlag::DescendBlock, 22),
        (InputFlag::Jumping, 6),
        (InputFlag::AutoJumpingInWater, 7),
        (InputFlag::Sneaking, 8),
        (InputFlag::SneakDown, 9),
        (InputFlag::WantUp, 16),
        (InputFlag::WantDown, 17),
        (InputFlag::WantDownSlow, 18),
        (InputFlag::StartSwimming, 29),
        (InputFlag::StopSwimming, 30),
        (InputFlag::StartJumping, 31),
        (InputFlag::StartCrawling, 40),
        (InputFlag::StopCrawling, 41),
    ] {
        assert_eq!(flag.to_raw(), bit, "{flag:?}");
    }
}
