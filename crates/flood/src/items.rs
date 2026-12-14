use std::time::{Duration, Instant};

use lesslands_proto::packets::common::{BlockPos, Vec3};
use lesslands_proto::packets::inventory::{FullContainerName, container};
use lesslands_proto::packets::player_auth_input::{
    InputFlag, InputFlags, PlayerAction, PlayerBlockAction,
};
use lesslands_proto::packets::stack_request::{SlotRef, StackAction, StackRequest};
use lesslands_proto::packets::{ClientPacket, ItemStackRequest};

use crate::client::Client;
use crate::legit;
use crate::util::{Pacer, Rng, Tally};

pub const INPUT_EVERY: Duration = Duration::from_millis(50);
pub const BREAK_TICKS: u64 = 20;
pub const FALL_TICKS: u64 = 10;
pub const MAX_DEPTH: i32 = 3;
pub const EYE_HEIGHT: f32 = 1.62;
pub const BIG_BATCH: usize = 64;
pub const HOSTILE_ONE_IN: usize = 500;

const CONTAINERS: [u8; 8] = [
    container::HOTBAR,
    container::INVENTORY,
    container::COMBINED_HOTBAR_AND_INVENTORY,
    container::ARMOR,
    container::OFFHAND,
    container::CURSOR,
    container::CRAFTING_INPUT,
    container::CREATED_OUTPUT,
];

fn slot_ref(container_id: u8, slot: u8, stack_network_id: i32) -> SlotRef {
    SlotRef {
        container: FullContainerName::of(container_id),
        slot,
        stack_network_id,
    }
}

type Hotbar = [Option<(i32, u16)>; 9];

fn random_slot(rng: &mut Rng, hotbar: &Hotbar) -> SlotRef {
    let container_id = CONTAINERS[rng.below(CONTAINERS.len())];
    let slot = rng.below(40) as u8;
    let known = hotbar
        .get(usize::from(slot))
        .copied()
        .flatten()
        .map_or(0, |(id, _)| id);
    let id = match rng.below(4) {
        0 => known,
        1 => rng.next() as i32,
        2 => -(rng.below(64) as i32) - 1,
        _ => 0,
    };
    slot_ref(container_id, slot, id)
}

fn garbage_action(rng: &mut Rng, hotbar: &Hotbar) -> StackAction {
    let count = match rng.below(3) {
        0 => 1,
        1 => rng.below(64) as u8 + 1,
        _ => rng.next() as u8,
    };
    match rng.below(7) {
        0 => StackAction::Take {
            count,
            source: random_slot(rng, hotbar),
            destination: random_slot(rng, hotbar),
        },
        1 => StackAction::Place {
            count,
            source: random_slot(rng, hotbar),
            destination: random_slot(rng, hotbar),
        },
        2 => StackAction::Swap {
            source: random_slot(rng, hotbar),
            destination: random_slot(rng, hotbar),
        },
        3 => StackAction::Drop {
            count,
            source: random_slot(rng, hotbar),
            randomly: false,
        },
        4 => StackAction::Destroy {
            count,
            source: random_slot(rng, hotbar),
        },
        5 => StackAction::MineBlock {
            hotbar_slot: rng.below(12) as i32,
            predicted_durability: 0,
            stack_network_id: rng.below(16) as i32,
        },
        _ => StackAction::CraftRecipe {
            recipe_network_id: rng.next() as u32,
            crafts: 1,
        },
    }
}

fn stale_action(rng: &mut Rng) -> StackAction {
    let slot = rng.below(9) as u8;
    let id = 1_000_000 + rng.below(1_000_000) as i32;
    match rng.below(4) {
        0 => StackAction::CraftRecipe {
            recipe_network_id: rng.next() as u32,
            crafts: 1,
        },
        1 => StackAction::Take {
            count: 1,
            source: slot_ref(container::CRAFTING_INPUT, 28 + slot, 0),
            destination: slot_ref(container::CURSOR, 0, 0),
        },
        2 => StackAction::Drop {
            count: 1,
            source: slot_ref(container::HOTBAR, slot, id),
            randomly: false,
        },
        _ => StackAction::Swap {
            source: slot_ref(container::HOTBAR, slot, id),
            destination: slot_ref(container::INVENTORY, 9 + slot, -(rng.below(64) as i32) - 1),
        },
    }
}

fn garbage(rng: &mut Rng, hotbar: &Hotbar, next_id: &mut i32) -> ClientPacket {
    if rng.below(HOSTILE_ONE_IN) != 0 {
        *next_id = next_id.wrapping_sub(2);
        return ItemStackRequest {
            requests: (0..1 + rng.below(4))
                .map(|_| {
                    *next_id = next_id.wrapping_sub(2);
                    StackRequest {
                        request_id: *next_id,
                        actions: vec![stale_action(rng)],
                        filter_strings: Vec::new(),
                        filter_cause: 0,
                    }
                })
                .collect(),
        }
        .into();
    }
    let requests = if rng.below(20) == 0 {
        BIG_BATCH
    } else {
        1 + rng.below(4)
    };
    ItemStackRequest {
        requests: (0..requests)
            .map(|_| {
                *next_id = next_id.wrapping_sub(2);
                StackRequest {
                    request_id: *next_id,
                    actions: (0..1 + rng.below(3))
                        .map(|_| garbage_action(rng, hotbar))
                        .collect(),
                    filter_strings: Vec::new(),
                    filter_cause: 0,
                }
            })
            .collect(),
    }
    .into()
}

