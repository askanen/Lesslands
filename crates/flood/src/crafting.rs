use std::time::{Duration, Instant};

use lesslands_proto::packets::common::Vec3;
use lesslands_proto::packets::crafting::{CraftingData, RecipeDescriptor, RecipeInput};
use lesslands_proto::packets::inventory::{FullContainerName, container};
use lesslands_proto::packets::player_auth_input::{InputFlag, InputFlags};
use lesslands_proto::packets::registries::ItemRegistry;
use lesslands_proto::packets::stack_request::{SlotRef, StackAction, StackRequest};
use lesslands_proto::packets::{ClientPacket, CreativeContent, ItemStackRequest};

use crate::client::Client;
use crate::items::{EYE_HEIGHT, INPUT_EVERY};
use crate::legit;
use crate::util::{Pacer, Rng, Tally};

pub const LOG: &str = "minecraft:oak_log";
pub const PLANKS_PER_LOG: i32 = 4;
pub const GRID_SLOT: u8 = 28;
pub const CREATED_SLOT: u8 = 50;
pub const HOSTILE_ONE_IN: usize = 200;
pub const REQUESTS_PER_PACKET: usize = 4;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Book {
    log_item: Option<i32>,
    log_creative: Option<u32>,
    planks_recipe: Option<u32>,
}

impl Book {
    pub fn items(&mut self, registry: &ItemRegistry) {
        self.log_item = registry
            .items
            .iter()
            .find(|i| i.name == LOG)
            .map(|i| i32::from(i.runtime_id));
    }

    pub fn creative(&mut self, content: &CreativeContent) {
        let Some(log) = self.log_item else {
            return;
        };
        self.log_creative = content
            .items
            .iter()
            .find(|i| i.item.network_id == log)
            .map(|i| i.creative_network_id);
    }

    pub fn recipes(&mut self, data: &CraftingData) {
        let from_log = |input: &[RecipeInput], count: i32| {
            matches!(input, [RecipeInput { descriptor: RecipeDescriptor::Default { name, .. }, count: 1 }] if name == LOG)
                && count == PLANKS_PER_LOG
        };
        let shaped = data
            .shaped
            .iter()
            .map(|r| (&r.input, &r.output, r.network_id));
        let shapeless = data
            .shapeless
            .iter()
            .map(|r| (&r.input, &r.output, r.network_id));
        self.planks_recipe = shaped
            .chain(shapeless)
            .find(|(input, output, _)| {
                output
                    .first()
                    .is_some_and(|o| from_log(input, i32::from(o.count)))
            })
            .map(|(_, _, id)| id);
    }

    pub fn ready(&self) -> Option<(u32, u32)> {
        Some((self.log_creative?, self.planks_recipe?))
    }
}

fn slot_ref(container_id: u8, slot: u8, stack_network_id: i32) -> SlotRef {
    SlotRef {
        container: FullContainerName::of(container_id),
        slot,
        stack_network_id,
    }
}

fn cycle(request_id: i32, log: u32, planks: u32) -> Vec<StackAction> {
    let created = slot_ref(container::CREATED_OUTPUT, CREATED_SLOT, request_id);
    vec![
        StackAction::CraftCreative {
            creative_item_network_id: log,
            crafts: 1,
        },
        StackAction::Place {
            count: 1,
            source: created,
            destination: slot_ref(container::CRAFTING_INPUT, GRID_SLOT, 0),
        },
        StackAction::CraftRecipe {
            recipe_network_id: planks,
            crafts: 1,
        },
        StackAction::Consume {
            count: 1,
            source: slot_ref(container::CRAFTING_INPUT, GRID_SLOT, request_id),
        },
        StackAction::Destroy {
            count: PLANKS_PER_LOG as u8,
            source: created,
        },
    ]
}

