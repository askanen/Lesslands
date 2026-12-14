#![no_main]

use std::sync::LazyLock;
use std::time::Duration;

use lesslands_guard::{Reason, Recidivism, Verdict};
use lesslands_proto::packet::decode_body;
use lesslands_proto::packets::PlayerAuthInput;
use lesslands_proto::packets::common::{Vec2, Vec3};
use lesslands_proto::packets::player_auth_input::{
    InputFlag, InputFlags, InputMode, InteractionModel, PlayMode,
};
use lesslands_sim::movement::{SolidBlocks, WorldView};
use lesslands_sim::player::{InputContext, Player, PlayerConfig};
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::{BlockStates, FlatGenerator, Region};
use libfuzzer_sys::fuzz_target;

struct Fixture {
    region: Region,
    solids: SolidBlocks,
}

static FIXTURE: LazyLock<Fixture> = LazyLock::new(|| {
    let states = BlockStates::vanilla().expect("vanilla block states");
    let generator = FlatGenerator::vanilla(&states).expect("flat generator");
    let mut region = Region::whole_world(64);
    for x in -2..=2 {
        for z in -2..=2 {
            region
                .adopt(generator.generate(ChunkPos::new(x, z)))
                .expect("chunk");
        }
    }
    let stone = states.default_state("minecraft:stone").expect("stone");
    let mut place = |x: i32, y: i32, z: i32| {
        let pos = BlockPos::new(x, y, z);
        if let Some(chunk) = region.chunk_mut(pos.chunk()) {
            chunk
                .set_block(pos.local_x(), y, pos.local_z(), stone)
                .expect("block");
        }
    };
    for z in -4..=4 {
        for y in -60..=-58 {
            place(5, y, z);
        }
        place(-3, -60, z);
        place(-6, -58, z);
    }
    for x in -2..=2 {
        place(x, -61 + 6, 8);
    }
    Fixture {
        solids: SolidBlocks::from_states(&states),
        region,
    }
});

const SPAWN: Vec3 = Vec3 {
    x: 0.5,
    y: -60.0,
    z: 0.5,
};

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn u8(&mut self) -> u8 {
        match self.0.split_first() {
            Some((&b, rest)) => {
                self.0 = rest;
                b
            }
            None => 0,
        }
    }

    fn f32(&mut self) -> f32 {
        f32::from_le_bytes([self.u8(), self.u8(), self.u8(), self.u8()])
    }

    fn small(&mut self) -> f32 {
        (f32::from(self.u8()) - 128.0) / 64.0
    }

    fn pick(&mut self, raw: bool) -> f32 {
        if raw { self.f32() } else { self.small() }
    }
}

