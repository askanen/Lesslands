use std::time::Instant;

use lesslands_net::session::SessionId;
use lesslands_proto::packets::common::Vec3;
use lesslands_proto::packets::login::DisconnectReason;
use lesslands_sim::inventory::{Inventory, Place};
use lesslands_sim::player::Rotation;
use lesslands_sim::survival::Stats;
use lesslands_storage::player::{MAIN_SLOTS, SLOT_CURSOR, SLOT_OFFHAND, valid_item_name};
use lesslands_storage::{PlayerData, PlayerOutcome, SavedBody, SavedItem, SavedVitals};
use lesslands_world::{ItemTable, Stack};

use super::health::Health;
use super::{End, Game, Mode, Session, View};

pub const MAX_HORIZONTAL: f32 = 30_000_000.0;
pub const MAX_VERTICAL: f32 = 20_000_000.0;
pub const OVERWORLD: u8 = 0;
pub const SURVIVAL: u8 = 0;
pub const CREATIVE: u8 = 1;

#[derive(Debug, Default)]
pub(super) enum Profile {
    #[default]
    None,
    Loading {
        ticket: u64,
        start: bool,
    },
    Ready(Option<Box<PlayerData>>),
}

#[derive(Debug)]
pub(super) struct Restored {
    pub(super) feet: Vec3,
    pub(super) rotation: Rotation,
    pub(super) inventory: Inventory,
    pub(super) health: Health,
}

pub(super) const fn mode_id(mode: Mode) -> u8 {
    match mode {
        Mode::Survival => SURVIVAL,
        Mode::Creative => CREATIVE,
    }
}

fn place_of(slot: u8) -> Option<Place> {
    match slot {
        s if s < MAIN_SLOTS => Some(Place::Main(s)),
        s if s < SLOT_OFFHAND => Some(Place::Armor(s - MAIN_SLOTS)),
        SLOT_OFFHAND => Some(Place::Offhand),
        SLOT_CURSOR => Some(Place::Cursor),
        _ => None,
    }
}

fn slot_of(place: Place) -> Option<u8> {
    match place {
        Place::Main(i) if i < MAIN_SLOTS => Some(i),
        Place::Armor(i) if i < SLOT_OFFHAND - MAIN_SLOTS => Some(MAIN_SLOTS + i),
        Place::Offhand => Some(SLOT_OFFHAND),
        Place::Cursor => Some(SLOT_CURSOR),
        Place::Main(_) | Place::Armor(_) | Place::Created | Place::Grid(_) | Place::Block(_) => {
            None
        }
    }
}

fn angle(v: f32) -> f32 {
    if v.is_finite() {
        (v + 180.0).rem_euclid(360.0) - 180.0
    } else {
        0.0
    }
}

fn rotation_of(body: &SavedBody) -> Rotation {
    Rotation {
        pitch: if body.pitch.is_finite() {
            body.pitch.clamp(-90.0, 90.0)
        } else {
            0.0
        },
        yaw: angle(body.yaw),
        head_yaw: angle(body.head_yaw),
    }
}

fn feet_of(body: &SavedBody) -> Option<Vec3> {
    let [x, y, z] = body.position;
    let usable = body.dimension == OVERWORLD
        && x.is_finite()
        && y.is_finite()
        && z.is_finite()
        && x.abs() <= MAX_HORIZONTAL
        && z.abs() <= MAX_HORIZONTAL
        && y.abs() <= MAX_VERTICAL;
    usable.then_some(Vec3 { x, y, z })
}

fn stack_of(items: &ItemTable, item: &SavedItem) -> Option<Stack> {
    let id = items.by_name(&item.name)?;
    let damage = match items.tool(id) {
        Some(tool) if tool.durability > 0 => item.damage.min(tool.durability - 1),
        _ => 0,
    };
    Some(Stack {
        item: id,
        count: item.count.min(items.max_stack(id)).max(1),
        damage,
    })
}

pub(super) fn restore_inventory(items: &ItemTable, who: &str, data: &PlayerData) -> Inventory {
    let mut inventory = Inventory::new();
    let mut unknown = 0usize;
    let mut trimmed = 0u32;
    let mut displaced = Vec::new();
    for item in &data.items {
        let (Some(place), Some(stack)) = (place_of(item.slot), stack_of(items, item)) else {
            unknown += 1;
            continue;
        };
        trimmed += u32::from(item.count.saturating_sub(stack.count));
        if inventory.accepts(items, place, &stack).is_ok() {
            inventory.set(place, Some(stack));
        } else {
            displaced.push(stack);
        }
    }
    let mut lost = 0u32;
    for stack in displaced {
        let (added, _) = inventory.add(items, stack);
        lost += u32::from(stack.count.saturating_sub(added));
    }
    let _ = inventory.return_cursor(items);
    if unknown > 0 || trimmed > 0 || lost > 0 {
        crate::warn!(
            "{who}: {unknown} saved stack(s) of unknown items dropped, {trimmed} item(s) above the stack size removed, {lost} misplaced item(s) without room removed"
        );
    }
    inventory
}

