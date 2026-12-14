#![forbid(unsafe_code)]

use std::sync::LazyLock;
use std::time::Duration;

use lesslands_guard::Verdict;
use lesslands_proto::Reader;
use lesslands_proto::packet::Packet;
use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::movement::CorrectPlayerMovePrediction;
use lesslands_proto::packets::player_auth_input::{
    InputFlag, InputFlags, InputMode, InteractionModel, PlayMode, PlayerAuthInput,
};
use lesslands_sim::movement::aabb::vec3;
use lesslands_sim::movement::constants::{
    AIR_DRAG, DEFAULT_FRICTION, PLAYER_HEIGHT_OFFSET, SNEAK_IMPULSE,
};
use lesslands_sim::movement::{SolidBlocks, WorldView};
use lesslands_sim::player::{InputContext, Player, PlayerConfig};
use lesslands_types::ChunkPos;
use lesslands_world::{BlockStates, FlatGenerator, Region};
use serde_json::Value;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/live/flat_1.26.70_2026-12-14.json"
);

const SURFACE: f32 = -60.0;
const TRACKING_TOLERANCE: f32 = 1e-4;

static DATA: LazyLock<Value> = LazyLock::new(|| {
    std::fs::read_to_string(FIXTURE)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
});

struct Field {
    region: Region,
    solids: SolidBlocks,
}

static FIELD: LazyLock<Option<Field>> = LazyLock::new(|| {
    let states = BlockStates::vanilla().ok()?;
    let generator = FlatGenerator::vanilla(&states).ok()?;
    let mut region = Region::whole_world(4096);
    for x in -3..=3 {
        for z in -3..=3 {
            region
                .load_or_generate(ChunkPos::new(x, z), &generator)
                .ok()?;
        }
    }
    Some(Field {
        region,
        solids: SolidBlocks::from_states(&states),
    })
});

#[derive(Debug, Clone)]
struct Prefix {
    pitch: f32,
    yaw: f32,
    position: Vec3,
    move_vector: Vec2,
    head_yaw: f32,
    flags: InputFlags,
    tick: Option<u64>,
}

enum Logged {
    Input(Prefix),
    Correction(CorrectPlayerMovePrediction),
}

fn hex_bytes(line: &str) -> Result<Vec<u8>, String> {
    let open = line.find('[').ok_or("no [")?;
    let close = line.rfind(']').ok_or("no ]")?;
    line.get(open + 1..close)
        .ok_or("bad brackets")?
        .split(", ")
        .map(|b| u8::from_str_radix(b, 16).map_err(|e| e.to_string()))
        .collect()
}

fn read_input(bytes: &[u8]) -> Result<Prefix, String> {
    let mut r = Reader::new(bytes);
    let e = |e: lesslands_proto::DecodeError| format!("{e:?}");
    if r.var_u32().map_err(e)? != PlayerAuthInput::ID {
        return Err("not a PlayerAuthInput".into());
    }
    let pitch = r.f32_le().map_err(e)?;
    let yaw = r.f32_le().map_err(e)?;
    let position = vec3(
        r.f32_le().map_err(e)?,
        r.f32_le().map_err(e)?,
        r.f32_le().map_err(e)?,
    );
    let move_vector = Vec2 {
        x: r.f32_le().map_err(e)?,
        y: r.f32_le().map_err(e)?,
    };
    let head_yaw = r.f32_le().map_err(e)?;
    let mut flags = InputFlags::default();
    for _ in 0..r.var_u32().map_err(e)? {
        flags.insert(InputFlag::from_raw(r.var_i32().map_err(e)?).map_err(e)?);
    }
    let mut tick = || -> Result<u64, lesslands_proto::DecodeError> {
        r.var_u32()?;
        r.var_u32()?;
        r.var_i32()?;
        r.f32_le()?;
        r.f32_le()?;
        r.var_u64()
    };
    Ok(Prefix {
        pitch,
        yaw,
        position,
        move_vector,
        head_yaw,
        flags,
        tick: tick().ok(),
    })
}

fn read_correction(bytes: &[u8]) -> Result<CorrectPlayerMovePrediction, String> {
    let mut r = Reader::new(bytes);
    let e = |e: lesslands_proto::DecodeError| format!("{e:?}");
    if r.var_u32().map_err(e)? != CorrectPlayerMovePrediction::ID {
        return Err("not a CorrectPlayerMovePrediction".into());
    }
    let c = CorrectPlayerMovePrediction::decode(&mut r).map_err(e)?;
    r.expect_end().map_err(e)?;
    Ok(c)
}

struct Segment {
    first_tick: u64,
    logged: Vec<Logged>,
}

