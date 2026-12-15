use std::time::Instant;

use lesslands_net::session::SessionId;
use lesslands_proto::packets::player_auth_input::UseItemTransaction;
use lesslands_sim::eating::{Use, food_of, use_food};
use lesslands_sim::inventory::{HOTBAR_SLOTS, Place};
use lesslands_sim::survival::hunger::MAX_FOOD;
use lesslands_world::Stack;

use super::{End, Game, Mode, Session, Stage};

impl Game {
    pub(super) fn use_item_in_air(
        &mut self,
        s: &mut Session,
        t: &UseItemTransaction,
        now: Instant,
    ) -> Result<(), End> {
        if s.stage != Stage::Playing {
            return Ok(());
        }
        let creative = self.setup.game_mode == Mode::Creative;
        let tick = self.tick;
        let Some(mut view) = s.view.take() else {
            return Ok(());
        };
        if !view.health.alive() {
            view.eating = None;
            s.view = Some(view);
            return Ok(());
        }
        if let Ok(slot) = u8::try_from(t.hotbar_slot)
            && slot < HOTBAR_SLOTS
        {
            view.inventory.set_held_slot(slot);
        }
        let slot = view.inventory.held_slot();
        let held = view.inventory.held().map(|h| h.stack);
        let food = held
            .and_then(|h| self.item_table.get(h.item))
            .and_then(|d| food_of(&d.name));
        let (Some(held), Some(food)) = (held, food) else {
            view.eating = None;
            s.view = Some(view);
            return Ok(());
        };
        let full = view.health.food() >= MAX_FOOD;
        let used = use_food(
            &mut view.eating,
            slot,
            held.item,
            food,
            full,
            creative,
            tick,
        );
        if let Use::Ate(food) = used
            && view.health.eat(food.points, food.saturation)
            && !creative
        {
            let place = Place::Main(slot);
            if view.inventory.take(place, 1).is_some() {
                view.dirty.push(place);
            }
            if let Some(residue) = food.residue.and_then(|r| self.item_table.by_name(r)) {
                let left = Stack::new(residue, 1);
                let (added, changed) = view.inventory.add(&self.item_table, left);
                view.dirty.extend(changed);
                if added == 0 {
                    self.throw(&mut view, left, now);
                }
            }
        }
        s.view = Some(view);
        Ok(())
    }

    pub fn exhaust_player(&mut self, session: SessionId, points: f32) -> Option<u8> {
        let difficulty = self.difficulty;
        let view = self.sessions.get_mut(&session)?.view.as_mut()?;
        view.health.exhaust(points, difficulty);
        Some(view.health.food())
    }

    pub(super) fn stop_eating(&mut self, s: &mut Session) {
        if let Some(view) = s.view.as_mut() {
            view.eating = None;
        }
    }
}