pub(super) fn snapshot(items: &ItemTable, mode: Mode, view: &View) -> PlayerData {
    let feet = view.player.feet();
    let rotation = view.player.rotation();
    let stats = view.health.vitals().stats();
    let mut inventory = view.inventory.clone();
    let _ = inventory.close_window(items);
    let saved = Inventory::places()
        .filter_map(|place| {
            let slot = slot_of(place)?;
            let stack = inventory.get(place)?.stack;
            let name = items.get(stack.item)?.name.as_ref();
            valid_item_name(name).then(|| SavedItem {
                slot,
                name: name.to_owned(),
                count: stack.count,
                damage: stack.damage,
            })
        })
        .collect();
    PlayerData {
        body: SavedBody {
            dimension: OVERWORLD,
            position: [feet.x, feet.y, feet.z],
            pitch: rotation.pitch,
            yaw: rotation.yaw,
            head_yaw: rotation.head_yaw,
        },
        vitals: SavedVitals {
            health: stats.health,
            absorption: stats.absorption,
            food: stats.food,
            saturation: stats.saturation,
            exhaustion: stats.exhaustion,
            alive: view.health.alive(),
        },
        game_mode: mode_id(mode),
        held: view.inventory.held_slot(),
        items: saved,
    }
}

impl Game {
    pub(super) fn restore(&self, who: &str, data: Option<&PlayerData>) -> Restored {
        let mode = self.setup.game_mode;
        let mut restored = Restored {
            feet: self.spawn_feet(),
            rotation: Rotation::default(),
            inventory: Inventory::new(),
            health: Health::new(mode),
        };
        let Some(data) = data else {
            return restored;
        };
        restored.inventory = restore_inventory(&self.item_table, who, data);
        restored.rotation = rotation_of(&data.body);
        if !(data.vitals.alive && data.vitals.health > 0.0) {
            crate::info!("{who} left while dead and comes back at the world spawn");
            return restored;
        }
        match feet_of(&data.body) {
            Some(feet) => restored.feet = feet,
            None => crate::warn!(
                "{who}: saved position {:?} in dimension {} is not usable; using the world spawn",
                data.body.position,
                data.body.dimension
            ),
        }
        let v = &data.vitals;
        restored.health = Health::restored(
            mode,
            Stats {
                health: v.health,
                absorption: v.absorption,
                food: v.food,
                saturation: v.saturation,
                exhaustion: v.exhaustion,
            },
        );
        restored
    }

    pub(super) fn request_profile(&mut self, xuid: u64, id: SessionId) -> Result<Profile, End> {
        let Some(p) = self.persistence.as_mut() else {
            return Ok(Profile::Ready(None));
        };
        match p.load(xuid, id) {
            Some(ticket) => Ok(Profile::Loading {
                ticket,
                start: false,
            }),
            None => {
                crate::error!(
                    "session {}: login refused, the world storage is closed",
                    id.get()
                );
                Err(End::Disconnect(DisconnectReason::UNKNOWN, "Server error"))
            }
        }
    }

    pub(super) fn take_profile(&self, s: &mut Session) -> Option<Restored> {
        let who = s.name.as_deref().unwrap_or("a player");
        match std::mem::take(&mut s.profile) {
            Profile::Loading { ticket, .. } => {
                s.profile = Profile::Loading {
                    ticket,
                    start: true,
                };
                None
            }
            Profile::Ready(data) => Some(self.restore(who, data.as_deref())),
            Profile::None => Some(self.restore(who, None)),
        }
    }