fn segment(name: &str) -> Result<Segment, String> {
    let s = DATA
        .get("segments")
        .and_then(Value::as_array)
        .ok_or("fixture missing")?
        .iter()
        .find(|s| s.get("name").and_then(Value::as_str) == Some(name))
        .ok_or_else(|| format!("no segment {name}"))?;
    let first_tick = s
        .get("first_tick")
        .and_then(Value::as_u64)
        .ok_or("no first_tick")?;
    let logged = s
        .get("packets")
        .and_then(Value::as_array)
        .ok_or("no packets")?
        .iter()
        .map(|line| {
            let line = line.as_str().ok_or("packet is not a string")?;
            let bytes = hex_bytes(line)?;
            if line.contains("pkt in id 144 ") {
                read_input(&bytes).map(Logged::Input)
            } else if line.contains("pkt out id 161 ") {
                read_correction(&bytes).map(Logged::Correction)
            } else {
                Err(format!("unexpected line {line}"))
            }
        })
        .collect::<Result<_, String>>()?;
    Ok(Segment { first_tick, logged })
}

struct Client {
    tick: u64,
    input: Prefix,
}

impl Segment {
    fn inputs(&self) -> Result<Vec<Client>, String> {
        let mut out: Vec<Client> = Vec::new();
        for l in &self.logged {
            if let Logged::Input(p) = l {
                let tick = out.last().map_or(self.first_tick, |prev| prev.tick + 1);
                if p.tick.is_some_and(|t| t != tick) {
                    return Err(format!(
                        "readable tick {:?} where {tick} was counted",
                        p.tick
                    ));
                }
                out.push(Client {
                    tick,
                    input: p.clone(),
                });
            }
        }
        Ok(out)
    }

    fn corrections(&self) -> Vec<&CorrectPlayerMovePrediction> {
        self.logged
            .iter()
            .filter_map(|l| match l {
                Logged::Correction(c) => Some(c),
                Logged::Input(_) => None,
            })
            .collect()
    }
}

fn sneaking(flags: InputFlags) -> bool {
    flags.contains(InputFlag::Sneaking) || flags.contains(InputFlag::SneakDown)
}

fn auth_input(now: &Client, before: Option<&Client>) -> PlayerAuthInput {
    let p = &now.input;
    let raw_move = if sneaking(p.flags) {
        Vec2 {
            x: p.move_vector.x / SNEAK_IMPULSE,
            y: p.move_vector.y / SNEAK_IMPULSE,
        }
    } else {
        p.move_vector
    };
    let drag = AIR_DRAG * DEFAULT_FRICTION;
    let delta = before.map_or(Vec3::default(), |b| {
        vec3(
            (p.position.x - b.input.position.x) * drag,
            -0.0784,
            (p.position.z - b.input.position.z) * drag,
        )
    });
    PlayerAuthInput {
        pitch: p.pitch,
        yaw: p.yaw,
        position: p.position,
        move_vector: p.move_vector,
        head_yaw: p.head_yaw,
        input_flags: p.flags,
        input_mode: InputMode::Mouse,
        play_mode: PlayMode::Normal,
        interaction_model: InteractionModel::Crosshair,
        interact_pitch: p.pitch,
        interact_yaw: p.yaw,
        tick: now.tick,
        delta,
        item_interaction: None,
        block_actions: None,
        vehicle_rotation: None,
        client_predicted_vehicle: None,
        analogue_move_vector: p.move_vector,
        camera_orientation: vec3(0.0, 0.0, 1.0),
        raw_move_vector: raw_move,
    }
}

fn feet(position: Vec3) -> Vec3 {
    vec3(position.x, position.y - PLAYER_HEIGHT_OFFSET, position.z)
}

struct Replay {
    corrections: Vec<CorrectPlayerMovePrediction>,
    server_feet: Vec<(u64, Vec3, Vec3)>,
}

fn replay(clients: &[Client]) -> Result<Replay, Box<dyn std::error::Error>> {
    let field = FIELD.as_ref().ok_or("flat world failed to build")?;
    let world = WorldView::new(&field.region, &field.solids);
    let first = clients.first().ok_or("empty segment")?;
    let mut config = PlayerConfig::default();
    config.guard.movement.enforce = true;
    let mut player = Player::new(feet(first.input.position), &config, Duration::ZERO);
    let mut out = Replay {
        corrections: Vec::new(),
        server_feet: Vec::new(),
    };
    for (i, c) in clients.iter().enumerate() {
        let step = i as u64;
        let ctx = InputContext {
            now: Duration::from_millis(50 * step),
            server_tick: step,
        };
        let before = i.checked_sub(1).and_then(|j| clients.get(j));
        let outcome = player.handle_input(&auth_input(c, before), ctx, &world);
        assert_eq!(outcome.verdict, Verdict::Accept, "tick {}", c.tick);
        out.corrections.extend(outcome.correction);
        out.server_feet
            .push((c.tick, player.feet(), feet(c.input.position)));
    }
    Ok(out)
}

