#![forbid(unsafe_code)]

use std::sync::LazyLock;

use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_sim::movement::aabb::{Aabb, vec3};
use lesslands_sim::movement::{BlockQuery, Body, Controls, Shape, StepOutcome, step};
use lesslands_types::BlockPos;
use serde_json::Value;

const TRACES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/differential/movement/bedsim_traces.json"
);

// Both run in f32, but bedsim's moveRelative multiplies sin(yaw) * impulse *
// force in another order and uses Go's math32 sin/cos: one ulp of velocity on
// some ticks. The worst drift seen is 1.4e-6 block (sprint_jumps), about one
// ulp of a coordinate near 12; 1e-5 keeps margin for coordinates up to 64.
const POSITION_TOLERANCE: f32 = 1e-5;
const VELOCITY_TOLERANCE: f32 = 1e-5;

type TestResult = Result<(), Box<dyn std::error::Error>>;

static DATA: LazyLock<Value> = LazyLock::new(|| {
    std::fs::read_to_string(TRACES)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
});

struct Pit {
    min: (i32, i32),
    max: (i32, i32),
    top: i32,
}

struct World {
    floor_top: i32,
    extent: i32,
    pits: Vec<Pit>,
    cells: Vec<(BlockPos, Aabb)>,
}

impl BlockQuery for World {
    fn shape(&self, pos: BlockPos) -> Option<Shape> {
        if pos.x.abs() > self.extent || pos.z.abs() > self.extent {
            return None;
        }
        if let Some((_, local)) = self.cells.iter().find(|(p, _)| *p == pos) {
            return Some(Shape::Box(*local));
        }
        let top = self
            .pits
            .iter()
            .rev()
            .find(|p| (p.min.0..=p.max.0).contains(&pos.x) && (p.min.1..=p.max.1).contains(&pos.z))
            .map_or(self.floor_top, |p| p.top);
        Some(if pos.y < top {
            Shape::Full
        } else {
            Shape::Empty
        })
    }
}

fn f32_at(v: &Value, i: usize) -> Result<f32, String> {
    v.get(i)
        .and_then(Value::as_f64)
        .map(|f| f as f32)
        .ok_or_else(|| format!("missing float {i} in {v}"))
}

fn i32_of(v: Option<&Value>) -> Result<i32, String> {
    v.and_then(Value::as_i64)
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| "missing integer".to_string())
}

fn vec3_of(v: &Value) -> Result<Vec3, String> {
    Ok(vec3(f32_at(v, 0)?, f32_at(v, 1)?, f32_at(v, 2)?))
}

fn flag(v: &Value, name: &str) -> bool {
    v.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn world_of(v: &Value) -> Result<World, String> {
    let list = |name: &str| v.get(name).and_then(Value::as_array).cloned();
    let pits = list("pits")
        .unwrap_or_default()
        .iter()
        .map(|p| {
            let pair = |name: &str| -> Result<(i32, i32), String> {
                let a = p.get(name);
                Ok((
                    i32_of(a.and_then(|a| a.get(0)))?,
                    i32_of(a.and_then(|a| a.get(1)))?,
                ))
            };
            Ok(Pit {
                min: pair("min")?,
                max: pair("max")?,
                top: i32_of(p.get("top"))?,
            })
        })
        .collect::<Result<_, String>>()?;
    let cells = list("cells")
        .unwrap_or_default()
        .iter()
        .map(|c| {
            let pos = c.get("pos").ok_or("cell pos")?;
            let b = c.get("box").ok_or("cell box")?;
            Ok((
                BlockPos::new(
                    i32_of(pos.get(0))?,
                    i32_of(pos.get(1))?,
                    i32_of(pos.get(2))?,
                ),
                Aabb::new(
                    vec3(f32_at(b, 0)?, f32_at(b, 1)?, f32_at(b, 2)?),
                    vec3(f32_at(b, 3)?, f32_at(b, 4)?, f32_at(b, 5)?),
                ),
            ))
        })
        .collect::<Result<_, String>>()?;
    Ok(World {
        floor_top: i32_of(v.get("floor_top"))?,
        extent: i32_of(v.get("extent"))?,
        pits,
        cells,
    })
}

fn controls_of(v: &Value) -> Result<Controls, String> {
    let m = v.get("move").ok_or("move")?;
    Ok(Controls {
        raw_move: Vec2 {
            x: f32_at(m, 0)?,
            y: f32_at(m, 1)?,
        },
        yaw: v.get("yaw").and_then(Value::as_f64).ok_or("yaw")? as f32,
        sprint_start: flag(v, "sprint_start"),
        sprint_stop: flag(v, "sprint_stop"),
        sneak_start: flag(v, "sneak_start"),
        sneak_stop: flag(v, "sneak_stop"),
        sneak_down: flag(v, "sneak_down"),
        descend: false,
        jump_start: flag(v, "jump_start"),
        jump_held: flag(v, "jump_held"),
    })
}

fn max_axis_error(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x)
        .abs()
        .max((a.y - b.y).abs())
        .max((a.z - b.z).abs())
}