    pub(super) fn poll_profiles(&mut self, now: Instant) {
        let Some(p) = self.persistence.as_mut() else {
            return;
        };
        for (id, load) in p.answered() {
            let Some(mut s) = self.sessions.remove(&id) else {
                continue;
            };
            let start = match s.profile {
                Profile::Loading { ticket, start } if ticket == load.ticket => start,
                _ => {
                    self.sessions.insert(id, s);
                    continue;
                }
            };
            let who = s
                .name
                .clone()
                .unwrap_or_else(|| format!("session {}", id.get()));
            let result = match load.outcome {
                _ if load.xuid != s.identity.xuid => {
                    crate::error!("{who}: player data answered for another account");
                    Err(End::Disconnect(DisconnectReason::UNKNOWN, "Server error"))
                }
                PlayerOutcome::Found(data) => {
                    s.profile = Profile::Ready(Some(data));
                    Ok(())
                }
                PlayerOutcome::New => {
                    s.profile = Profile::Ready(None);
                    Ok(())
                }
                PlayerOutcome::SetAside(why) => {
                    crate::warn!(
                        "{who}: the saved player data was unreadable ({why}); starting with default data"
                    );
                    s.profile = Profile::Ready(None);
                    Ok(())
                }
                PlayerOutcome::Failed(why) => {
                    crate::error!("{who}: cannot load the player data ({why}); login refused");
                    Err(End::Disconnect(DisconnectReason::UNKNOWN, "Server error"))
                }
            };
            let result = result
                .and_then(|()| {
                    if start {
                        self.start_game(&mut s, id, now)
                    } else {
                        Ok(())
                    }
                })
                .and_then(|()| self.flush(id, &mut s));
            self.settle(id, s, result, now);
        }
    }

    pub(super) fn leave(&mut self, s: &Session) {
        let Some(p) = self.persistence.as_mut() else {
            return;
        };
        if let Profile::Loading { ticket, .. } = s.profile {
            p.forget(ticket);
        }
        let Some(view) = s.view.as_ref() else {
            return;
        };
        let data = snapshot(&self.item_table, self.setup.game_mode, view);
        if !p.saver().save_player(s.identity.xuid, data) {
            crate::error!(
                "{}: the player data could not be queued for saving",
                s.name.as_deref().unwrap_or("a player")
            );
        }
    }