fn assert_tracks(replay: &Replay, until: u64) {
    for &(tick, server, client) in replay.server_feet.iter().filter(|(t, _, _)| *t <= until) {
        let horizontal = ((server.x - client.x).powi(2) + (server.z - client.z).powi(2)).sqrt();
        assert!(
            horizontal <= TRACKING_TOLERANCE && (server.y - client.y).abs() <= TRACKING_TOLERANCE,
            "tick {tick}: server feet {server:?}, client feet {client:?}"
        );
    }
}

#[test]
fn sneaking_keeps_the_standing_position_offset() -> TestResult {
    let segment = segment("sneak_at_spawn")?;
    let clients = segment.inputs()?;
    let sneak_ticks: Vec<u64> = clients
        .iter()
        .filter(|c| c.input.flags.contains(InputFlag::StartSneaking))
        .map(|c| c.tick)
        .collect();
    assert_eq!(sneak_ticks, [54, 74]);
    for c in &clients {
        assert_eq!(c.input.position.y, SURFACE + PLAYER_HEIGHT_OFFSET);
    }
    let live: Vec<u64> = segment.corrections().iter().map(|c| c.tick).collect();
    assert_eq!(live, [54, 74]);
    let replay = replay(&clients)?;
    assert!(replay.corrections.is_empty(), "{:?}", replay.corrections);
    assert_tracks(&replay, u64::MAX);
    Ok(())
}

#[test]
fn sneak_walking_is_not_corrected() -> TestResult {
    let segment = segment("walk_then_sneak_walk")?;
    let clients = segment.inputs()?;
    let live: Vec<u64> = segment.corrections().iter().map(|c| c.tick).collect();
    assert_eq!(live, [941, 946]);
    let replay = replay(&clients)?;
    assert!(replay.corrections.is_empty(), "{:?}", replay.corrections);
    assert_tracks(&replay, u64::MAX);
    Ok(())
}

#[test]
fn strafing_turning_and_stopping_track_the_client() -> TestResult {
    let clients = segment("strafe_turn_stop")?.inputs()?;
    let replay = replay(&clients)?;
    assert!(replay.corrections.is_empty(), "{:?}", replay.corrections);
    assert_tracks(&replay, u64::MAX);
    Ok(())
}

#[test]
fn sprint_jump_starts_like_the_client_and_corrects_a_client_without_gravity() -> TestResult {
    let segment = segment("sprint_then_jump")?;
    let clients = segment.inputs()?;
    let jump = clients
        .iter()
        .find(|c| c.input.flags.contains(InputFlag::StartJumping))
        .ok_or("no jump")?
        .tick;
    assert_eq!(jump, 1715);
    let rises: Vec<f32> = clients
        .windows(2)
        .filter(|w| w.iter().all(|c| c.tick >= jump - 1))
        .filter_map(|w| Some(w.get(1)?.input.position.y - w.first()?.input.position.y))
        .collect();
    for rise in &rises {
        assert!((rise - 0.42).abs() < 1e-4, "client rises {rises:?}");
    }

    let replay = replay(&clients)?;
    assert_tracks(&replay, jump);
    for &(tick, server, client) in replay.server_feet.iter().filter(|(t, _, _)| *t > jump) {
        let horizontal = ((server.x - client.x).powi(2) + (server.z - client.z).powi(2)).sqrt();
        assert!(horizontal <= TRACKING_TOLERANCE, "tick {tick}");
        assert!(server.y < client.y, "tick {tick}");
    }
    let live = segment.corrections();
    assert_eq!(replay.corrections.len(), 1);
    assert_eq!(live.len(), 1);
    if let ([ours], [theirs]) = (replay.corrections.as_slice(), live.as_slice()) {
        assert_eq!(ours.tick, 1718);
        assert_eq!(ours.tick, theirs.tick);
        assert_eq!(ours.position, theirs.position);
        assert_eq!(ours.delta, theirs.delta);
        assert_eq!(ours.on_ground, theirs.on_ground);
        assert!(!ours.on_ground);
        let height = ours.position.y - PLAYER_HEIGHT_OFFSET - SURFACE;
        assert!((height - 1.1661).abs() < 1e-3, "{height}");
    }
    Ok(())
}