fn trace(name: &str) -> Result<&'static Value, String> {
    DATA.get("traces")
        .and_then(Value::as_array)
        .ok_or("vectors missing: run tools/oracles/bedsim")?
        .iter()
        .find(|t| t.get("name").and_then(Value::as_str) == Some(name))
        .ok_or_else(|| format!("no trace named {name}"))
}

fn replay(name: &str) -> TestResult {
    let t = trace(name)?;
    let world = world_of(t.get("world").ok_or("world")?)?;
    let mut body = Body::at_feet(vec3_of(t.get("start").ok_or("start")?)?);
    body.on_ground = flag(t, "start_on_ground");
    let ticks = t.get("ticks").and_then(Value::as_array).ok_or("ticks")?;
    assert!(!ticks.is_empty(), "{name}: empty trace");
    for (i, tick) in ticks.iter().enumerate() {
        let controls = controls_of(tick.get("in").ok_or("in")?)?;
        let outcome = step(&mut body, &controls, &world);
        assert_eq!(outcome, StepOutcome::Moved, "{name} tick {i}: frozen");
        let pos = vec3_of(tick.get("pos").ok_or("pos")?)?;
        let vel = vec3_of(tick.get("vel").ok_or("vel")?)?;
        let ours = body.feet();
        let pos_err = max_axis_error(ours, pos);
        let vel_err = max_axis_error(body.velocity, vel);
        assert!(
            pos_err <= POSITION_TOLERANCE && vel_err <= VELOCITY_TOLERANCE,
            "{name} tick {i}: ours pos {ours:?} vel {:?}, bedsim pos {pos:?} vel {vel:?} \
             (pos error {pos_err:e}, vel error {vel_err:e}, controls {controls:?})",
            body.velocity,
        );
        assert_eq!(
            body.on_ground,
            flag(tick, "on_ground"),
            "{name} tick {i}: on_ground differs at {ours:?}"
        );
    }
    Ok(())
}

#[test]
fn every_trace_has_a_test() -> TestResult {
    let names: Vec<&str> = DATA
        .get("traces")
        .and_then(Value::as_array)
        .ok_or("vectors missing")?
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(names.len(), TESTED.len());
    for name in names {
        assert!(TESTED.contains(&name), "trace {name} has no test");
    }
    Ok(())
}

macro_rules! traces {
    ($($(#[$attr:meta])* $name:ident),* $(,)?) => {
        const TESTED: &[&str] = &[$(stringify!($name)),*];
        $(
            #[test]
            $(#[$attr])*
            fn $name() -> TestResult {
                replay(stringify!($name))
            }
        )*
    };
}

traces!(
    walk_forward_then_release,
    walk_diagonal_yaw_37_5,
    strafe_left_yaw_minus_120,
    sprint_then_stop,
    sprint_forward_diagonal,
    standing_jumps,
    walk_jump_held,
    sprint_jumps,
    sneak_to_ledge_east,
    sneak_to_ledge_diagonal,
    sneak_release_at_ledge_falls,
    walk_off_ledge,
    step_up_slab_then_block_stairs,
    step_up_slab_then_jump_onto_block,
    slide_along_wall,
    fall_from_height,
    fall_while_walking,
    random_seed_1,
    random_seed_2,
    random_seed_3,
    random_seed_4,
    random_seed_5,
    random_seed_6,
    random_seed_7,
    random_seed_8,
);