    pub(super) fn save_players(&self) -> usize {
        let Some(p) = self.persistence.as_ref() else {
            return 0;
        };
        let mut saved = 0;
        for s in self.sessions.values() {
            let Some(view) = s.view.as_ref() else {
                continue;
            };
            let data = snapshot(&self.item_table, self.setup.game_mode, view);
            if p.saver().save_player(s.identity.xuid, data) {
                saved += 1;
            }
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use lesslands_sim::inventory::{ARMOR_SLOTS, MAIN_SLOTS as SIM_MAIN};
    use lesslands_storage::player::SLOTS;
    use lesslands_world::{BlockStates, Vanilla};

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn table() -> Result<ItemTable, Box<dyn std::error::Error>> {
        let vanilla = Vanilla::load()?;
        let states = BlockStates::vanilla()?;
        ItemTable::new(&vanilla.items, &states).map_err(|e| format!("{e:?}").into())
    }

    fn item(slot: u8, name: &str, count: u8, damage: u16) -> SavedItem {
        SavedItem {
            slot,
            name: name.into(),
            count,
            damage,
        }
    }

    fn data(items: Vec<SavedItem>) -> PlayerData {
        PlayerData {
            body: SavedBody {
                dimension: OVERWORLD,
                position: [1.5, -60.0, 2.5],
                pitch: 0.0,
                yaw: 0.0,
                head_yaw: 0.0,
            },
            vitals: SavedVitals {
                health: 20.0,
                absorption: 0.0,
                food: 20,
                saturation: 5.0,
                exhaustion: 0.0,
                alive: true,
            },
            game_mode: SURVIVAL,
            held: 0,
            items,
        }
    }

    #[test]
    fn slots_map_one_to_one_onto_inventory_places() {
        assert_eq!(usize::from(MAIN_SLOTS), SIM_MAIN);
        assert_eq!(usize::from(SLOT_OFFHAND - MAIN_SLOTS), ARMOR_SLOTS);
        let places: Vec<Place> = Inventory::places()
            .filter(|p| !matches!(p, Place::Grid(_)))
            .collect();
        assert_eq!(places.len(), usize::from(SLOTS));
        for place in places {
            let slot = slot_of(place);
            assert_eq!(slot.and_then(place_of), Some(place));
        }
        assert_eq!(slot_of(Place::Created), None);
        assert_eq!(slot_of(Place::Grid(0)), None);
        assert_eq!(slot_of(Place::Block(0)), None);
        assert_eq!(place_of(SLOTS), None);
    }

    #[test]
    fn every_vanilla_item_name_can_be_saved() -> TestResult {
        let items = table()?;
        for id in items.ids() {
            let name = &items.get(id).ok_or("def")?.name;
            assert!(valid_item_name(name), "{name}");
        }
        Ok(())
    }

    #[test]
    fn loaded_stacks_are_checked_against_the_item_table() -> TestResult {
        let items = table()?;
        let pick = items.by_name("minecraft:diamond_pickaxe").ok_or("pick")?;
        let durability = items.tool(pick).ok_or("tool")?.durability;
        let saved = data(vec![
            item(0, "minecraft:diamond_pickaxe", 9, u16::MAX),
            item(1, "minecraft:dirt", 200, 7),
            item(2, "minecraft:not_an_item", 5, 0),
            item(MAIN_SLOTS, "minecraft:dirt", 3, 0),
            item(MAIN_SLOTS + 1, "minecraft:iron_chestplate", 1, 0),
            item(SLOT_OFFHAND, "minecraft:shield", 1, 0),
            item(SLOT_CURSOR, "minecraft:stick", 5, 0),
        ]);
        let inventory = restore_inventory(&items, "tester", &saved);
        let get = |place| inventory.get(place).map(|s| s.stack);
        let dirt = items.by_name("minecraft:dirt").ok_or("dirt")?;
        assert_eq!(
            get(Place::Main(0)),
            Some(Stack {
                item: pick,
                count: 1,
                damage: durability - 1
            })
        );
        assert_eq!(get(Place::Main(1)), Some(Stack::new(dirt, 64)));
        assert_eq!(get(Place::Main(2)), Some(Stack::new(dirt, 3)));
        assert_eq!(
            get(Place::Main(3)).map(|s| items.get(s.item).map(|d| d.name.to_string())),
            Some(Some("minecraft:stick".into()))
        );
        assert_eq!(get(Place::Armor(0)), None);
        assert!(get(Place::Armor(1)).is_some());
        assert!(get(Place::Offhand).is_some());
        assert_eq!(get(Place::Cursor), None);
        assert_eq!(inventory.held_slot(), 0);
        Ok(())
    }

    #[test]
    fn positions_and_angles_are_bounded() {
        let body = |position: [f32; 3], dimension: u8| SavedBody {
            dimension,
            position,
            pitch: f32::NAN,
            yaw: 540.0,
            head_yaw: f32::INFINITY,
        };
        assert!(feet_of(&body([1.0, 2.0, 3.0], OVERWORLD)).is_some());
        assert!(feet_of(&body([1.0, 2.0, 3.0], 1)).is_none());
        assert!(feet_of(&body([f32::NAN, 2.0, 3.0], OVERWORLD)).is_none());
        assert!(feet_of(&body([4.0e7, 2.0, 3.0], OVERWORLD)).is_none());
        assert!(feet_of(&body([1.0, -3.0e7, 3.0], OVERWORLD)).is_none());
        assert!(feet_of(&body([1.0, 2.0, f32::NEG_INFINITY], OVERWORLD)).is_none());
        let r = rotation_of(&body([0.0; 3], OVERWORLD));
        assert_eq!((r.pitch, r.yaw, r.head_yaw), (0.0, -180.0, 0.0));
        let r = rotation_of(&SavedBody {
            pitch: -120.0,
            yaw: -45.0,
            head_yaw: 179.0,
            ..body([0.0; 3], OVERWORLD)
        });
        assert_eq!((r.pitch, r.yaw, r.head_yaw), (-90.0, -45.0, 179.0));
    }

    #[test]
    fn restored_vitals_stay_within_bounds() {
        let mode = Mode::Survival;
        let stats = |health, absorption, food, saturation, exhaustion| {
            Health::restored(
                mode,
                Stats {
                    health,
                    absorption,
                    food,
                    saturation,
                    exhaustion,
                },
            )
            .vitals()
            .stats()
        };
        let s = stats(13.5, 2.0, 15, 4.0, 1.5);
        assert_eq!(
            (s.health, s.absorption, s.food, s.saturation, s.exhaustion),
            (13.5, 2.0, 15, 4.0, 1.5)
        );
        let s = stats(f32::INFINITY, f32::NAN, 99, 50.0, 9.0);
        assert_eq!(
            (s.health, s.absorption, s.food, s.saturation, s.exhaustion),
            (20.0, 0.0, 20, 20.0, 0.0)
        );
        let s = stats(500.0, 100.0, 3, -1.0, -2.0);
        assert_eq!(
            (s.health, s.absorption, s.food, s.saturation, s.exhaustion),
            (20.0, 16.0, 3, 0.0, 0.0)
        );
        let s = stats(f32::NAN, 0.0, 3, f32::NAN, f32::NAN);
        assert_eq!((s.health, s.saturation, s.exhaustion), (20.0, 0.0, 0.0));
    }
}
