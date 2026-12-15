use std::collections::VecDeque;

use lesslands_proto::packets::inventory::{FullContainerName, container};
use lesslands_proto::packets::stack_request::{
    ContainerInfo, SlotInfo, SlotRef, StackAction, StackRequest, StackResponse, status,
};
use lesslands_world::{ArmorSlot, ItemTable, Stack};

use crate::chest;
use crate::creative::Catalog;
use crate::furnace::{self, Smelter};
use crate::recipes::Recipes;

mod crafting;

pub use crafting::{Craft, MAX_CRAFTS, Pool};

pub const MAIN_SLOTS: usize = 36;
pub const HOTBAR_SLOTS: u8 = 9;
pub const ARMOR_SLOTS: usize = 4;
pub const MAX_HISTORY: usize = 256;
pub const HISTORY_TICKS: u64 = 100;
pub const GRID_SLOTS: usize = 13;
pub const GRID_FIRST_SLOT: u8 = 28;
pub const SMALL_GRID_SLOTS: u8 = 4;
pub const CREATED_SLOT: u8 = 50;
pub const BLOCK_SLOTS: usize = chest::DOUBLE_SLOTS;

const OFFHAND_ITEMS: &[&str] = &[
    "minecraft:shield",
    "minecraft:totem_of_undying",
    "minecraft:arrow",
    "minecraft:filled_map",
    "minecraft:empty_map",
    "minecraft:firework_rocket",
    "minecraft:nautilus_shell",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Slot {
    pub stack: Stack,
    pub net_id: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Place {
    Main(u8),
    Armor(u8),
    Offhand,
    Cursor,
    Grid(u8),
    Created,
    Block(u8),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Books<'a> {
    pub creative: Option<&'a Catalog>,
    pub recipes: Option<&'a Recipes>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Window {
    #[default]
    None,
    Table,
    Smelter(Smelter),
    Chest {
        kind: chest::Kind,
        double: bool,
    },
}

impl Window {
    pub const fn slots(self) -> usize {
        match self {
            Self::None | Self::Table => 0,
            Self::Smelter(_) => furnace::SLOTS,
            Self::Chest { double: false, .. } => chest::SLOTS,
            Self::Chest { double: true, .. } => chest::DOUBLE_SLOTS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Invalid(&'static str),
    Refused(&'static str),
}

impl Problem {
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Invalid(r) | Self::Refused(r) => r,
        }
    }

    pub const fn is_invalid(self) -> bool {
        matches!(self, Self::Invalid(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context {
    pub creative: bool,
    pub tick: u64,
    pub drop_room: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub response: StackResponse,
    pub drops: Vec<Stack>,
    pub problem: Option<Problem>,
    pub changed: Vec<Place>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Recent {
    request: i32,
    tick: u64,
    place: Place,
    net_id: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    main: [Option<Slot>; MAIN_SLOTS],
    armor: [Option<Slot>; ARMOR_SLOTS],
    offhand: Option<Slot>,
    cursor: Option<Slot>,
    held: u8,
    next_id: i32,
    history: VecDeque<Recent>,
    grid: [Option<Slot>; GRID_SLOTS],
    block: [Option<Slot>; BLOCK_SLOTS],
    window: Window,
    created: Option<Pool>,
    craft: Option<Craft>,
}

impl Default for Inventory {
    fn default() -> Self {
        Self::new()
    }
}

fn place_of(slot: &SlotRef, window: Window) -> Result<Place, Problem> {
    let index = slot.slot;
    match slot.container.container_id {
        container::HOTBAR | container::INVENTORY | container::COMBINED_HOTBAR_AND_INVENTORY => {
            if usize::from(index) < MAIN_SLOTS {
                Ok(Place::Main(index))
            } else {
                Err(Problem::Invalid("inventory slot out of range"))
            }
        }
        container::ARMOR => {
            if usize::from(index) < ARMOR_SLOTS {
                Ok(Place::Armor(index))
            } else {
                Err(Problem::Invalid("armor slot out of range"))
            }
        }
        container::OFFHAND => Ok(Place::Offhand),
        container::CURSOR => {
            if index == 0 {
                Ok(Place::Cursor)
            } else {
                Err(Problem::Invalid("cursor slot out of range"))
            }
        }
        container::CRAFTING_INPUT | container::CREATED_OUTPUT => crafting::grid_place(slot, window),
        id => crafting::block_place(id, index, window),
    }
}

impl Inventory {
    pub const fn new() -> Self {
        Self {
            main: [None; MAIN_SLOTS],
            armor: [None; ARMOR_SLOTS],
            offhand: None,
            cursor: None,
            held: 0,
            next_id: 1,
            history: VecDeque::new(),
            grid: [None; GRID_SLOTS],
            block: [None; BLOCK_SLOTS],
            window: Window::None,
            created: None,
            craft: None,
        }
    }

    pub const fn held_slot(&self) -> u8 {
        self.held
    }

    pub fn set_held_slot(&mut self, slot: u8) -> bool {
        if slot < HOTBAR_SLOTS {
            self.held = slot;
            true
        } else {
            false
        }
    }

    pub fn held(&self) -> Option<Slot> {
        self.get(Place::Main(self.held))
    }

    pub fn get(&self, place: Place) -> Option<Slot> {
        match place {
            Place::Main(i) => self.main.get(usize::from(i)).copied().flatten(),
            Place::Armor(i) => self.armor.get(usize::from(i)).copied().flatten(),
            Place::Offhand => self.offhand,
            Place::Cursor => self.cursor,
            Place::Grid(i) => self.grid.get(usize::from(i)).copied().flatten(),
            Place::Block(i) => self.block.get(usize::from(i)).copied().flatten(),
            Place::Created => self.created.map(Pool::slot),
        }
    }

    fn cell(&mut self, place: Place) -> Option<&mut Option<Slot>> {
        match place {
            Place::Main(i) => self.main.get_mut(usize::from(i)),
            Place::Armor(i) => self.armor.get_mut(usize::from(i)),
            Place::Offhand => Some(&mut self.offhand),
            Place::Cursor => Some(&mut self.cursor),
            Place::Grid(i) => self.grid.get_mut(usize::from(i)),
            Place::Block(i) => self.block.get_mut(usize::from(i)),
            Place::Created => None,
        }
    }

    pub fn main(&self) -> &[Option<Slot>; MAIN_SLOTS] {
        &self.main
    }

    pub fn armor(&self) -> &[Option<Slot>; ARMOR_SLOTS] {
        &self.armor
    }

    pub fn offhand(&self) -> Option<Slot> {
        self.offhand
    }

    pub fn cursor(&self) -> Option<Slot> {
        self.cursor
    }

    pub fn places() -> impl Iterator<Item = Place> {
        (0..MAIN_SLOTS as u8)
            .map(Place::Main)
            .chain((0..ARMOR_SLOTS as u8).map(Place::Armor))
            .chain([Place::Offhand, Place::Cursor])
            .chain((0..GRID_SLOTS as u8).map(Place::Grid))
    }

    pub fn block_places() -> impl Iterator<Item = Place> {
        (0..BLOCK_SLOTS as u8).map(Place::Block)
    }

    pub fn total(&self) -> u64 {
        Self::places()
            .filter_map(|p| self.get(p))
            .map(|s| u64::from(s.stack.count))
            .sum()
    }

    fn id_in_use(&self, id: i32) -> bool {
        Self::places()
            .chain(Self::block_places())
            .chain([Place::Created])
            .any(|p| self.get(p).is_some_and(|s| s.net_id == id))
    }

    fn fresh_id(&mut self) -> i32 {
        loop {
            let id = self.next_id;
            self.next_id = if self.next_id == i32::MAX {
                1
            } else {
                self.next_id + 1
            };
            if !self.id_in_use(id) {
                return id;
            }
        }
    }

    fn put(&mut self, place: Place, stack: Option<Stack>) {
        let slot = match stack {
            Some(stack) if stack.count > 0 => Some(Slot {
                stack,
                net_id: self.fresh_id(),
            }),
            _ => None,
        };
        if let Some(cell) = self.cell(place) {
            *cell = slot;
        }
    }

    fn put_slot(&mut self, place: Place, slot: Option<Slot>) {
        if let Some(cell) = self.cell(place) {
            *cell = slot;
        }
    }

    pub fn set(&mut self, place: Place, stack: Option<Stack>) {
        self.put(place, stack);
    }

    pub fn clear(&mut self) {
        for place in Self::places() {
            self.put_slot(place, None);
        }
    }

    pub fn add(&mut self, items: &ItemTable, stack: Stack) -> (u8, Vec<Place>) {
        let max = items.max_stack(stack.item);
        let mut left = stack.count;
        let mut changed = Vec::new();
        for i in 0..MAIN_SLOTS as u8 {
            if left == 0 {
                break;
            }
            let place = Place::Main(i);
            if let Some(slot) = self.get(place)
                && slot.stack.comparable(&stack)
                && slot.stack.count < max
            {
                let moved = left.min(max - slot.stack.count);
                left -= moved;
                let mut grown = slot.stack;
                grown.count += moved;
                self.put(place, Some(grown));
                changed.push(place);
            }
        }
        for i in 0..MAIN_SLOTS as u8 {
            if left == 0 {
                break;
            }
            let place = Place::Main(i);
            if self.get(place).is_none() {
                let moved = left.min(max);
                left -= moved;
                self.put(
                    place,
                    Some(Stack {
                        count: moved,
                        ..stack
                    }),
                );
                changed.push(place);
            }
        }
        (stack.count - left, changed)
    }

    pub fn room_for(&self, items: &ItemTable, stack: &Stack) -> u32 {
        let max = u32::from(items.max_stack(stack.item));
        self.main
            .iter()
            .map(|s| match s {
                None => max,
                Some(s) if s.stack.comparable(stack) => {
                    max.saturating_sub(u32::from(s.stack.count))
                }
                Some(_) => 0,
            })
            .sum()
    }

    pub fn wear_held(&mut self, items: &ItemTable) -> Option<Place> {
        let place = Place::Main(self.held);
        let slot = self.get(place)?;
        let tool = items.tool(slot.stack.item)?;
        let damage = slot.stack.damage.saturating_add(tool.wear_per_block);
        if damage >= tool.durability {
            self.put_slot(place, None);
        } else {
            self.put_slot(
                place,
                Some(Slot {
                    stack: Stack {
                        damage,
                        ..slot.stack
                    },
                    net_id: slot.net_id,
                }),
            );
        }
        Some(place)
    }

    pub fn take_held(&mut self, count: u8) -> Option<Stack> {
        self.take(Place::Main(self.held), count)
    }

    pub fn take(&mut self, place: Place, count: u8) -> Option<Stack> {
        let slot = self.get(place)?;
        if count == 0 || count > slot.stack.count {
            return None;
        }
        let rest = slot.stack.count - count;
        self.put(
            place,
            Some(Stack {
                count: rest,
                ..slot.stack
            }),
        );
        Some(Stack {
            count,
            ..slot.stack
        })
    }

    pub fn return_cursor(&mut self, items: &ItemTable) -> (Vec<Place>, Option<Stack>) {
        let Some(slot) = self.cursor else {
            return (Vec::new(), None);
        };
        let (added, mut changed) = self.add(items, slot.stack);
        let rest = slot.stack.count - added;
        if rest == 0 {
            self.put_slot(Place::Cursor, None);
            changed.push(Place::Cursor);
            return (changed, None);
        }
        if added > 0 {
            self.put(
                Place::Cursor,
                Some(Stack {
                    count: rest,
                    ..slot.stack
                }),
            );
            changed.push(Place::Cursor);
        }
        (
            changed,
            Some(Stack {
                count: rest,
                ..slot.stack
            }),
        )
    }

    fn resolve_id(&self, slot: &SlotRef, place: Place) -> Result<i32, Problem> {
        if slot.stack_network_id >= 0 {
            return Ok(slot.stack_network_id);
        }
        self.history
            .iter()
            .rev()
            .find(|r| r.request == slot.stack_network_id && r.place == place)
            .map(|r| r.net_id)
            .ok_or(Problem::Refused("unknown request reference"))
    }

    fn acknowledge(&mut self, slot: &SlotRef, place: Place, tick: u64) {
        self.history.retain(|r| {
            !(slot.stack_network_id >= 0 && r.place == place)
                && tick.saturating_sub(r.tick) <= HISTORY_TICKS
        });
    }

    fn verify(&mut self, slot: &SlotRef, tick: u64) -> Result<Place, Problem> {
        let place = place_of(slot, self.window)?;
        if place == Place::Created {
            return Err(Problem::Invalid("the created output is not a slot"));
        }
        self.acknowledge(slot, place, tick);
        if self.history.len() > MAX_HISTORY {
            return Err(Problem::Invalid("too many unacknowledged changes"));
        }
        let expected = self.resolve_id(slot, place)?;
        let actual = self.get(place).map_or(0, |s| s.net_id);
        if expected != actual {
            return Err(Problem::Refused("stack id out of sync"));
        }
        Ok(place)
    }

    pub fn accepts(&self, items: &ItemTable, place: Place, stack: &Stack) -> Result<(), Problem> {
        let def = items
            .get(stack.item)
            .ok_or(Problem::Invalid("unknown item"))?;
        match place {
            Place::Armor(i) => {
                if def.armor.map(ArmorSlot::index) == Some(usize::from(i)) {
                    Ok(())
                } else {
                    Err(Problem::Invalid("item does not fit this armor slot"))
                }
            }
            Place::Offhand => {
                if OFFHAND_ITEMS.contains(&&*def.name) {
                    Ok(())
                } else {
                    Err(Problem::Refused("item not allowed in the offhand"))
                }
            }
            Place::Main(_) | Place::Cursor | Place::Grid(_) => Ok(()),
            Place::Block(i) => crafting::block_accepts(self.window, i, &def.name),
            Place::Created => Err(Problem::Invalid("the created output takes no items")),
        }
    }

    fn transfer(
        &mut self,
        items: &ItemTable,
        count: u8,
        source: &SlotRef,
        destination: &SlotRef,
        tick: u64,
    ) -> Result<[Place; 2], Problem> {
        let from = self.verify(source, tick)?;
        let to = self.verify(destination, tick)?;
        if from == to {
            return Err(Problem::Invalid("transfer to the same slot"));
        }
        let src = self
            .get(from)
            .ok_or(Problem::Invalid("transfer from an empty slot"))?;
        if count == 0 || count > src.stack.count {
            return Err(Problem::Invalid("transfer count exceeds the stack"));
        }
        let moved = Stack { count, ..src.stack };
        self.accepts(items, to, &moved)?;
        let max = items.max_stack(src.stack.item);
        let target = match self.get(to) {
            None => moved,
            Some(dst) => {
                if !dst.stack.comparable(&src.stack) {
                    return Err(Problem::Invalid("transfer onto a different item"));
                }
                let total = dst.stack.count.checked_add(count);
                match total {
                    Some(total) if total <= max => Stack {
                        count: total,
                        ..dst.stack
                    },
                    _ => return Err(Problem::Invalid("transfer exceeds the stack size")),
                }
            }
        };
        if target.count > max {
            return Err(Problem::Invalid("transfer exceeds the stack size"));
        }
        self.put(
            from,
            Some(Stack {
                count: src.stack.count - count,
                ..src.stack
            }),
        );
        self.put(to, Some(target));
        Ok([from, to])
    }

    fn swap(
        &mut self,
        items: &ItemTable,
        source: &SlotRef,
        destination: &SlotRef,
        tick: u64,
    ) -> Result<[Place; 2], Problem> {
        let a = self.verify(source, tick)?;
        let b = self.verify(destination, tick)?;
        let (sa, sb) = (self.get(a), self.get(b));
        if let Some(s) = sa {
            self.accepts(items, b, &s.stack)?;
        }
        if let Some(s) = sb {
            self.accepts(items, a, &s.stack)?;
        }
        self.put_slot(a, sb);
        self.put_slot(b, sa);
        Ok([a, b])
    }

    fn remove_from(
        &mut self,
        count: u8,
        source: &SlotRef,
        tick: u64,
    ) -> Result<(Place, Stack), Problem> {
        let place = self.verify(source, tick)?;
        let src = self
            .get(place)
            .ok_or(Problem::Invalid("removal from an empty slot"))?;
        if count == 0 || count > src.stack.count {
            return Err(Problem::Invalid("removal count exceeds the stack"));
        }
        self.put(
            place,
            Some(Stack {
                count: src.stack.count - count,
                ..src.stack
            }),
        );
        Ok((place, Stack { count, ..src.stack }))
    }

    fn note(
        &mut self,
        refs: &mut Vec<(SlotRef, Place)>,
        slot: &SlotRef,
        place: Place,
        request: i32,
        tick: u64,
    ) {
        if !refs
            .iter()
            .any(|(s, p)| *p == place && s.container == slot.container && s.slot == slot.slot)
        {
            refs.push((*slot, place));
        }
        if place == Place::Created {
            return;
        }
        let net_id = self.get(place).map_or(0, |s| s.net_id);
        match self
            .history
            .iter_mut()
            .find(|r| r.request == request && r.place == place)
        {
            Some(r) => {
                r.net_id = net_id;
                r.tick = tick;
            }
            None => {
                if self.history.len() < MAX_HISTORY {
                    self.history.push_back(Recent {
                        request,
                        tick,
                        place,
                        net_id,
                    });
                }
            }
        }
    }

    fn apply(
        &mut self,
        items: &ItemTable,
        request: &StackRequest,
        ctx: Context,
        books: Books<'_>,
        refs: &mut Vec<(SlotRef, Place)>,
        drops: &mut Vec<Stack>,
    ) -> Result<(), Problem> {
        for action in &request.actions {
            match action {
                StackAction::Take {
                    count,
                    source,
                    destination,
                }
                | StackAction::Place {
                    count,
                    source,
                    destination,
                } => {
                    let [a, b] = if crafting::is_created(source) {
                        self.take_created(items, *count, destination, ctx.tick)?
                    } else {
                        self.transfer(items, *count, source, destination, ctx.tick)?
                    };
                    self.note(refs, source, a, request.request_id, ctx.tick);
                    self.note(refs, destination, b, request.request_id, ctx.tick);
                }
                StackAction::Swap {
                    source,
                    destination,
                } => {
                    let [a, b] = self.swap(items, source, destination, ctx.tick)?;
                    self.note(refs, source, a, request.request_id, ctx.tick);
                    self.note(refs, destination, b, request.request_id, ctx.tick);
                }
                StackAction::Drop { count, source, .. } => {
                    if drops.len() >= usize::from(ctx.drop_room) {
                        return Err(Problem::Refused("no room to drop"));
                    }
                    let (place, stack) = if crafting::is_created(source) {
                        self.drop_created(items, *count)?
                    } else {
                        self.remove_from(*count, source, ctx.tick)?
                    };
                    drops.push(stack);
                    self.note(refs, source, place, request.request_id, ctx.tick);
                }
                StackAction::Destroy { count, source } => {
                    if !ctx.creative {
                        return Err(Problem::Invalid("destroy outside creative"));
                    }
                    let (place, _) = if crafting::is_created(source) {
                        self.drop_created(items, *count)?
                    } else {
                        self.remove_from(*count, source, ctx.tick)?
                    };
                    self.note(refs, source, place, request.request_id, ctx.tick);
                }
                StackAction::MineBlock {
                    hotbar_slot,
                    stack_network_id,
                    ..
                } => {
                    let slot = u8::try_from(*hotbar_slot)
                        .ok()
                        .filter(|s| *s < HOTBAR_SLOTS)
                        .ok_or(Problem::Invalid("mine block slot out of range"))?;
                    let source = SlotRef {
                        container: FullContainerName::of(container::INVENTORY),
                        slot,
                        stack_network_id: *stack_network_id,
                    };
                    let place = self.verify(&source, ctx.tick)?;
                    self.note(refs, &source, place, request.request_id, ctx.tick);
                }
                StackAction::CraftRecipe {
                    recipe_network_id,
                    crafts,
                } => {
                    let recipes = books
                        .recipes
                        .ok_or(Problem::Refused("crafting is not available"))?;
                    self.begin_craft(
                        items,
                        recipes,
                        *recipe_network_id,
                        *crafts,
                        false,
                        refs,
                        request.request_id,
                        ctx.tick,
                    )?;
                }
                StackAction::AutoCraftRecipe {
                    recipe_network_id,
                    crafts,
                    ..
                } => {
                    let recipes = books
                        .recipes
                        .ok_or(Problem::Refused("crafting is not available"))?;
                    self.begin_craft(
                        items,
                        recipes,
                        *recipe_network_id,
                        *crafts,
                        true,
                        refs,
                        request.request_id,
                        ctx.tick,
                    )?;
                }
                StackAction::Consume { count, source } => {
                    let place = self.consume(*count, source, ctx.tick)?;
                    self.note(refs, source, place, request.request_id, ctx.tick);
                }
                StackAction::Create { results_slot } => {
                    self.create(items, *results_slot, refs, request.request_id, ctx.tick)?;
                }
                StackAction::CraftResultsDeprecated { .. } => {}
                StackAction::CraftCreative {
                    creative_item_network_id,
                    ..
                } => {
                    let stack = books
                        .creative
                        .filter(|_| ctx.creative)
                        .ok_or(Problem::Invalid("creative item outside creative"))?
                        .stack(items, *creative_item_network_id)
                        .ok_or(Problem::Invalid("unknown creative item"))?;
                    self.finish_craft(items, books.recipes, refs, request.request_id, ctx.tick)?;
                    self.create_creative(stack);
                }
                StackAction::LabTableCombine
                | StackAction::BeaconPayment { .. }
                | StackAction::CraftRecipeOptional { .. }
                | StackAction::CraftGrindstone { .. }
                | StackAction::CraftLoom { .. }
                | StackAction::CraftDiscPress { .. }
                | StackAction::CraftNonImplemented => {
                    return Err(Problem::Refused("action not supported"));
                }
            }
        }
        Ok(())
    }

    pub fn handle(&mut self, items: &ItemTable, request: &StackRequest, ctx: Context) -> Outcome {
        self.handle_with(items, request, ctx, Books::default())
    }

    pub fn handle_with(
        &mut self,
        items: &ItemTable,
        request: &StackRequest,
        ctx: Context,
        books: Books<'_>,
    ) -> Outcome {
        let mut work = self.clone();
        let mut refs = Vec::new();
        let mut drops = Vec::new();
        let applied = work
            .apply(items, request, ctx, books, &mut refs, &mut drops)
            .and_then(|()| {
                work.finish_craft(
                    items,
                    books.recipes,
                    &mut refs,
                    request.request_id,
                    ctx.tick,
                )
            });
        if let Err(problem) = applied {
            return Outcome {
                response: StackResponse {
                    status: status::ERROR,
                    request_id: request.request_id,
                    containers: None,
                },
                drops: Vec::new(),
                problem: Some(problem),
                changed: Vec::new(),
            };
        }
        work.created = None;
        *self = work;
        let mut containers: Vec<ContainerInfo> = Vec::new();
        let mut changed = Vec::new();
        for (slot, place) in &refs {
            let current = self.get(*place);
            let info = SlotInfo {
                slot: slot.slot,
                hotbar_slot: slot.slot,
                count: current.map_or(0, |s| s.stack.count),
                stack_network_id: current.map(|s| s.net_id).filter(|id| *id > 0),
                custom_name: String::new(),
                filtered_custom_name: None,
                durability_correction: current.map_or(0, |s| i32::from(s.stack.damage)),
            };
            match containers
                .iter_mut()
                .find(|c| c.container == slot.container)
            {
                Some(c) => c.slots.push(info),
                None => containers.push(ContainerInfo {
                    container: slot.container,
                    slots: vec![info],
                }),
            }
            if !changed.contains(place) {
                changed.push(*place);
            }
        }
        Outcome {
            response: StackResponse {
                status: status::OK,
                request_id: request.request_id,
                containers: (!containers.is_empty()).then_some(containers),
            },
            drops,
            problem: None,
            changed,
        }
    }

    pub fn legacy_drop(
        &mut self,
        slot: u32,
        count: u16,
        expected_network_id: i16,
        expected_count: u16,
        items: &ItemTable,
        drop_room: u16,
    ) -> Result<(Place, Stack), Problem> {
        let index = u8::try_from(slot)
            .ok()
            .filter(|s| usize::from(*s) < MAIN_SLOTS)
            .ok_or(Problem::Invalid("drop slot out of range"))?;
        let place = Place::Main(index);
        let current = self
            .get(place)
            .ok_or(Problem::Refused("drop from an empty slot"))?;
        let network_id = items.get(current.stack.item).map(|d| d.network_id);
        if network_id != Some(expected_network_id)
            || u16::from(current.stack.count) != expected_count
        {
            return Err(Problem::Refused("dropped item out of sync"));
        }
        let count = u8::try_from(count)
            .ok()
            .filter(|c| *c >= 1 && *c <= current.stack.count)
            .ok_or(Problem::Invalid("drop count exceeds the stack"))?;
        if drop_room == 0 {
            return Err(Problem::Refused("no room to drop"));
        }
        let stack = self
            .take(place, count)
            .ok_or(Problem::Invalid("drop failed"))?;
        Ok((place, stack))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;

    use lesslands_world::{BlockStates, Vanilla};

    static ITEMS: LazyLock<Option<ItemTable>> = LazyLock::new(|| {
        ItemTable::new(&Vanilla::load().ok()?.items, &BlockStates::vanilla().ok()?).ok()
    });

    fn items() -> &'static ItemTable {
        ITEMS.as_ref().unwrap_or_else(|| unreachable!())
    }

    fn stack(name: &str, count: u8) -> Stack {
        Stack::new(
            items().by_name(name).unwrap_or_else(|| unreachable!()),
            count,
        )
    }

    fn at(container_id: u8, slot: u8, id: i32) -> SlotRef {
        SlotRef {
            container: FullContainerName::of(container_id),
            slot,
            stack_network_id: id,
        }
    }

    fn id(inv: &Inventory, place: Place) -> i32 {
        inv.get(place).map_or(0, |s| s.net_id)
    }

    const SURVIVAL: Context = Context {
        creative: false,
        tick: 0,
        drop_room: 4,
    };

    fn request(id: i32, actions: Vec<StackAction>) -> StackRequest {
        StackRequest {
            request_id: id,
            actions,
            filter_strings: Vec::new(),
            filter_cause: 0,
        }
    }

    #[test]
    fn add_fills_existing_stacks_then_empty_slots() {
        let mut inv = Inventory::new();
        inv.set(Place::Main(3), Some(stack("minecraft:dirt", 60)));
        let (added, changed) = inv.add(items(), stack("minecraft:dirt", 10));
        assert_eq!(added, 10);
        assert_eq!(changed, [Place::Main(3), Place::Main(0)]);
        assert_eq!(inv.get(Place::Main(3)).map(|s| s.stack.count), Some(64));
        assert_eq!(inv.get(Place::Main(0)).map(|s| s.stack.count), Some(6));
        let (added, _) = inv.add(items(), stack("minecraft:wooden_pickaxe", 1));
        assert_eq!(added, 1);
        assert_eq!(inv.total(), 71);
    }

    #[test]
    fn take_split_and_place_back() {
        let mut inv = Inventory::new();
        inv.set(Place::Main(0), Some(stack("minecraft:dirt", 10)));
        let first = id(&inv, Place::Main(0));
        let out = inv.handle(
            items(),
            &request(
                -1,
                vec![StackAction::Take {
                    count: 4,
                    source: at(container::HOTBAR, 0, first),
                    destination: at(container::CURSOR, 0, 0),
                }],
            ),
            SURVIVAL,
        );
        assert_eq!(out.problem, None);
        assert_eq!(out.response.status, status::OK);
        assert_eq!(inv.get(Place::Cursor).map(|s| s.stack.count), Some(4));
        assert_eq!(inv.get(Place::Main(0)).map(|s| s.stack.count), Some(6));
        assert_ne!(id(&inv, Place::Main(0)), first);
        let containers = out.response.containers.unwrap_or_default();
        assert_eq!(containers.len(), 2);
        let out = inv.handle(
            items(),
            &request(
                -3,
                vec![StackAction::Place {
                    count: 4,
                    source: at(container::CURSOR, 0, -1),
                    destination: at(container::INVENTORY, 20, 0),
                }],
            ),
            SURVIVAL,
        );
        assert_eq!(out.problem, None);
        assert_eq!(inv.get(Place::Cursor), None);
        assert_eq!(inv.get(Place::Main(20)).map(|s| s.stack.count), Some(4));
        assert_eq!(inv.total(), 10);
    }

    #[test]
    fn invalid_requests_change_nothing() {
        let mut inv = Inventory::new();
        inv.set(Place::Main(0), Some(stack("minecraft:dirt", 10)));
        inv.set(Place::Main(1), Some(stack("minecraft:stone", 64)));
        let dirt = id(&inv, Place::Main(0));
        let stone = id(&inv, Place::Main(1));
        let before = inv.clone();
        let cases = [
            (
                StackAction::Take {
                    count: 11,
                    source: at(container::HOTBAR, 0, dirt),
                    destination: at(container::CURSOR, 0, 0),
                },
                true,
            ),
            (
                StackAction::Take {
                    count: 0,
                    source: at(container::HOTBAR, 0, dirt),
                    destination: at(container::CURSOR, 0, 0),
                },
                true,
            ),
            (
                StackAction::Place {
                    count: 1,
                    source: at(container::HOTBAR, 0, dirt),
                    destination: at(container::HOTBAR, 1, stone),
                },
                true,
            ),
            (
                StackAction::Take {
                    count: 5,
                    source: at(container::HOTBAR, 0, dirt),
                    destination: at(container::HOTBAR, 0, dirt),
                },
                true,
            ),
            (
                StackAction::Take {
                    count: 1,
                    source: at(container::HOTBAR, 0, dirt + 100),
                    destination: at(container::CURSOR, 0, 0),
                },
                false,
            ),
            (
                StackAction::Take {
                    count: 1,
                    source: at(container::HOTBAR, 40, 0),
                    destination: at(container::CURSOR, 0, 0),
                },
                true,
            ),
            (
                StackAction::Swap {
                    source: at(container::HOTBAR, 0, dirt),
                    destination: at(container::ARMOR, 0, 0),
                },
                true,
            ),
            (
                StackAction::Destroy {
                    count: 1,
                    source: at(container::HOTBAR, 0, dirt),
                },
                true,
            ),
            (
                StackAction::Take {
                    count: 1,
                    source: at(container::CRAFTING_INPUT, 32, 0),
                    destination: at(container::CURSOR, 0, 0),
                },
                false,
            ),
            (
                StackAction::CraftRecipe {
                    recipe_network_id: 1,
                    crafts: 1,
                },
                false,
            ),
            (
                StackAction::Take {
                    count: 1,
                    source: at(container::CURSOR, 0, -7),
                    destination: at(container::HOTBAR, 3, 0),
                },
                false,
            ),
        ];
        for (action, invalid) in cases {
            let out = inv.handle(items(), &request(-5, vec![action.clone()]), SURVIVAL);
            assert_eq!(out.response.status, status::ERROR, "{action:?}");
            assert_eq!(out.response.containers, None);
            assert_eq!(
                out.problem.map(Problem::is_invalid),
                Some(invalid),
                "{action:?}"
            );
            assert_eq!(inv, before, "{action:?}");
        }
    }

    #[test]
    fn a_failing_action_rolls_back_the_whole_request() {
        let mut inv = Inventory::new();
        inv.set(Place::Main(0), Some(stack("minecraft:dirt", 10)));
        let dirt = id(&inv, Place::Main(0));
        let before = inv.clone();
        let out = inv.handle(
            items(),
            &request(
                -1,
                vec![
                    StackAction::Take {
                        count: 5,
                        source: at(container::HOTBAR, 0, dirt),
                        destination: at(container::CURSOR, 0, 0),
                    },
                    StackAction::Drop {
                        count: 9,
                        source: at(container::CURSOR, 0, -1),
                        randomly: false,
                    },
                ],
            ),
            SURVIVAL,
        );
        assert!(out.problem.is_some_and(Problem::is_invalid));
        assert!(out.drops.is_empty());
        assert_eq!(inv, before);
    }

    #[test]
    fn drops_need_room_and_leave_the_inventory() {
        let mut inv = Inventory::new();
        inv.set(Place::Main(2), Some(stack("minecraft:dirt", 10)));
        let dirt = id(&inv, Place::Main(2));
        let drop = request(
            -1,
            vec![StackAction::Drop {
                count: 3,
                source: at(container::HOTBAR, 2, dirt),
                randomly: false,
            }],
        );
        let none = Context {
            drop_room: 0,
            ..SURVIVAL
        };
        let out = inv.handle(items(), &drop, none);
        assert_eq!(out.problem, Some(Problem::Refused("no room to drop")));
        assert_eq!(inv.total(), 10);
        let out = inv.handle(items(), &drop, SURVIVAL);
        assert_eq!(out.problem, None);
        assert_eq!(out.drops, [stack("minecraft:dirt", 3)]);
        assert_eq!(inv.total(), 7);
    }

    #[test]
    fn armor_and_offhand_only_take_their_items() {
        let mut inv = Inventory::new();
        inv.set(Place::Main(0), Some(stack("minecraft:iron_helmet", 1)));
        inv.set(Place::Main(1), Some(stack("minecraft:shield", 1)));
        let helmet = id(&inv, Place::Main(0));
        let shield = id(&inv, Place::Main(1));
        let out = inv.handle(
            items(),
            &request(
                -1,
                vec![
                    StackAction::Swap {
                        source: at(container::HOTBAR, 0, helmet),
                        destination: at(container::ARMOR, 0, 0),
                    },
                    StackAction::Swap {
                        source: at(container::HOTBAR, 1, shield),
                        destination: at(container::OFFHAND, 1, 0),
                    },
                ],
            ),
            SURVIVAL,
        );
        assert_eq!(out.problem, None);
        assert_eq!(inv.get(Place::Armor(0)).map(|s| s.net_id), Some(helmet));
        assert_eq!(inv.get(Place::Offhand).map(|s| s.net_id), Some(shield));
        inv.set(Place::Main(5), Some(stack("minecraft:dirt", 1)));
        let dirt = id(&inv, Place::Main(5));
        let out = inv.handle(
            items(),
            &request(
                -3,
                vec![StackAction::Swap {
                    source: at(container::HOTBAR, 5, dirt),
                    destination: at(container::OFFHAND, 1, shield),
                }],
            ),
            SURVIVAL,
        );
        assert_eq!(
            out.problem,
            Some(Problem::Refused("item not allowed in the offhand"))
        );
    }

    #[test]
    fn tools_wear_and_break() {
        let mut inv = Inventory::new();
        let mut pick = stack("minecraft:wooden_pickaxe", 1);
        pick.damage = 57;
        inv.set(Place::Main(0), Some(pick));
        let before = id(&inv, Place::Main(0));
        assert_eq!(inv.wear_held(items()), Some(Place::Main(0)));
        assert_eq!(
            inv.get(Place::Main(0)).map(|s| (s.stack.damage, s.net_id)),
            Some((58, before))
        );
        assert_eq!(inv.wear_held(items()), Some(Place::Main(0)));
        assert_eq!(inv.get(Place::Main(0)), None);
        inv.set(Place::Main(0), Some(stack("minecraft:dirt", 5)));
        assert_eq!(inv.wear_held(items()), None);
    }

    #[test]
    fn mine_block_checks_the_held_stack() {
        let mut inv = Inventory::new();
        inv.set(Place::Main(4), Some(stack("minecraft:stone_pickaxe", 1)));
        let pick = id(&inv, Place::Main(4));
        let ok = inv.handle(
            items(),
            &request(
                -1,
                vec![StackAction::MineBlock {
                    hotbar_slot: 4,
                    predicted_durability: 130,
                    stack_network_id: pick,
                }],
            ),
            SURVIVAL,
        );
        assert_eq!(ok.problem, None);
        let bad = inv.handle(
            items(),
            &request(
                -3,
                vec![StackAction::MineBlock {
                    hotbar_slot: 9,
                    predicted_durability: 0,
                    stack_network_id: pick,
                }],
            ),
            SURVIVAL,
        );
        assert!(bad.problem.is_some_and(Problem::is_invalid));
    }

    #[test]
    fn legacy_drop_checks_the_slot() {
        let mut inv = Inventory::new();
        inv.set(Place::Main(0), Some(stack("minecraft:dirt", 10)));
        let net = items()
            .get(stack("minecraft:dirt", 1).item)
            .map_or(0, |d| d.network_id);
        assert_eq!(
            inv.legacy_drop(0, 1, net, 9, items(), 1),
            Err(Problem::Refused("dropped item out of sync"))
        );
        assert_eq!(
            inv.legacy_drop(0, 11, net, 10, items(), 1),
            Err(Problem::Invalid("drop count exceeds the stack"))
        );
        assert_eq!(
            inv.legacy_drop(0, 1, net, 10, items(), 0),
            Err(Problem::Refused("no room to drop"))
        );
        assert_eq!(
            inv.legacy_drop(0, 1, net, 10, items(), 1),
            Ok((Place::Main(0), stack("minecraft:dirt", 1)))
        );
        assert_eq!(inv.total(), 9);
    }

    #[test]
    fn the_cursor_goes_back_on_close() {
        let mut inv = Inventory::new();
        for i in 0..MAIN_SLOTS as u8 {
            inv.set(Place::Main(i), Some(stack("minecraft:stone", 64)));
        }
        inv.set(Place::Cursor, Some(stack("minecraft:dirt", 3)));
        let (changed, rest) = inv.return_cursor(items());
        assert!(changed.is_empty());
        assert_eq!(rest, Some(stack("minecraft:dirt", 3)));
        inv.set(Place::Main(7), None);
        let (changed, rest) = inv.return_cursor(items());
        assert_eq!(rest, None);
        assert_eq!(changed, [Place::Main(7), Place::Cursor]);
    }
}
