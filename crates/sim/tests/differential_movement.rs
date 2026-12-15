#![forbid(unsafe_code)]

use std::sync::LazyLock;

use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_sim::movement::aabb::{Aabb, vec3};
use lesslands_sim::movement::world::ladder_box;
use lesslands_sim::movement::{
    BlockQuery, Body, Controls, Fluid, FluidKind, Shape, StepOutcome, step,
};
use lesslands_types::BlockPos;
use serde_json::Value;

const TRACES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/differential/movement/bedsim_traces.json"
);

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

struct FluidRegion {
    min: BlockPos,
    max: BlockPos,
    fluid: Fluid,
}

struct World {
    floor_top: i32,
    extent: i32,
    pits: Vec<Pit>,
    cells: Vec<(BlockPos, Shape)>,
    fluids: Vec<FluidRegion>,
    ladders: Vec<(BlockPos, Shape)>,
    vines: Vec<BlockPos>,
}

impl World {
    fn loaded(&self, pos: BlockPos) -> bool {
        pos.x.abs() <= self.extent && pos.z.abs() <= self.extent
    }

    fn climber(&self, pos: BlockPos) -> Option<Shape> {
        self.ladders
            .iter()
            .find(|(p, _)| *p == pos)
            .map(|(_, shape)| *shape)
            .or_else(|| self.vines.contains(&pos).then_some(Shape::Empty))
    }
}

impl BlockQuery for World {
    fn shape(&self, pos: BlockPos) -> Option<Shape> {
        if !self.loaded(pos) {
            return None;
        }
        if let Some(shape) = self.climber(pos) {
            return Some(shape);
        }
        if let Some((_, shape)) = self.cells.iter().find(|(p, _)| *p == pos) {
            return Some(*shape);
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

    fn fluid(&self, pos: BlockPos) -> Option<Option<Fluid>> {
        if self.climber(pos).is_some() || self.shape(pos)? != Shape::Empty {
            return Some(None);
        }
        let inside = |r: &&FluidRegion| {
            (r.min.x..=r.max.x).contains(&pos.x)
                && (r.min.y..=r.max.y).contains(&pos.y)
                && (r.min.z..=r.max.z).contains(&pos.z)
        };
        Some(self.fluids.iter().find(inside).map(|r| r.fluid))
    }

    fn climbable(&self, pos: BlockPos) -> Option<bool> {
        self.loaded(pos).then(|| self.climber(pos).is_some())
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

fn pos_of(v: Option<&Value>) -> Result<BlockPos, String> {
    Ok(BlockPos::new(
        i32_of(v.and_then(|v| v.get(0)))?,
        i32_of(v.and_then(|v| v.get(1)))?,
        i32_of(v.and_then(|v| v.get(2)))?,
    ))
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
            let local = Aabb::new(
                vec3(f32_at(b, 0)?, f32_at(b, 1)?, f32_at(b, 2)?),
                vec3(f32_at(b, 3)?, f32_at(b, 4)?, f32_at(b, 5)?),
            );
            let full = Aabb::new(vec3(0.0, 0.0, 0.0), vec3(1.0, 1.0, 1.0));
            let shape = if local == full {
                Shape::Full
            } else {
                Shape::Box(local)
            };
            Ok((pos_of(Some(pos))?, shape))
        })
        .collect::<Result<_, String>>()?;
    let fluids = list("fluids")
        .unwrap_or_default()
        .iter()
        .map(|f| {
            let kind = match f.get("kind").and_then(Value::as_str) {
                Some("lava") => FluidKind::Lava,
                _ => FluidKind::Water,
            };
            let depth = u8::try_from(i32_of(f.get("depth"))?).map_err(|e| e.to_string())?;
            Ok(FluidRegion {
                min: pos_of(f.get("min"))?,
                max: pos_of(f.get("max"))?,
                fluid: Fluid::new(kind, depth),
            })
        })
        .collect::<Result<_, String>>()?;
    let ladders = list("ladders")
        .unwrap_or_default()
        .iter()
        .map(|l| {
            let facing = i32_of(l.get("facing"))?;
            let shape = ladder_box(facing).map_or(Shape::Full, Shape::Box);
            Ok((pos_of(l.get("pos"))?, shape))
        })
        .collect::<Result<_, String>>()?;
    let vines = list("vines")
        .unwrap_or_default()
        .iter()
        .map(|v| pos_of(Some(v)))
        .collect::<Result<_, String>>()?;
    Ok(World {
        floor_top: i32_of(v.get("floor_top"))?,
        extent: i32_of(v.get("extent"))?,
        pits,
        cells,
        fluids,
        ladders,
        vines,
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
        pitch: v.get("pitch").and_then(Value::as_f64).unwrap_or(0.0) as f32,
        sprint_start: flag(v, "sprint_start"),
        sprint_stop: flag(v, "sprint_stop"),
        sneak_start: flag(v, "sneak_start"),
        sneak_stop: flag(v, "sneak_stop"),
        sneak_down: flag(v, "sneak_down"),
        descend: flag(v, "descend"),
        jump_start: flag(v, "jump_start"),
        jump_held: flag(v, "jump_held"),
        swim_start: flag(v, "swim_start"),
        swim_stop: flag(v, "swim_stop"),
        crawl_start: false,
        crawl_stop: false,
        want_down: flag(v, "want_down"),
        want_down_slow: flag(v, "want_down_slow"),
        ascend: flag(v, "ascend"),
        auto_jump_in_water: flag(v, "auto_jump_in_water"),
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
    walk_into_pool_and_swim_across,
    sink_then_rise_in_pool,
    sprint_swim_dive_and_surface,
    swim_sideways_with_yaw_turns,
    sneak_and_want_down_sink,
    wade_shallow_pool_and_step_out,
    flowing_water_push,
    walk_against_flowing_water,
    falling_water_column,
    lava_pool_wade,
    ladder_climb_hold_and_slide,
    vine_climb_with_jump,
    random_swim_seed_1,
    random_swim_seed_2,
    random_swim_seed_3,
    random_swim_seed_4,
    random_swim_seed_5,
    random_swim_seed_6,
);
