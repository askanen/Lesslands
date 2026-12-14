use std::time::{Duration, Instant};

use lesslands_proto::packets::common::{BlockPos, Vec3};
use lesslands_proto::packets::inventory::{FullContainerName, TransactionData, container};
use lesslands_proto::packets::item::ItemInstance;
use lesslands_proto::packets::player_auth_input::{
    InputFlag, InputFlags, PredictedResult, TriggerType, UseItemAction, UseItemTransaction,
};
use lesslands_proto::packets::stack_request::{SlotRef, StackAction, StackRequest};
use lesslands_proto::packets::{ClientPacket, InventoryTransaction, ItemStackRequest};

use crate::client::Client;
use crate::items::{EYE_HEIGHT, INPUT_EVERY, column};
use crate::legit;
use crate::util::{Pacer, Rng, Tally};

pub const LEVELS: i32 = 12;
pub const HOSTILE_ONE_IN: usize = 10;
pub const CREATED_SLOT: u8 = 50;

fn take_from_menu(creative_id: u32) -> ClientPacket {
    ItemStackRequest {
        requests: vec![StackRequest {
            request_id: -1,
            actions: vec![
                StackAction::CraftCreative {
                    creative_item_network_id: creative_id,
                    crafts: 1,
                },
                StackAction::Take {
                    count: 64,
                    source: SlotRef {
                        container: FullContainerName::of(container::CREATED_OUTPUT),
                        slot: CREATED_SLOT,
                        stack_network_id: -1,
                    },
                    destination: SlotRef {
                        container: FullContainerName::of(container::HOTBAR),
                        slot: 0,
                        stack_network_id: 0,
                    },
                },
            ],
            filter_strings: Vec::new(),
            filter_cause: 0,
        }],
    }
    .into()
}

fn click(clicked: BlockPos, face: u8, network_id: i16, position: Vec3, at: Vec3) -> ClientPacket {
    InventoryTransaction {
        legacy_request_id: 0,
        legacy_set_item_slots: None,
        actions: Vec::new(),
        data: TransactionData::UseItem(Box::new(UseItemTransaction {
            legacy_request_id: 0,
            legacy_set_item_slots: None,
            actions: Vec::new(),
            action_type: UseItemAction::ClickBlock,
            trigger_type: TriggerType::PlayerInput,
            block_position: clicked,
            block_face: face,
            hotbar_slot: 0,
            hand: 0,
            held_item: ItemInstance {
                network_id,
                count: 1,
                ..ItemInstance::default()
            },
            position,
            clicked_position: at,
            block_runtime_id: 0,
            client_prediction: PredictedResult::Success,
            client_cooldown_state: 0,
        })),
    }
    .into()
}

fn hostile(rng: &mut Rng, network_id: i16, position: Vec3) -> (&'static str, ClientPacket) {
    let near = BlockPos {
        x: position.x.floor() as i32 + 2,
        y: (position.y - EYE_HEIGHT).floor() as i32 - 1,
        z: position.z.floor() as i32,
    };
    let centre = Vec3 {
        x: 0.5,
        y: 1.0,
        z: 0.5,
    };
    match rng.below(5) {
        0 => (
            "out-of-range face",
            click(near, 6 + rng.below(250) as u8, network_id, position, centre),
        ),
        1 => (
            "non-finite click position",
            click(
                near,
                1,
                network_id,
                position,
                Vec3 {
                    x: f32::NAN,
                    y: f32::INFINITY,
                    z: 0.5,
                },
            ),
        ),
        2 => (
            "far out of reach",
            click(
                BlockPos {
                    x: near.x + 40 + rng.below(1000) as i32,
                    ..near
                },
                1,
                network_id,
                position,
                centre,
            ),
        ),
        3 => (
            "inside the player",
            click(
                BlockPos {
                    x: near.x - 2,
                    ..near
                },
                1,
                network_id,
                position,
                centre,
            ),
        ),
        _ => (
            "item the player does not hold",
            click(near, 1, rng.next() as i16, position, centre),
        ),
    }
}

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
    let ground = (spawn.y - EYE_HEIGHT).floor() as i32 - 1;
    let Some((creative_id, network_id)) = client.creative_block else {
        tally.bump("placing: no block in the creative menu (game_mode must be \"creative\")");
        return;
    };
    if client.send(&[take_from_menu(creative_id)]).is_err() {
        return;
    }
    let mut tick = 0u64;
    let mut next = Instant::now();
    let mut pacer = Pacer::new(rate.max(1));
    let mut placed = 0u64;
    let mut slot = 0usize;
    while Instant::now() < deadline && client.alive() {
        if Instant::now() >= next {
            next += INPUT_EVERY;
            tick += 1;
            let mut flags = InputFlags::default();
            flags.insert(InputFlag::VerticalCollision);
            if tick == 1 {
                flags.insert(InputFlag::HandledTeleport);
            }
            if client
                .send(&[legit::input(spawn, tick, flags).into()])
                .is_err()
            {
                break;
            }
        }
        pacer.wait();
        let packet = if rng.below(HOSTILE_ONE_IN) == 0 {
            let (label, packet) = hostile(rng, network_id, spawn);
            tally.bump(format!("placing: sent {label}"));
            packet
        } else {
            let round = slot / LEVELS as usize;
            let level = (slot % LEVELS as usize) as i32;
            slot += 1;
            let (dx, dz) = column(index, clients, round);
            placed += 1;
            click(
                BlockPos {
                    x: origin.0 + dx,
                    y: ground + level,
                    z: origin.1 + dz,
                },
                1,
                network_id,
                spawn,
                Vec3 {
                    x: 0.5,
                    y: 1.0,
                    z: 0.5,
                },
            )
        };
        if client.send(&[packet]).is_err() {
            break;
        }
        client.step(Duration::ZERO);
    }
    let settle = Instant::now() + Duration::from_secs(3);
    while client.alive() && Instant::now() < settle {
        client.step(Duration::from_millis(20));
    }
    tally.add("placing: placements sent", placed);
    tally.add("placing: block updates received", client.block_updates);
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
    fn hostile_clicks_are_encodable() {
        let mut rng = Rng::seeded(9);
        for _ in 0..100 {
            let (_, packet) = hostile(
                &mut rng,
                1,
                Vec3 {
                    x: 0.5,
                    y: -58.38,
                    z: 0.5,
                },
            );
            let ClientPacket::InventoryTransaction(t) = packet else {
                unreachable!()
            };
            assert!(matches!(t.data, TransactionData::UseItem(_)));
        }
    }
}