fn drop_one(client: &Client, next_id: &mut i32) -> Option<ClientPacket> {
    let (slot, (id, _)) = client
        .hotbar
        .iter()
        .enumerate()
        .find_map(|(i, s)| s.map(|s| (i, s)))?;
    *next_id = next_id.wrapping_sub(2);
    Some(
        ItemStackRequest {
            requests: vec![StackRequest {
                request_id: *next_id,
                actions: vec![StackAction::Drop {
                    count: 1,
                    source: slot_ref(container::HOTBAR, u8::try_from(slot).ok()?, id),
                    randomly: false,
                }],
                filter_strings: Vec::new(),
                filter_cause: 0,
            }],
        }
        .into(),
    )
}

pub fn column(index: usize, clients: usize, round: usize) -> (i32, i32) {
    RING[(index + round * clients.max(1)) % RING.len()]
}

const RING: [(i32, i32); 24] = [
    (2, 0),
    (-2, 0),
    (0, 2),
    (0, -2),
    (2, 2),
    (-2, -2),
    (2, -2),
    (-2, 2),
    (3, 1),
    (-3, -1),
    (1, -3),
    (-1, 3),
    (3, -2),
    (-3, 2),
    (2, 3),
    (-2, -3),
    (4, 0),
    (-4, 0),
    (0, 4),
    (0, -4),
    (4, 3),
    (-4, -3),
    (3, -4),
    (-3, 4),
];

pub fn session(
    client: &mut Client,
    index: usize,
    clients: usize,
    rate: u32,
    deadline: Instant,
    tally: &Tally,
    rng: &mut Rng,
) {
    let spawn = client.position.unwrap_or(Vec3 {
        x: 0.5,
        y: -60.0 + EYE_HEIGHT,
        z: 0.5,
    });
    let origin = (spawn.x.floor() as i32, spawn.z.floor() as i32);
    let feet = spawn.y - EYE_HEIGHT;
    let mut round = 0;
    let mut depth = 0;
    let mut tick = 0u64;
    let mut break_from = FALL_TICKS;
    let mut next = Instant::now();
    let mut pacer = Pacer::new(rate.max(1));
    let mut next_id = -1i32;
    let mut garbage_sent = 0u64;
    let mut drops_sent = 0u64;
    while Instant::now() < deadline && client.alive() {
        if Instant::now() >= next {
            next += INPUT_EVERY;
            tick += 1;
            let mut flags = InputFlags::default();
            flags.insert(InputFlag::VerticalCollision);
            if tick == 1 {
                flags.insert(InputFlag::HandledTeleport);
            }
            let position = spawn;
            let mut input = legit::input(position, tick, flags);
            let (dx, dz) = column(index, clients, round);
            let target = BlockPos {
                x: origin.0 + dx,
                y: feet.floor() as i32 - 1 - depth,
                z: origin.1 + dz,
            };
            if depth >= MAX_DEPTH && round + 1 < RING.len() {
                round += 1;
                depth = 0;
            }
            let action = if depth >= MAX_DEPTH || tick < break_from {
                None
            } else if tick == break_from {
                Some(vec![PlayerAction::START_BREAK])
            } else if tick < break_from + BREAK_TICKS {
                Some(vec![PlayerAction::CONTINUE_DESTROY_BLOCK])
            } else {
                depth += 1;
                break_from = tick + FALL_TICKS;
                Some(vec![
                    PlayerAction::STOP_BREAK,
                    PlayerAction::PREDICT_DESTROY_BLOCK,
                ])
            };
            if let Some(actions) = action {
                input.input_flags.insert(InputFlag::PerformBlockActions);
                input.block_actions = Some(
                    actions
                        .into_iter()
                        .map(|action| PlayerBlockAction {
                            action,
                            position: target,
                            face: 1,
                        })
                        .collect(),
                );
            }
            let mut packets: Vec<ClientPacket> = vec![input.into()];
            if let Some(drop) = drop_one(client, &mut next_id) {
                packets.push(drop);
                drops_sent += 1;
            }
            if client.send(&packets).is_err() {
                break;
            }
        }
        pacer.wait();
        let hotbar = client.hotbar;
        if client.send(&[garbage(rng, &hotbar, &mut next_id)]).is_err() {
            break;
        }
        garbage_sent += 1;
        client.step(Duration::ZERO);
    }
    let settle = Instant::now() + Duration::from_secs(3);
    while client.alive() && Instant::now() < settle {
        client.step(Duration::from_millis(20));
    }
    tally.add("items: garbage stack request packets sent", garbage_sent);
    tally.add("items: drops of a held stack sent", drops_sent);
    tally.add("items: stack requests accepted", client.stack_ok);
    tally.add("items: stack requests refused", client.stack_refused);
    tally.add("items: item entities seen", client.items_seen);
    tally.add("items: items picked up", client.items_taken);
    let end = client.ending.as_ref().map_or_else(
        || "still connected at the end".to_string(),
        ToString::to_string,
    );
    tally.bump(format!("session ended: {end}"));
    if client.corrections > 0 {
        tally.add("movement corrections received", client.corrections);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_stay_off_the_spawn_and_within_reach() {
        for index in 0..32 {
            for round in 0..RING.len() {
                let (x, z) = column(index, 8, round);
                assert!(x.abs().max(z.abs()) >= 2);
                assert!(x * x + z * z <= 25);
            }
        }
    }

    #[test]
    fn garbage_stays_within_the_decoder_limits() {
        let mut rng = Rng::seeded(4);
        let mut next = -1;
        for _ in 0..200 {
            let ClientPacket::ItemStackRequest(p) = garbage(&mut rng, &[None; 9], &mut next) else {
                unreachable!()
            };
            assert!(p.requests.len() <= BIG_BATCH);
            assert!(
                p.requests
                    .iter()
                    .all(|r| r.request_id < 0 && r.request_id % 2 != 0)
            );
        }
    }
}
