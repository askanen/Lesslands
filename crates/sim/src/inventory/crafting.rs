use lesslands_proto::packets::crafting::furnace_container;
use lesslands_proto::packets::inventory::{FullContainerName, container};
use lesslands_proto::packets::stack_request::SlotRef;
use lesslands_world::{ItemId, ItemTable, Stack};

use super::{
    BLOCK_SLOTS, CREATED_SLOT, GRID_FIRST_SLOT, GRID_SLOTS, HOTBAR_SLOTS, Inventory, MAIN_SLOTS,
    Place, Problem, SMALL_GRID_SLOTS, Slot, Window,
};
use crate::chest;
use crate::furnace::{self, Smelter, fuel_of};
use crate::recipes::{Ingredient, Recipes};

pub const MAX_CRAFTS: u8 = 64;
const MAX_SUPPLIES: usize = MAIN_SLOTS + GRID_SLOTS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pool {
    pub stack: Stack,
    pub count: u32,
    pub net_id: i32,
    pub crafted: bool,
}

impl Pool {
    pub fn slot(self) -> Slot {
        Slot {
            stack: Stack {
                count: u8::try_from(self.count).unwrap_or(u8::MAX),
                ..self.stack
            },
            net_id: self.net_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Plan {
    Grid(Vec<(u8, ItemId)>),
    Auto(Vec<Ingredient>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Craft {
    plan: Plan,
    crafts: u8,
    outputs: Vec<Option<(Stack, u32)>>,
    consumed: Vec<(Place, ItemId, u32)>,
}

pub(super) fn is_created(slot: &SlotRef) -> bool {
    slot.container.container_id == container::CREATED_OUTPUT
}

fn grid_range(window: Window) -> std::ops::Range<u8> {
    match window {
        Window::Table => SMALL_GRID_SLOTS..GRID_SLOTS as u8,
        Window::None | Window::Smelter(_) | Window::Chest { .. } => 0..SMALL_GRID_SLOTS,
    }
}

pub(super) fn grid_place(slot: &SlotRef, window: Window) -> Result<Place, Problem> {
    if slot.container.container_id == container::CREATED_OUTPUT {
        return if slot.slot == CREATED_SLOT {
            Ok(Place::Created)
        } else {
            Err(Problem::Invalid("created output slot out of range"))
        };
    }
    let index = slot
        .slot
        .checked_sub(GRID_FIRST_SLOT)
        .filter(|i| usize::from(*i) < GRID_SLOTS)
        .ok_or(Problem::Invalid("crafting slot out of range"))?;
    if grid_range(window).contains(&index) {
        Ok(Place::Grid(index))
    } else {
        Err(Problem::Refused("crafting grid not open"))
    }
}

pub(super) fn block_place(id: u8, index: u8, window: Window) -> Result<Place, Problem> {
    let other = || {
        if chest::is_block_container(id) {
            Problem::Invalid("wrong container for the open window")
        } else {
            Problem::Refused("container not open")
        }
    };
    match window {
        Window::None | Window::Table => Err(Problem::Refused("container not open")),
        Window::Chest { kind, .. } => {
            if !kind.accepts_container(id) {
                return Err(other());
            }
            if usize::from(index) < window.slots() {
                Ok(Place::Block(index))
            } else {
                Err(Problem::Invalid("container slot out of range"))
            }
        }
        Window::Smelter(_) => {
            let expected = match id {
                furnace_container::INGREDIENT
                | furnace_container::BLAST_FURNACE_INGREDIENT
                | furnace_container::SMOKER_INGREDIENT => furnace::INPUT,
                furnace_container::FUEL => furnace::FUEL,
                furnace_container::RESULT => furnace::OUTPUT,
                _ => return Err(other()),
            };
            if usize::from(index) == expected {
                Ok(Place::Block(index))
            } else {
                Err(Problem::Invalid("furnace slot out of range"))
            }
        }
    }
}

pub(super) fn block_accepts(window: Window, index: u8, name: &str) -> Result<(), Problem> {
    if let Window::Chest { .. } = window {
        return if usize::from(index) < window.slots() {
            Ok(())
        } else {
            Err(Problem::Invalid("container slot out of range"))
        };
    }
    match usize::from(index) {
        furnace::INPUT => Ok(()),
        furnace::FUEL if fuel_of(name).is_some() => Ok(()),
        furnace::FUEL => Err(Problem::Refused("not a fuel")),
        _ => Err(Problem::Refused("the furnace output takes no items")),
    }
}

fn slot_ref(place: Place, window: Window) -> SlotRef {
    let (id, slot) = match place {
        Place::Main(i) if i < HOTBAR_SLOTS => (container::HOTBAR, i),
        Place::Main(i) => (container::INVENTORY, i),
        Place::Armor(i) => (container::ARMOR, i),
        Place::Offhand => (container::OFFHAND, 1),
        Place::Cursor => (container::CURSOR, 0),
        Place::Grid(i) => (container::CRAFTING_INPUT, GRID_FIRST_SLOT + i),
        Place::Created => (container::CREATED_OUTPUT, CREATED_SLOT),
        Place::Block(i) if matches!(window, Window::Chest { .. }) => {
            let id = match window {
                Window::Chest { kind, .. } => kind.container(),
                _ => container::LEVEL_ENTITY,
            };
            (id, i)
        }
        Place::Block(i) => {
            let input = match window {
                Window::Smelter(Smelter::BlastFurnace) => {
                    furnace_container::BLAST_FURNACE_INGREDIENT
                }
                Window::Smelter(Smelter::Smoker) => furnace_container::SMOKER_INGREDIENT,
                _ => furnace_container::INGREDIENT,
            };
            let id = match usize::from(i) {
                furnace::INPUT => input,
                furnace::FUEL => furnace_container::FUEL,
                _ => furnace_container::RESULT,
            };
            (id, i)
        }
    };
    SlotRef {
        container: FullContainerName::of(id),
        slot,
        stack_network_id: 0,
    }
}

struct Flow {
    needs: Vec<u32>,
    supply: Vec<u32>,
    edges: Vec<bool>,
    flow: Vec<u32>,
}

impl Flow {
    fn new(recipes: &Recipes, needs: &[(Ingredient, u32)], supply: &[(ItemId, u32)]) -> Self {
        let edges = needs
            .iter()
            .flat_map(|(ing, _)| supply.iter().map(|(item, _)| recipes.matches(*ing, *item)))
            .collect();
        Self {
            needs: needs.iter().map(|n| n.1).collect(),
            supply: supply.iter().map(|s| s.1).collect(),
            edges,
            flow: vec![0; needs.len() * supply.len()],
        }
    }

    fn at(&self, need: usize, supply: usize) -> usize {
        need * self.supply.len() + supply
    }

    fn edge(&self, need: usize, supply: usize) -> bool {
        self.edges
            .get(self.at(need, supply))
            .copied()
            .unwrap_or(false)
    }

    fn carried(&self, need: usize, supply: usize) -> u32 {
        self.flow.get(self.at(need, supply)).copied().unwrap_or(0)
    }

    fn add(&mut self, need: usize, supply: usize, delta: i64) {
        let at = self.at(need, supply);
        if let Some(f) = self.flow.get_mut(at) {
            *f = u32::try_from(i64::from(*f) + delta).unwrap_or(0);
        }
    }

    fn path(&self, need: usize, seen: &mut [bool]) -> Option<Vec<(usize, usize)>> {
        if let Some(s) = seen.get_mut(need) {
            *s = true;
        }
        for j in 0..self.supply.len() {
            if self.edge(need, j) && self.supply.get(j).copied().unwrap_or(0) > 0 {
                return Some(vec![(need, j)]);
            }
        }
        for j in 0..self.supply.len() {
            if !self.edge(need, j) {
                continue;
            }
            for b in 0..self.needs.len() {
                if seen.get(b).copied().unwrap_or(true) || self.carried(b, j) == 0 {
                    continue;
                }
                if let Some(rest) = self.path(b, seen) {
                    let mut out = vec![(need, j)];
                    out.extend(rest);
                    return Some(out);
                }
            }
        }
        None
    }

    fn solve(mut self) -> Option<Vec<u32>> {
        for need in 0..self.needs.len() {
            while self.needs.get(need).copied().unwrap_or(0) > 0 {
                let mut seen = vec![false; self.needs.len()];
                let path = self.path(need, &mut seen)?;
                let last = path.last().map(|p| p.1)?;
                let mut d = self
                    .needs
                    .get(need)
                    .copied()
                    .unwrap_or(0)
                    .min(self.supply.get(last).copied().unwrap_or(0));
                for w in path.windows(2) {
                    if let [(_, j), (b, _)] = w {
                        d = d.min(self.carried(*b, *j));
                    }
                }
                if d == 0 {
                    return None;
                }
                let delta = i64::from(d);
                for (k, (b, j)) in path.iter().enumerate() {
                    self.add(*b, *j, delta);
                    if k > 0
                        && let Some((_, prev)) = path.get(k - 1)
                    {
                        self.add(*b, *prev, -delta);
                    }
                }
                if let Some(s) = self.supply.get_mut(last) {
                    *s -= d;
                }
                if let Some(n) = self.needs.get_mut(need) {
                    *n -= d;
                }
            }
        }
        Some(
            (0..self.supply.len())
                .map(|j| (0..self.needs.len()).map(|i| self.carried(i, j)).sum())
                .collect(),
        )
    }
}

fn group<T: Copy + PartialEq>(list: impl IntoIterator<Item = (T, u32)>) -> Vec<(T, u32)> {
    let mut out: Vec<(T, u32)> = Vec::new();
    for (key, n) in list {
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some((_, total)) => *total += n,
            None => out.push((key, n)),
        }
    }
    out
}

impl Inventory {
    pub fn window(&self) -> Window {
        self.window
    }

    pub fn open_window(&mut self, window: Window) {
        self.window = window;
        self.block = [None; BLOCK_SLOTS];
    }

    pub fn close_window(&mut self, items: &ItemTable) -> (Vec<Place>, Vec<Stack>) {
        let mut changed = Vec::new();
        let mut rest = Vec::new();
        for i in 0..GRID_SLOTS as u8 {
            let place = Place::Grid(i);
            let Some(slot) = self.get(place) else {
                continue;
            };
            self.put_slot(place, None);
            changed.push(place);
            let (added, more) = self.add(items, slot.stack);
            changed.extend(more);
            if added < slot.stack.count {
                rest.push(Stack {
                    count: slot.stack.count - added,
                    ..slot.stack
                });
            }
        }
        self.block = [None; BLOCK_SLOTS];
        self.window = Window::None;
        (changed, rest)
    }

    pub fn block_stacks(&self) -> Vec<Option<Stack>> {
        self.block
            .iter()
            .take(self.window.slots())
            .map(|s| s.map(|s| s.stack))
            .collect()
    }

    pub fn sync_block(&mut self, stacks: &[Option<Stack>]) -> Vec<Place> {
        let mut changed = Vec::new();
        for (i, want) in (0u8..).zip(stacks.iter().take(self.window.slots())) {
            let place = Place::Block(i);
            if self.get(place).map(|s| s.stack) != *want {
                self.put(place, *want);
                changed.push(place);
            }
        }
        changed
    }

    fn note_server(
        &mut self,
        refs: &mut Vec<(SlotRef, Place)>,
        place: Place,
        request: i32,
        tick: u64,
    ) {
        let slot = slot_ref(place, self.window);
        self.note(refs, &slot, place, request, tick);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn begin_craft(
        &mut self,
        items: &ItemTable,
        recipes: &Recipes,
        network_id: u32,
        crafts: u8,
        auto: bool,
        refs: &mut Vec<(SlotRef, Place)>,
        request: i32,
        tick: u64,
    ) -> Result<(), Problem> {
        if self.craft.is_some() {
            self.finish_craft(items, Some(recipes), refs, request, tick)?;
        }
        if crafts == 0 || crafts > MAX_CRAFTS {
            return Err(Problem::Invalid("craft count out of range"));
        }
        let recipe = recipes
            .get(network_id)
            .ok_or(Problem::Invalid("unknown recipe"))?;
        if recipe.needs_table() && self.window != Window::Table {
            return Err(Problem::Refused("the recipe needs a crafting table"));
        }
        let plan = if auto {
            Plan::Auto(recipe.ingredients())
        } else {
            let range = grid_range(self.window);
            let side = if self.window == Window::Table { 3 } else { 2 };
            let cells: Vec<Option<ItemId>> = range
                .clone()
                .map(|i| self.get(Place::Grid(i)).map(|s| s.stack.item))
                .collect();
            let used = recipes
                .match_grid(recipe, &cells, side)
                .ok_or(Problem::Refused("the grid does not match the recipe"))?;
            let mut plan = Vec::with_capacity(used.len());
            for u in used {
                let index = range.start + u8::try_from(u).unwrap_or(u8::MAX);
                let slot = self
                    .get(Place::Grid(index))
                    .ok_or(Problem::Refused("the grid does not match the recipe"))?;
                if slot.stack.count < crafts {
                    return Err(Problem::Refused("not enough items for the crafts"));
                }
                plan.push((index, slot.stack.item));
            }
            Plan::Grid(plan)
        };
        let outputs = recipe
            .outputs
            .iter()
            .map(|o| {
                Some((
                    Stack { count: 1, ..*o },
                    u32::from(o.count) * u32::from(crafts),
                ))
            })
            .collect();
        self.craft = Some(Craft {
            plan,
            crafts,
            outputs,
            consumed: Vec::new(),
        });
        if recipe.outputs.len() == 1 {
            self.create(items, 0, refs, request, tick)?;
        }
        Ok(())
    }

    pub(super) fn create(
        &mut self,
        items: &ItemTable,
        results_slot: u8,
        refs: &mut Vec<(SlotRef, Place)>,
        request: i32,
        tick: u64,
    ) -> Result<(), Problem> {
        let craft = self
            .craft
            .as_mut()
            .ok_or(Problem::Invalid("create without a craft"))?;
        let (stack, count) = craft
            .outputs
            .get_mut(usize::from(results_slot))
            .ok_or(Problem::Invalid("results slot out of range"))?
            .take()
            .ok_or(Problem::Invalid("result already created"))?;
        if let Some(pool) = self
            .created
            .filter(|p| !p.crafted || !p.stack.comparable(&stack))
        {
            self.created = None;
            if pool.crafted {
                self.give_all(items, pool.stack, pool.count, refs, request, tick)?;
            }
        }
        match self.created.as_mut() {
            Some(pool) => pool.count += count,
            None => {
                self.created = Some(Pool {
                    stack,
                    count,
                    net_id: self.fresh_id(),
                    crafted: true,
                });
            }
        }
        Ok(())
    }

    pub(super) fn create_creative(&mut self, stack: Stack) {
        self.created = Some(Pool {
            stack,
            count: u32::from(stack.count),
            net_id: self.fresh_id(),
            crafted: false,
        });
    }

    pub(super) fn take_created(
        &mut self,
        items: &ItemTable,
        count: u8,
        destination: &SlotRef,
        tick: u64,
    ) -> Result<[Place; 2], Problem> {
        let mut pool = self
            .created
            .ok_or(Problem::Refused("nothing was created"))?;
        if count == 0 || u32::from(count) > pool.count {
            return Err(Problem::Refused("take exceeds the created items"));
        }
        let to = self.verify(destination, tick)?;
        let moved = Stack {
            count,
            ..pool.stack
        };
        self.accepts(items, to, &moved)?;
        let max = items.max_stack(moved.item);
        let target = match self.get(to) {
            None => moved,
            Some(dst) if dst.stack.comparable(&moved) => Stack {
                count: dst
                    .stack
                    .count
                    .checked_add(count)
                    .ok_or(Problem::Invalid("transfer exceeds the stack size"))?,
                ..dst.stack
            },
            Some(_) => return Err(Problem::Invalid("transfer onto a different item")),
        };
        if target.count > max {
            return Err(Problem::Invalid("transfer exceeds the stack size"));
        }
        self.put(to, Some(target));
        pool.count -= u32::from(count);
        self.created = (pool.count > 0).then_some(pool);
        Ok([Place::Created, to])
    }

    pub(super) fn drop_created(
        &mut self,
        items: &ItemTable,
        count: u8,
    ) -> Result<(Place, Stack), Problem> {
        let mut pool = self
            .created
            .ok_or(Problem::Refused("nothing was created"))?;
        if count == 0 || u32::from(count) > pool.count || count > items.max_stack(pool.stack.item) {
            return Err(Problem::Refused("drop exceeds the created items"));
        }
        pool.count -= u32::from(count);
        self.created = (pool.count > 0).then_some(pool);
        Ok((
            Place::Created,
            Stack {
                count,
                ..pool.stack
            },
        ))
    }

    pub(super) fn consume(
        &mut self,
        count: u8,
        source: &SlotRef,
        tick: u64,
    ) -> Result<Place, Problem> {
        let place = self.verify(source, tick)?;
        let craft = self
            .craft
            .as_ref()
            .ok_or(Problem::Invalid("consume without a craft"))?;
        let allowed = match (&craft.plan, place) {
            (Plan::Grid(cells), Place::Grid(i)) => cells.iter().any(|(c, _)| *c == i),
            (Plan::Auto(_), Place::Grid(_) | Place::Main(_)) => true,
            _ => false,
        };
        if !allowed {
            return Err(Problem::Invalid("consume outside the recipe"));
        }
        let limit = match &craft.plan {
            Plan::Grid(_) => u32::from(craft.crafts),
            Plan::Auto(list) => {
                u32::try_from(list.len()).unwrap_or(u32::MAX) * u32::from(craft.crafts)
            }
        };
        let already: u32 = craft
            .consumed
            .iter()
            .filter(|(p, _, _)| matches!(craft.plan, Plan::Auto(_)) || *p == place)
            .map(|(_, _, n)| *n)
            .sum();
        let slot = self
            .get(place)
            .ok_or(Problem::Refused("consume from an empty slot"))?;
        if count == 0 || count > slot.stack.count {
            return Err(Problem::Refused("consume exceeds the stack"));
        }
        if already + u32::from(count) > limit {
            return Err(Problem::Refused("consume exceeds the recipe"));
        }
        self.put(
            place,
            Some(Stack {
                count: slot.stack.count - count,
                ..slot.stack
            }),
        );
        if let Some(craft) = self.craft.as_mut() {
            craft
                .consumed
                .push((place, slot.stack.item, u32::from(count)));
        }
        Ok(place)
    }

    fn take_units(
        &mut self,
        item: ItemId,
        mut amount: u32,
        refs: &mut Vec<(SlotRef, Place)>,
        request: i32,
        tick: u64,
    ) -> Result<(), Problem> {
        let places: Vec<Place> = grid_range(self.window)
            .map(Place::Grid)
            .chain((0..MAIN_SLOTS as u8).map(Place::Main))
            .collect();
        for place in places {
            if amount == 0 {
                break;
            }
            let Some(slot) = self.get(place).filter(|s| s.stack.item == item) else {
                continue;
            };
            let n = u8::try_from(amount.min(u32::from(slot.stack.count))).unwrap_or(0);
            self.take(place, n)
                .ok_or(Problem::Refused("the inventory changed during the craft"))?;
            amount -= u32::from(n);
            self.note_server(refs, place, request, tick);
        }
        if amount == 0 {
            Ok(())
        } else {
            Err(Problem::Refused("missing ingredients"))
        }
    }

    fn give_all(
        &mut self,
        items: &ItemTable,
        template: Stack,
        mut count: u32,
        refs: &mut Vec<(SlotRef, Place)>,
        request: i32,
        tick: u64,
    ) -> Result<(), Problem> {
        let max = u32::from(items.max_stack(template.item).max(1));
        while count > 0 {
            let chunk = u8::try_from(count.min(max)).unwrap_or(u8::MAX);
            let (added, changed) = self.add(
                items,
                Stack {
                    count: chunk,
                    ..template
                },
            );
            for place in changed {
                self.note_server(refs, place, request, tick);
            }
            if added < chunk {
                return Err(Problem::Refused("no room for the crafted items"));
            }
            count -= u32::from(chunk);
        }
        Ok(())
    }

    pub(super) fn finish_craft(
        &mut self,
        items: &ItemTable,
        recipes: Option<&Recipes>,
        refs: &mut Vec<(SlotRef, Place)>,
        request: i32,
        tick: u64,
    ) -> Result<(), Problem> {
        let Some(craft) = self.craft.take() else {
            return Ok(());
        };
        let recipes = recipes.ok_or(Problem::Refused("crafting is not available"))?;
        let crafts = u32::from(craft.crafts);
        match &craft.plan {
            Plan::Grid(cells) if craft.consumed.is_empty() => {
                for (i, _) in cells {
                    let place = Place::Grid(*i);
                    self.take(place, craft.crafts)
                        .ok_or(Problem::Refused("the grid changed during the craft"))?;
                    self.note_server(refs, place, request, tick);
                }
            }
            Plan::Grid(cells) => {
                for (i, item) in cells {
                    let place = Place::Grid(*i);
                    let mut total = 0;
                    for (p, consumed, n) in &craft.consumed {
                        if *p == place {
                            if consumed != item {
                                return Err(Problem::Refused("consumed items do not match"));
                            }
                            total += n;
                        }
                    }
                    if total != crafts {
                        return Err(Problem::Refused("consumed items do not match"));
                    }
                }
            }
            Plan::Auto(list) => {
                let needs = group(list.iter().map(|i| (*i, crafts)));
                let supply = if craft.consumed.is_empty() {
                    let range = grid_range(self.window).map(Place::Grid);
                    group(
                        range
                            .chain((0..MAIN_SLOTS as u8).map(Place::Main))
                            .filter_map(|p| self.get(p))
                            .map(|s| (s.stack.item, u32::from(s.stack.count))),
                    )
                } else {
                    group(craft.consumed.iter().map(|(_, item, n)| (*item, *n)))
                };
                if supply.len() > MAX_SUPPLIES {
                    return Err(Problem::Refused("missing ingredients"));
                }
                let used = Flow::new(recipes, &needs, &supply)
                    .solve()
                    .ok_or(Problem::Refused("missing ingredients"))?;
                if craft.consumed.is_empty() {
                    for ((item, _), amount) in supply.iter().zip(used) {
                        if amount > 0 {
                            self.take_units(*item, amount, refs, request, tick)?;
                        }
                    }
                } else if used.iter().zip(&supply).any(|(u, (_, n))| u != n) {
                    return Err(Problem::Refused("consumed items do not match"));
                }
            }
        }
        for (stack, count) in craft.outputs.into_iter().flatten() {
            self.give_all(items, stack, count, refs, request, tick)?;
        }
        if let Some(pool) = self.created.take() {
            self.give_all(items, pool.stack, pool.count, refs, request, tick)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::{Books, Context, Outcome};
    use crate::recipes::testkit::{find, id, recipes, table};
    use crate::recipes::{Recipe, Shape};
    use lesslands_proto::packets::stack_request::{StackAction, StackRequest, status};
    use proptest::prelude::*;
    use std::collections::{BTreeMap, HashSet};

    const CTX: Context = Context {
        creative: false,
        tick: 10,
        drop_room: 4,
    };

    fn at(container_id: u8, slot: u8, stack_network_id: i32) -> SlotRef {
        SlotRef {
            container: FullContainerName::of(container_id),
            slot,
            stack_network_id,
        }
    }

    fn grid(inv: &Inventory, i: u8) -> SlotRef {
        let net = inv.get(Place::Grid(i)).map_or(0, |s| s.net_id);
        at(container::CRAFTING_INPUT, GRID_FIRST_SLOT + i, net)
    }

    fn main_slot(inv: &Inventory, i: u8) -> SlotRef {
        let net = inv.get(Place::Main(i)).map_or(0, |s| s.net_id);
        at(container::INVENTORY, i, net)
    }

    fn created(request: i32) -> SlotRef {
        at(container::CREATED_OUTPUT, CREATED_SLOT, request)
    }

    fn run(inv: &mut Inventory, request: i32, actions: Vec<StackAction>) -> Outcome {
        inv.handle_with(
            table(),
            &StackRequest {
                request_id: request,
                actions,
                filter_strings: Vec::new(),
                filter_cause: 0,
            },
            CTX,
            Books {
                creative: None,
                recipes: Some(recipes()),
            },
        )
    }

    fn counts(inv: &Inventory) -> BTreeMap<ItemId, u64> {
        let mut out = BTreeMap::new();
        for place in Inventory::places() {
            if let Some(s) = inv.get(place) {
                *out.entry(s.stack.item).or_insert(0) += u64::from(s.stack.count);
            }
        }
        out
    }

    fn sound(inv: &Inventory) -> bool {
        let mut ids = HashSet::new();
        Inventory::places()
            .chain(Inventory::block_places())
            .all(|p| match inv.get(p) {
                None => true,
                Some(s) => {
                    s.stack.count >= 1
                        && s.stack.count <= table().max_stack(s.stack.item)
                        && s.net_id > 0
                        && ids.insert(s.net_id)
                }
            })
            && inv.created.is_none()
            && inv.craft.is_none()
    }

    #[test]
    fn planks_from_a_log_in_the_small_grid() {
        let mut inv = Inventory::new();
        inv.set(Place::Grid(0), Some(Stack::new(id("oak_log"), 3)));
        let recipe = find("oak_planks", 4);
        let acts0 = vec![
            StackAction::CraftRecipe {
                recipe_network_id: recipe.network_id,
                crafts: 2,
            },
            StackAction::CraftResultsDeprecated {
                results: Vec::new(),
                times: 2,
            },
            StackAction::Consume {
                count: 2,
                source: grid(&inv, 0),
            },
            StackAction::Place {
                count: 8,
                source: created(-3),
                destination: main_slot(&inv, 9),
            },
        ];
        let out = run(&mut inv, -3, acts0);
        assert_eq!(out.problem, None);
        assert_eq!(out.response.status, status::OK);
        assert_eq!(inv.get(Place::Grid(0)).map(|s| s.stack.count), Some(1));
        assert_eq!(
            inv.get(Place::Main(9)).map(|s| s.stack),
            Some(Stack::new(id("oak_planks"), 8))
        );
        assert!(sound(&inv));
        let containers = out.response.containers.unwrap_or_default();
        assert!(
            containers
                .iter()
                .any(|c| c.container.container_id == container::CRAFTING_INPUT)
        );
    }

    #[test]
    fn the_server_consumes_when_the_client_does_not_and_returns_leftovers() {
        let mut inv = Inventory::new();
        inv.set(Place::Grid(1), Some(Stack::new(id("oak_planks"), 64)));
        inv.set(Place::Grid(3), Some(Stack::new(id("oak_planks"), 64)));
        let recipe = find("stick", 4);
        let out = run(
            &mut inv,
            -9,
            vec![StackAction::CraftRecipe {
                recipe_network_id: recipe.network_id,
                crafts: 64,
            }],
        );
        assert_eq!(out.problem, None);
        assert_eq!(inv.get(Place::Grid(1)), None);
        assert_eq!(inv.get(Place::Grid(3)), None);
        assert_eq!(counts(&inv).get(&id("stick")), Some(&256));
        assert!(sound(&inv));
    }

    #[test]
    fn a_pickaxe_needs_the_table_and_the_right_shape() {
        let mut inv = Inventory::new();
        let pick = find("wooden_pickaxe", 1);
        for (i, name) in [
            (4, "oak_planks"),
            (5, "oak_planks"),
            (6, "oak_planks"),
            (8, "stick"),
            (11, "stick"),
        ] {
            inv.set(Place::Grid(i), Some(Stack::new(id(name), 1)));
        }
        let craft = |inv: &mut Inventory| {
            run(
                inv,
                -1,
                vec![StackAction::CraftRecipe {
                    recipe_network_id: pick.network_id,
                    crafts: 1,
                }],
            )
        };
        let before = inv.clone();
        assert_eq!(
            craft(&mut inv).problem,
            Some(Problem::Refused("the recipe needs a crafting table"))
        );
        assert_eq!(inv, before);
        inv.open_window(Window::Table);
        let out = craft(&mut inv);
        assert_eq!(out.problem, None);
        assert_eq!(counts(&inv), BTreeMap::from([(id("wooden_pickaxe"), 1)]));
        inv.set(Place::Grid(4), Some(Stack::new(id("oak_planks"), 1)));
        let before = inv.clone();
        assert!(craft(&mut inv).problem.is_some());
        assert_eq!(inv, before);
    }

    #[test]
    fn hostile_craft_actions_are_refused_without_effect() {
        let mut inv = Inventory::new();
        inv.set(Place::Grid(0), Some(Stack::new(id("oak_log"), 2)));
        inv.set(Place::Main(0), Some(Stack::new(id("dirt"), 5)));
        let planks = find("oak_planks", 4).network_id;
        let before = inv.clone();
        let cases: Vec<(Vec<StackAction>, bool)> = vec![
            (
                vec![StackAction::CraftRecipe {
                    recipe_network_id: 0,
                    crafts: 1,
                }],
                true,
            ),
            (
                vec![StackAction::CraftRecipe {
                    recipe_network_id: planks,
                    crafts: 0,
                }],
                true,
            ),
            (
                vec![StackAction::CraftRecipe {
                    recipe_network_id: planks,
                    crafts: 65,
                }],
                true,
            ),
            (
                vec![StackAction::CraftRecipe {
                    recipe_network_id: planks,
                    crafts: 3,
                }],
                false,
            ),
            (
                vec![StackAction::Consume {
                    count: 1,
                    source: grid(&inv, 0),
                }],
                true,
            ),
            (vec![StackAction::Create { results_slot: 0 }], true),
            (
                vec![
                    StackAction::CraftRecipe {
                        recipe_network_id: planks,
                        crafts: 1,
                    },
                    StackAction::Create { results_slot: 0 },
                ],
                true,
            ),
            (
                vec![
                    StackAction::CraftRecipe {
                        recipe_network_id: planks,
                        crafts: 1,
                    },
                    StackAction::Consume {
                        count: 1,
                        source: main_slot(&inv, 0),
                    },
                ],
                true,
            ),
            (
                vec![
                    StackAction::CraftRecipe {
                        recipe_network_id: planks,
                        crafts: 1,
                    },
                    StackAction::Consume {
                        count: 2,
                        source: grid(&inv, 0),
                    },
                ],
                false,
            ),
            (
                vec![
                    StackAction::CraftRecipe {
                        recipe_network_id: planks,
                        crafts: 1,
                    },
                    StackAction::Place {
                        count: 5,
                        source: created(-1),
                        destination: main_slot(&inv, 3),
                    },
                ],
                false,
            ),
            (
                vec![
                    StackAction::CraftRecipe {
                        recipe_network_id: planks,
                        crafts: 1,
                    },
                    StackAction::Place {
                        count: 4,
                        source: created(-1),
                        destination: main_slot(&inv, 0),
                    },
                ],
                true,
            ),
            (
                vec![
                    StackAction::CraftRecipe {
                        recipe_network_id: planks,
                        crafts: 1,
                    },
                    StackAction::Swap {
                        source: created(-1),
                        destination: main_slot(&inv, 3),
                    },
                ],
                true,
            ),
            (
                vec![StackAction::Place {
                    count: 1,
                    source: main_slot(&inv, 0),
                    destination: created(0),
                }],
                true,
            ),
        ];
        for (actions, invalid) in cases {
            let out = run(&mut inv, -1, actions.clone());
            assert_eq!(
                out.problem.map(Problem::is_invalid),
                Some(invalid),
                "{actions:?}"
            );
            assert_eq!(out.response.status, status::ERROR);
            assert_eq!(inv, before, "{actions:?}");
        }
    }

    #[test]
    fn the_recipe_book_crafts_from_the_whole_inventory() {
        let mut inv = Inventory::new();
        inv.set(Place::Main(2), Some(Stack::new(id("oak_planks"), 3)));
        inv.set(Place::Main(20), Some(Stack::new(id("birch_planks"), 2)));
        inv.set(Place::Main(5), Some(Stack::new(id("cobblestone"), 9)));
        let table_recipe = find("crafting_table", 1).network_id;
        let auto = |crafts| StackAction::AutoCraftRecipe {
            recipe_network_id: table_recipe,
            crafts,
            ingredients: Vec::new(),
        };
        let before = inv.clone();
        assert_eq!(
            run(&mut inv, -2, vec![auto(2)]).problem,
            Some(Problem::Refused("missing ingredients"))
        );
        assert_eq!(inv, before);
        let out = run(&mut inv, -2, vec![auto(1)]);
        assert_eq!(out.problem, None);
        let c = counts(&inv);
        assert_eq!(c.get(&id("crafting_table")), Some(&1));
        assert_eq!(
            c.get(&id("oak_planks")).copied().unwrap_or(0)
                + c.get(&id("birch_planks")).copied().unwrap_or(0),
            1
        );
        assert_eq!(c.get(&id("cobblestone")), Some(&9));
        assert!(sound(&inv));
    }

    #[test]
    fn auto_craft_consumes_must_cover_the_recipe_exactly() {
        let mut inv = Inventory::new();
        inv.set(Place::Main(0), Some(Stack::new(id("oak_planks"), 4)));
        inv.set(Place::Main(1), Some(Stack::new(id("dirt"), 4)));
        let recipe = find("crafting_table", 1).network_id;
        let auto = StackAction::AutoCraftRecipe {
            recipe_network_id: recipe,
            crafts: 1,
            ingredients: Vec::new(),
        };
        let consume = |slot: u8, count: u8, inv: &Inventory| StackAction::Consume {
            count,
            source: main_slot(inv, slot),
        };
        let before = inv.clone();
        let acts1 = vec![auto.clone(), consume(0, 3, &inv), consume(1, 1, &inv)];
        let wrong = run(&mut inv, -4, acts1);
        assert!(wrong.problem.is_some());
        assert_eq!(inv, before);
        let acts2 = vec![auto.clone(), consume(0, 3, &inv)];
        let short = run(&mut inv, -4, acts2);
        assert!(short.problem.is_some());
        let ok = run(&mut inv, -4, vec![auto, consume(0, 4, &before)]);
        assert_eq!(ok.problem, None);
        assert_eq!(
            counts(&inv),
            BTreeMap::from([(id("crafting_table"), 1), (id("dirt"), 4)])
        );
    }

    #[test]
    fn a_cake_returns_its_buckets() {
        let mut inv = Inventory::new();
        inv.open_window(Window::Table);
        for (i, name) in [
            (4, "milk_bucket"),
            (5, "milk_bucket"),
            (6, "milk_bucket"),
            (7, "sugar"),
            (8, "egg"),
            (9, "sugar"),
            (10, "wheat"),
            (11, "wheat"),
            (12, "wheat"),
        ] {
            inv.set(Place::Grid(i), Some(Stack::new(id(name), 1)));
        }
        let cake = find("cake", 1).network_id;
        let acts3 = vec![
            StackAction::CraftRecipe {
                recipe_network_id: cake,
                crafts: 1,
            },
            StackAction::Create { results_slot: 0 },
            StackAction::Place {
                count: 1,
                source: created(-6),
                destination: main_slot(&inv, 0),
            },
        ];
        let out = run(&mut inv, -6, acts3);
        assert_eq!(out.problem, None);
        assert_eq!(
            counts(&inv),
            BTreeMap::from([(id("cake"), 1), (id("bucket"), 3)])
        );
    }

    #[test]
    fn closing_returns_the_grid_and_furnace_slots_take_only_fuel() {
        let mut inv = Inventory::new();
        inv.set(Place::Grid(2), Some(Stack::new(id("stick"), 5)));
        let (changed, rest) = inv.close_window(table());
        assert!(changed.contains(&Place::Grid(2)));
        assert!(rest.is_empty());
        assert_eq!(counts(&inv), BTreeMap::from([(id("stick"), 5)]));
        inv.open_window(Window::Smelter(Smelter::Furnace));
        inv.set(Place::Main(0), Some(Stack::new(id("dirt"), 3)));
        let place = |inv: &Inventory, container_id, slot| StackAction::Place {
            count: 1,
            source: main_slot(inv, 0),
            destination: at(container_id, slot, 0),
        };
        let acts4 = vec![place(&inv, furnace_container::FUEL, 1)];
        let refused = run(&mut inv, -1, acts4);
        assert_eq!(refused.problem, Some(Problem::Refused("not a fuel")));
        let acts5 = vec![place(&inv, furnace_container::RESULT, 2)];
        let refused = run(&mut inv, -1, acts5);
        assert!(refused.problem.is_some());
        let acts6 = vec![place(&inv, furnace_container::INGREDIENT, 0)];
        let ok = run(&mut inv, -1, acts6);
        assert_eq!(ok.problem, None);
        assert_eq!(inv.block_stacks()[0], Some(Stack::new(id("dirt"), 1)));
        let changed = inv.sync_block(&[None, Some(Stack::new(id("coal"), 2)), None]);
        assert_eq!(changed, vec![Place::Block(0), Place::Block(1)]);
        assert!(sound(&inv));
    }

    const NAMES: [&str; 8] = [
        "oak_log",
        "oak_planks",
        "birch_planks",
        "stick",
        "cobblestone",
        "coal",
        "iron_ingot",
        "wheat",
    ];
    const OUTPUTS: [(&str, u8); 8] = [
        ("oak_planks", 4),
        ("stick", 4),
        ("crafting_table", 1),
        ("wooden_pickaxe", 1),
        ("torch", 4),
        ("furnace", 1),
        ("iron_pickaxe", 1),
        ("bread", 1),
    ];

    #[derive(Debug, Clone)]
    enum Op {
        Craft {
            recipe: usize,
            raw: Option<u32>,
            crafts: u8,
            auto: bool,
        },
        Consume {
            slot: u8,
            count: u8,
            stale: bool,
        },
        Take {
            count: u8,
            to: u8,
        },
        Move {
            from: u8,
            to: u8,
            count: u8,
        },
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            (
                0usize..8,
                prop::option::of(any::<u32>()),
                0u8..70,
                any::<bool>()
            )
                .prop_map(|(recipe, raw, crafts, auto)| Op::Craft {
                    recipe,
                    raw,
                    crafts,
                    auto
                }),
            (0u8..49, 0u8..70, any::<bool>()).prop_map(|(slot, count, stale)| Op::Consume {
                slot,
                count,
                stale
            }),
            (0u8..80, 0u8..36).prop_map(|(count, to)| Op::Take { count, to }),
            (0u8..49, 0u8..49, 0u8..70).prop_map(|(from, to, count)| Op::Move { from, to, count }),
        ]
    }

    fn place_ref(inv: &Inventory, n: u8, stale: bool) -> SlotRef {
        let base = if n < 36 {
            main_slot(inv, n)
        } else {
            grid(inv, n - 36)
        };
        if stale {
            SlotRef {
                stack_network_id: base.stack_network_id + 1,
                ..base
            }
        } else {
            base
        }
    }

    fn action(inv: &Inventory, op: &Op, request: i32) -> StackAction {
        match op {
            Op::Craft {
                recipe,
                raw,
                crafts,
                auto,
            } => {
                let (name, count) = OUTPUTS[*recipe];
                let recipe_network_id = raw.unwrap_or_else(|| find(name, count).network_id);
                if *auto {
                    StackAction::AutoCraftRecipe {
                        recipe_network_id,
                        crafts: *crafts,
                        ingredients: Vec::new(),
                    }
                } else {
                    StackAction::CraftRecipe {
                        recipe_network_id,
                        crafts: *crafts,
                    }
                }
            }
            Op::Consume { slot, count, stale } => StackAction::Consume {
                count: *count,
                source: place_ref(inv, *slot, *stale),
            },
            Op::Take { count, to } => StackAction::Place {
                count: *count,
                source: created(request),
                destination: main_slot(inv, *to),
            },
            Op::Move { from, to, count } => StackAction::Place {
                count: *count,
                source: place_ref(inv, *from, false),
                destination: place_ref(inv, *to, false),
            },
        }
    }

    #[derive(Debug, Clone, Copy)]
    enum Mode {
        Server,
        Exact,
        OffByOne,
        TakeSome(u8),
    }

    fn mode() -> impl Strategy<Value = Mode> {
        prop_oneof![
            Just(Mode::Server),
            Just(Mode::Exact),
            Just(Mode::OffByOne),
            (1u8..=64).prop_map(Mode::TakeSome),
        ]
    }

    fn lay_out(recipe: &Recipe, offset: (u8, u8)) -> Option<Vec<(u8, ItemId)>> {
        let example = |i: Ingredient| recipes().example(i);
        match &recipe.shape {
            Shape::Shaped {
                width,
                height,
                cells,
            } => {
                let ox = offset.0 % (4 - width);
                let oy = offset.1 % (4 - height);
                let mut out = Vec::new();
                for (k, cell) in cells.iter().enumerate() {
                    let Some(ing) = cell else { continue };
                    let k = u8::try_from(k).ok()?;
                    let (x, y) = (k % width + ox, k / width + oy);
                    out.push((SMALL_GRID_SLOTS + y * 3 + x, example(*ing)?));
                }
                Some(out)
            }
            Shape::Shapeless(list) => (SMALL_GRID_SLOTS..)
                .zip(list)
                .map(|(i, ing)| Some((i, example(*ing)?)))
                .collect(),
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn crafting_conserves_items_exactly_per_recipe(
            table_open in any::<bool>(),
            fill in prop::collection::vec((0u8..49, 0usize..8, 1u8..=64), 0..30),
            requests in prop::collection::vec(prop::collection::vec(op(), 1..6), 1..6),
        ) {
            let mut inv = Inventory::new();
            if table_open {
                inv.open_window(Window::Table);
            }
            for (slot, name, count) in fill {
                let place = if slot < 36 { Place::Main(slot) } else { Place::Grid(slot - 36) };
                inv.set(place, Some(Stack::new(id(NAMES[name]), count.min(table().max_stack(id(NAMES[name]))))));
            }
            for (n, ops) in requests.iter().enumerate() {
                let request = -1 - i32::try_from(n).unwrap_or(0);
                let actions: Vec<StackAction> = ops.iter().map(|o| action(&inv, o, request)).collect();
                let before = inv.clone();
                let start = counts(&inv);
                let out = run(&mut inv, request, actions.clone());
                prop_assert!(sound(&inv));
                if out.problem.is_some() {
                    prop_assert_eq!(&inv, &before);
                    continue;
                }
                let end = counts(&inv);
                let crafts: Vec<(&Recipe, u32)> = actions
                    .iter()
                    .filter_map(|a| match a {
                        StackAction::CraftRecipe { recipe_network_id, crafts }
                        | StackAction::AutoCraftRecipe { recipe_network_id, crafts, .. } => {
                            recipes().get(*recipe_network_id).map(|r| (r, u32::from(*crafts)))
                        }
                        _ => None,
                    })
                    .collect();
                let mut gained: BTreeMap<ItemId, i64> = BTreeMap::new();
                for (item, n) in &end {
                    *gained.entry(*item).or_insert(0) += i64::try_from(*n).unwrap_or(0);
                }
                for (item, n) in &start {
                    *gained.entry(*item).or_insert(0) -= i64::try_from(*n).unwrap_or(0);
                }
                let mut expected_out: BTreeMap<ItemId, i64> = BTreeMap::new();
                let mut consumed_units = 0i64;
                for (r, c) in &crafts {
                    for o in &r.outputs {
                        *expected_out.entry(o.item).or_insert(0) += i64::from(o.count) * i64::from(*c);
                    }
                    consumed_units += i64::try_from(r.ingredients().len()).unwrap_or(0) * i64::from(*c);
                }
                let net: i64 = gained.values().sum();
                let produced: i64 = expected_out.values().sum();
                prop_assert_eq!(net, produced - consumed_units);
                for (item, delta) in &gained {
                    let made = expected_out.get(item).copied().unwrap_or(0);
                    if *delta > made {
                        prop_assert!(false, "item {:?} grew by {} but recipes made {}", item, delta, made);
                    }
                    if *delta < made {
                        let lost = made - delta;
                        let usable = crafts.iter().any(|(r, _)| r.ingredients().iter().any(|i| recipes().matches(*i, *item)));
                        prop_assert!(usable, "item {:?} consumed {} without matching an ingredient", item, lost);
                    }
                }
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 768, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn any_book_recipe_crafts_exactly_or_not_at_all(
            pick in any::<prop::sample::Index>(),
            offset in (0u8..3, 0u8..3),
            amounts in prop::collection::vec(1u8..=64, 9),
            crafts in 1u8..=64,
            auto in any::<bool>(),
            mode in mode(),
        ) {
            let all: Vec<&Recipe> = recipes().iter().collect();
            let recipe = all[pick.index(all.len())];
            let Some(cells) = lay_out(recipe, offset) else {
                return Ok(());
            };
            let crafts = if auto { 1 + crafts % 4 } else { crafts };
            let mut inv = Inventory::new();
            inv.open_window(Window::Table);
            let max = |item: ItemId| table().max_stack(item).max(1);
            let mut placed: Vec<(Place, u8)> = Vec::new();
            if auto {
                let needs = group(cells.iter().map(|(_, item)| (*item, u32::from(crafts))));
                let mut slot = 0u8;
                for ((item, need), extra) in needs.iter().zip(&amounts) {
                    let mut left = need + u32::from(extra % 3);
                    while left > 0 {
                        let n = u8::try_from(left.min(u32::from(max(*item)))).unwrap_or(1);
                        inv.set(Place::Main(slot), Some(Stack::new(*item, n)));
                        placed.push((Place::Main(slot), n));
                        slot += 1;
                        left -= u32::from(n);
                    }
                }
            } else {
                for ((i, item), n) in cells.iter().zip(&amounts) {
                    let n = (*n).min(max(*item));
                    inv.set(Place::Grid(*i), Some(Stack::new(*item, n)));
                    placed.push((Place::Grid(*i), n));
                }
            }
            let enough = auto || placed.iter().all(|(_, n)| *n >= crafts);
            let mut actions = vec![if auto {
                StackAction::AutoCraftRecipe { recipe_network_id: recipe.network_id, crafts, ingredients: Vec::new() }
            } else {
                StackAction::CraftRecipe { recipe_network_id: recipe.network_id, crafts }
            }];
            for (j, (place, n)) in placed.iter().enumerate() {
                let source = match place {
                    Place::Grid(i) => grid(&inv, *i),
                    Place::Main(i) => main_slot(&inv, *i),
                    _ => continue,
                };
                let exact = if auto {
                    let item = inv.get(*place).map(|s| s.stack.item);
                    let need: u32 = cells.iter().filter(|(_, it)| Some(*it) == item).map(|_| u32::from(crafts)).sum();
                    let before: u32 = placed[..j].iter().filter(|(p, _)| inv.get(*p).map(|s| s.stack.item) == item).map(|(_, n)| u32::from(*n)).sum();
                    u8::try_from(need.saturating_sub(before).min(u32::from(*n))).unwrap_or(0)
                } else {
                    crafts.min(*n)
                };
                let count = match mode {
                    Mode::OffByOne if j == 0 => if exact > 1 { exact - 1 } else { exact + 1 },
                    _ => exact,
                };
                if matches!(mode, Mode::Exact | Mode::OffByOne) && count > 0 {
                    actions.push(StackAction::Consume { count, source });
                }
            }
            if recipe.outputs.len() > 1 {
                for k in 0..recipe.outputs.len() {
                    actions.push(StackAction::Create { results_slot: u8::try_from(k).unwrap_or(0) });
                }
            }
            if let (Mode::TakeSome(k), Some(first)) = (mode, recipe.outputs.last()) {
                let total = u32::from(first.count) * u32::from(crafts);
                let k = u8::try_from(u32::from(k).min(total).min(u32::from(max(first.item)))).unwrap_or(1);
                actions.push(StackAction::Place { count: k, source: created(-8), destination: main_slot(&inv, 35) });
            }
            let before = inv.clone();
            let start = counts(&inv);
            let out = run(&mut inv, -8, actions);
            prop_assert!(sound(&inv));
            if out.problem.is_some() {
                prop_assert_eq!(&inv, &before);
                let slots: u32 = recipe.outputs.iter().map(|o| (u32::from(o.count) * u32::from(crafts)).div_ceil(u32::from(max(o.item)))).sum();
                let roomy = slots + u32::try_from(placed.len()).unwrap_or(0) <= 30;
                prop_assert!(!(enough && roomy && !matches!(mode, Mode::OffByOne)), "{:?}", out.problem);
                return Ok(());
            }
            prop_assert!(enough);
            prop_assert!(!matches!(mode, Mode::OffByOne) || auto);
            let mut expected: BTreeMap<ItemId, i64> = start.iter().map(|(k, v)| (*k, i64::try_from(*v).unwrap_or(0))).collect();
            for (_, item) in &cells {
                *expected.entry(*item).or_insert(0) -= i64::from(crafts);
            }
            for o in &recipe.outputs {
                *expected.entry(o.item).or_insert(0) += i64::from(o.count) * i64::from(crafts);
            }
            expected.retain(|_, v| *v != 0);
            let end: BTreeMap<ItemId, i64> = counts(&inv).iter().map(|(k, v)| (*k, i64::try_from(*v).unwrap_or(0))).collect();
            prop_assert_eq!(end, expected);
        }
    }
}