fn hostile(
    rng: &mut Rng,
    request_id: i32,
    log: u32,
    planks: u32,
) -> (&'static str, Vec<StackAction>) {
    let mut actions = cycle(request_id, log, planks);
    let label = match rng.below(5) {
        0 => {
            actions.push(StackAction::CraftRecipe {
                recipe_network_id: rng.next() as u32 | 0x8000_0000,
                crafts: 1,
            });
            "unknown recipe"
        }
        1 => {
            actions.insert(
                2,
                StackAction::Consume {
                    count: 1,
                    source: slot_ref(container::CRAFTING_INPUT, GRID_SLOT, request_id),
                },
            );
            "consume before the craft"
        }
        2 => {
            actions.push(StackAction::Create {
                results_slot: 4 + rng.below(250) as u8,
            });
            "results slot out of range"
        }
        3 => {
            actions.push(StackAction::CraftRecipe {
                recipe_network_id: planks,
                crafts: 65 + rng.below(190) as u8,
            });
            "too many crafts"
        }
        _ => {
            if let Some(StackAction::Consume { count, .. }) = actions.get_mut(3) {
                *count = 2 + rng.below(60) as u8;
            }
            "consume more than the grid holds"
        }
    };
    (label, actions)
}

pub fn session(client: &mut Client, rate: u32, deadline: Instant, tally: &Tally, rng: &mut Rng) {
    let spawn = client.position.unwrap_or(Vec3 {
        x: 0.5,
        y: -60.0 + EYE_HEIGHT,
        z: 0.5,
    });
    let Some((log, planks)) = client.craft.ready() else {
        tally.bump("crafting: no oak log in the creative menu or no planks recipe (game_mode must be \"creative\")");
        return;
    };
    let mut tick = 0u64;
    let mut next = Instant::now();
    let mut pacer = Pacer::new(rate.max(1));
    let mut request_id = -1i32;
    let mut sent = 0u64;
    let ok_before = client.stack_ok;
    let refused_before = client.stack_refused;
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
        let mut requests = Vec::with_capacity(REQUESTS_PER_PACKET);
        for _ in 0..REQUESTS_PER_PACKET {
            request_id = request_id.checked_sub(2).unwrap_or(-1);
            let actions = if rng.below(HOSTILE_ONE_IN) == 0 {
                let (label, actions) = hostile(rng, request_id, log, planks);
                tally.bump(format!("crafting: sent {label}"));
                actions
            } else {
                cycle(request_id, log, planks)
            };
            requests.push(StackRequest {
                request_id,
                actions,
                filter_strings: Vec::new(),
                filter_cause: 0,
            });
        }
        sent += requests.len() as u64;
        let packet: ClientPacket = ItemStackRequest { requests }.into();
        if client.send(&[packet]).is_err() {
            break;
        }
        client.step(Duration::ZERO);
    }
    let settle = Instant::now() + Duration::from_secs(3);
    while client.alive() && Instant::now() < settle {
        client.step(Duration::from_millis(20));
    }
    tally.add("crafting: craft requests sent", sent);
    tally.add("crafting: crafts accepted", client.stack_ok - ok_before);
    tally.add(
        "crafting: crafts refused",
        client.stack_refused - refused_before,
    );
    let end = client.ending.as_ref().map_or_else(
        || "still connected at the end".to_string(),
        ToString::to_string,
    );
    tally.bump(format!("session ended: {end}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_crafts_are_encodable_and_differ_from_the_cycle() {
        let mut rng = Rng::seeded(5);
        for n in 0..100 {
            let id = -1 - 2 * n;
            let (_, actions) = hostile(&mut rng, id, 7, 9);
            assert_ne!(actions, cycle(id, 7, 9));
            let packet: ClientPacket = ItemStackRequest {
                requests: vec![StackRequest {
                    request_id: id,
                    actions,
                    filter_strings: Vec::new(),
                    filter_cause: 0,
                }],
            }
            .into();
            assert!(crate::client::encode(&[packet]).is_ok());
        }
    }

    #[test]
    fn a_book_is_ready_only_with_both_ids() {
        let mut book = Book::default();
        assert_eq!(book.ready(), None);
        book.log_creative = Some(3);
        assert_eq!(book.ready(), None);
        book.planks_recipe = Some(8);
        assert_eq!(book.ready(), Some((3, 8)));
    }
}