fn synthetic(body: &[u8], player: &Player, tick: u64) -> PlayerAuthInput {
    let mut b = Bytes(body);
    let mode = b.u8();
    let raw = |bit: u8| mode >> bit & 1 == 1;
    let mut flags = InputFlags::default();
    let bits = u128::from_le_bytes(std::array::from_fn(|_| b.u8()));
    for id in 0..66 {
        if bits >> id & 1 == 1
            && let Ok(flag) = InputFlag::from_raw(id)
        {
            flags.insert(flag);
        }
    }
    let server = player.network_position();
    let position = Vec3 {
        x: server.x + b.pick(raw(0)),
        y: server.y + b.pick(raw(0)),
        z: server.z + b.pick(raw(0)),
    };
    let raw_move = Vec2 {
        x: b.pick(raw(1)),
        y: b.pick(raw(1)),
    };
    let yaw = b.pick(raw(2)) * 90.0;
    let pitch = b.pick(raw(2)) * 45.0;
    let delta = Vec3 {
        x: b.pick(raw(3)),
        y: b.pick(raw(3)),
        z: b.pick(raw(3)),
    };
    PlayerAuthInput {
        pitch,
        yaw,
        position,
        move_vector: raw_move,
        head_yaw: yaw,
        input_flags: flags,
        input_mode: InputMode::Mouse,
        play_mode: PlayMode::Normal,
        interaction_model: InteractionModel::Crosshair,
        interact_pitch: pitch,
        interact_yaw: yaw,
        tick,
        delta,
        item_interaction: None,
        item_stack_request: None,
        block_actions: None,
        vehicle_rotation: None,
        client_predicted_vehicle: None,
        analogue_move_vector: raw_move,
        camera_orientation: Vec3::default(),
        raw_move_vector: raw_move,
    }
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fuzz_target!(|data: &[u8]| {
    let fixture = &*FIXTURE;
    let world = WorldView::new(&fixture.region, &fixture.solids);
    let mut config = PlayerConfig::default();
    config.guard.movement.enforce = data.first().is_some_and(|b| b & 1 == 1);
    let mut player = Player::new(SPAWN, &config, Duration::ZERO);
    let mut recidivism = Recidivism::new(&config.guard.recidivism);
    let xuid = 2_535_400_000_000_001u64;
    let mut now = Duration::ZERO;
    let mut server_tick = 0u64;
    let mut client_tick = 1000u64;
    let mut rest = data;
    while let [ctrl, len, tail @ ..] = rest {
        let n = usize::from(*len).min(tail.len());
        let (body, next) = tail.split_at(n);
        rest = next;
        now = now.saturating_add(Duration::from_millis(u64::from(ctrl & 0x0f) * 10));
        server_tick += u64::from(ctrl & 0x03);
        let input = if ctrl & 0x10 == 0 {
            decode_body::<PlayerAuthInput>(body).ok()
        } else {
            client_tick = client_tick.saturating_add(u64::from(body.first().copied().unwrap_or(1)));
            Some(synthetic(
                body.get(1..).unwrap_or(&[]),
                &player,
                client_tick,
            ))
        };
        if let Some(input) = input {
            let out = player.handle_input(&input, InputContext { now, server_tick }, &world);
            if let Some(c) = out.correction {
                assert!(
                    finite(c.position) && finite(c.delta),
                    "non-finite correction"
                );
            }
            if !config.guard.movement.enforce
                && let Verdict::Kick(reason) = out.verdict
            {
                assert!(
                    matches!(reason, Reason::NonFinite | Reason::ActionsPerTick),
                    "movement kick in log mode: {reason:?}"
                );
            }
            let verdict = recidivism.on_kick(xuid, now, out.verdict);
            if matches!(out.verdict, Verdict::Kick(_)) {
                assert!(matches!(verdict, Verdict::Kick(_) | Verdict::Block(..)));
            }
        }
        assert!(
            finite(player.feet()) && finite(player.body().velocity),
            "state went non-finite"
        );
        if ctrl & 0x20 != 0 {
            let guard = player.guard_mut();
            let _ = guard.budgets.on_packet(now);
            let _ = guard.budgets.on_chunk_requests(now, u32::from(*len));
            let rtt = Duration::from_millis(u64::from(*len) * 8);
            let _ = recidivism.on_kick(xuid, now, guard.latency.on_sample(now, rtt));
        }
        match ctrl >> 6 {
            1 => {
                let _ = player.rewind_to(client_tick.saturating_sub(u64::from(*len)));
            }
            2 => player.rollback(),
            3 => player.set_may_fly(!player.may_fly()),
            _ => {}
        }
        let tick = player.on_server_tick(InputContext { now, server_tick }, &world);
        if let Some(target) = tick.teleport {
            assert!(finite(target), "non-finite teleport");
        }
        if !config.guard.movement.enforce
            && let Verdict::Kick(reason) = tick.verdict
        {
            assert!(
                matches!(reason, Reason::NonFinite),
                "movement kick in log mode: {reason:?}"
            );
        }
        let _ = player.guard_mut().movement.take_suppressed();
        let _ = recidivism.blocked_for(xuid, now);
    }
});
