use lesslands_entity::item::{DRAG, GRAVITY, GROUND_FRICTION, chunk_of};
use lesslands_entity::{
    Caps, Class, Entities, Handle, ItemEntity, Kind, Refused, Rng, RuntimeId, RuntimeIds, Source,
    Vec3f,
};
use lesslands_proto::packets::common::Vec3;
use lesslands_proto::packets::item::ItemInstance;
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::nbt::{self, Encoding, Tag};
use lesslands_world::{BlockIdMode, BlockStates, ItemTable, Stack};

use crate::movement::aabb::{Aabb, vec3};
use crate::movement::constants::MAX_AXIS_VELOCITY;
use crate::movement::physics::sweep_axes;
use crate::movement::world::BlockQuery;

pub const MERGE_INTERVAL: u32 = 10;
pub const RESTING_MERGE_INTERVAL: u32 = 100;
pub const FRESH_TICKS: u32 = 200;
pub const REACH_GROW: Vec3f = [1.0, 0.5, 1.0];
pub const OVERFLOW_MERGE_DISTANCE: f32 = 4.0;
pub const OVERFLOW_MERGE_TARGETS: usize = 4;
pub const MOVE_EPSILON: f32 = 1e-3;
pub const REST_EPSILON: f32 = 1e-3;
pub const VOID_Y: f32 = -128.0;
pub const WAKE_DISTANCE: f32 = 2.0;
pub const SHIELD: &str = "minecraft:shield";

fn v(a: Vec3f) -> Vec3 {
    vec3(a[0], a[1], a[2])
}

fn bounds(item: &ItemEntity) -> Aabb {
    let (min, max) = item.bounds();
    Aabb::new(v(min), v(max))
}

fn grown(item: &ItemEntity) -> Aabb {
    let (min, max) = item.bounds();
    let [gx, gy, gz] = REACH_GROW;
    Aabb::new(
        vec3(min[0] - gx, min[1] - gy, min[2] - gz),
        vec3(max[0] + gx, max[1] + gy, max[2] + gz),
    )
}

fn finite(a: Vec3f) -> bool {
    a.iter().all(|c| c.is_finite())
}

fn changed(a: Vec3f, b: Vec3f) -> bool {
    a.iter().zip(b).any(|(x, y)| (x - y).abs() > MOVE_EPSILON)
}

fn distance_sq(a: Vec3f, b: Vec3f) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}

fn around(chunk: ChunkPos) -> impl Iterator<Item = ChunkPos> {
    (-1..=1i32).flat_map(move |dx| {
        (-1..=1i32).map(move |dz| ChunkPos::new(chunk.x.wrapping_add(dx), chunk.z.wrapping_add(dz)))
    })
}

pub fn physics<W: BlockQuery + ?Sized>(item: &mut ItemEntity, world: &W) -> Option<()> {
    let mut vel = item.velocity;
    vel[1] = vel[1] * (1.0 - DRAG) - GRAVITY;
    let friction = if item.on_ground {
        (1.0 - DRAG) * GROUND_FRICTION
    } else {
        1.0 - DRAG
    };
    vel[0] *= friction;
    vel[2] *= friction;
    let vel = vel.map(|c| {
        if c.is_finite() {
            c.clamp(-MAX_AXIS_VELOCITY, MAX_AXIS_VELOCITY)
        } else {
            0.0
        }
    });
    let (_, moved) = sweep_axes(world, bounds(item), v(vel))?;
    let moved = [moved.x, moved.y, moved.z];
    let mut next = vel;
    for (axis, slot) in next.iter_mut().enumerate() {
        let (want, got) = (vel[axis], moved[axis]);
        if (want - got).abs() > f32::EPSILON || slot.abs() < REST_EPSILON {
            *slot = 0.0;
        }
    }
    item.on_ground = (vel[1] - moved[1]).abs() > f32::EPSILON && vel[1] < 0.0;
    item.velocity = next;
    for (p, d) in item.position.iter_mut().zip(moved) {
        *p += d;
    }
    Some(())
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StepReport {
    pub moved: Vec<Handle>,
    pub despawned: u32,
    pub merged: u32,
}

#[derive(Debug)]
pub struct Items {
    entities: Entities,
    rng: Rng,
}

impl Items {
    pub fn new(caps: Caps, max: usize, seed: u64) -> Self {
        Self {
            entities: Entities::new(caps, max),
            rng: Rng::new(seed),
        }
    }

    pub const fn entities(&self) -> &Entities {
        &self.entities
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn get(&self, handle: Handle) -> Option<(RuntimeId, &ItemEntity)> {
        let e = self.entities.get(handle)?;
        Some((e.id, e.item()?))
    }

    pub fn in_chunk(&self, chunk: ChunkPos) -> &[Handle] {
        self.entities.in_chunk(chunk, Class::Item)
    }

    pub fn chunks(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.entities.chunks()
    }

    pub fn drop_room(&self, chunk: ChunkPos) -> u16 {
        let gate = self.entities.gate();
        let limit = gate.limit(Class::Item, Source::PlayerDrop);
        let own = limit.saturating_sub(gate.count(chunk, Class::Item));
        let around = u32::from(limit) * u32::from(gate.caps().neighbourhood_factor);
        let near = around.saturating_sub(gate.neighbourhood(chunk, Class::Item));
        let arena = self.free_slots();
        u16::try_from(
            u32::from(own)
                .min(near)
                .min(u32::try_from(arena).unwrap_or(u32::MAX)),
        )
        .unwrap_or(u16::MAX)
    }

    fn free_slots(&self) -> usize {
        self.entities.max().saturating_sub(self.entities.len())
    }

    fn insert(
        &mut self,
        ids: &mut RuntimeIds,
        item: ItemEntity,
        source: Source,
    ) -> Result<Handle, Refused> {
        let chunk = item.chunk();
        self.entities.spawn(ids, chunk, source, Kind::Item(item))
    }

    pub fn spawn_thrown(
        &mut self,
        ids: &mut RuntimeIds,
        stack: Stack,
        feet: Vec3f,
        yaw: f32,
        pitch: f32,
    ) -> Result<Handle, Refused> {
        if stack.count == 0 || !finite(feet) {
            return Err(Refused::Full);
        }
        self.insert(
            ids,
            ItemEntity::thrown(stack, feet, yaw, pitch),
            Source::PlayerDrop,
        )
    }

    pub fn spawn_block_drop(
        &mut self,
        ids: &mut RuntimeIds,
        table: &ItemTable,
        stack: Stack,
        pos: BlockPos,
    ) -> Result<(), Refused> {
        if stack.count == 0 {
            return Ok(());
        }
        let item = ItemEntity::block_drop(stack, pos, &mut self.rng);
        self.spawn_overflowing(ids, table, item)
    }

    pub fn spawn_death_drop(
        &mut self,
        ids: &mut RuntimeIds,
        table: &ItemTable,
        stack: Stack,
        at: Vec3f,
    ) -> Result<(), Refused> {
        if stack.count == 0 {
            return Ok(());
        }
        if !finite(at) {
            return Err(Refused::Full);
        }
        let item = ItemEntity::scattered(stack, at, &mut self.rng);
        self.spawn_overflowing(ids, table, item)
    }

    fn spawn_overflowing(
        &mut self,
        ids: &mut RuntimeIds,
        table: &ItemTable,
        item: ItemEntity,
    ) -> Result<(), Refused> {
        let stack = item.stack;
        match self.insert(ids, item.clone(), Source::BlockDrop) {
            Ok(_) => return Ok(()),
            Err(Refused::ChunkFull | Refused::NeighbourhoodFull) => {}
            Err(e) => return Err(e),
        }
        let mut left = stack;
        for _ in 0..OVERFLOW_MERGE_TARGETS {
            if left.count == 0 {
                return Ok(());
            }
            let Some(target) = self.nearest_open(table, item.position, &left) else {
                break;
            };
            left.count = self.grow(ids, table, target, left.count)?;
        }
        if left.count == 0 {
            return Ok(());
        }
        let chunk = item.chunk();
        let fullest = self.entities.fullest_around(chunk, Class::Item);
        if let Some(old) = self.entities.oldest_in(fullest, Class::Item) {
            self.entities.remove(old);
        }
        self.insert(
            ids,
            ItemEntity {
                stack: left,
                ..item
            },
            Source::BlockDrop,
        )
        .map(|_| ())
    }

    fn nearest_open(&self, table: &ItemTable, at: Vec3f, stack: &Stack) -> Option<Handle> {
        let max = table.max_stack(stack.item);
        let limit = OVERFLOW_MERGE_DISTANCE * OVERFLOW_MERGE_DISTANCE;
        let mut best: Option<(f32, Handle)> = None;
        for chunk in around(chunk_of(at)) {
            for &h in self.in_chunk(chunk) {
                let Some((_, other)) = self.get(h) else {
                    continue;
                };
                if !other.stack.comparable(stack) || other.stack.count >= max {
                    continue;
                }
                let d = distance_sq(other.position, at);
                if d <= limit && best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, h));
                }
            }
        }
        best.map(|(_, h)| h)
    }

    fn grow(
        &mut self,
        ids: &mut RuntimeIds,
        table: &ItemTable,
        target: Handle,
        count: u8,
    ) -> Result<u8, Refused> {
        let Some(entity) = self.entities.remove(target) else {
            return Ok(count);
        };
        let Some(mut item) = entity.item().cloned() else {
            return Ok(count);
        };
        let max = table.max_stack(item.stack.item);
        let room = max.saturating_sub(item.stack.count);
        let added = room.min(count);
        item.stack.count += added;
        item.sent_position = item.position;
        item.sent_velocity = item.velocity;
        self.insert(ids, item, Source::Moved)?;
        Ok(count - added)
    }

    pub fn step<W: BlockQuery + ?Sized>(
        &mut self,
        world: &W,
        ids: &mut RuntimeIds,
        table: &ItemTable,
    ) -> StepReport {
        let mut report = StepReport::default();
        let handles = self.entities.handles();
        for &handle in &handles {
            let Some(entity) = self.entities.get(handle) else {
                continue;
            };
            let from = entity.chunk;
            let Some(mut item) = entity.item().cloned() else {
                continue;
            };
            item.age = item.age.saturating_add(1);
            item.pickup_delay = item.pickup_delay.saturating_sub(1);
            if item.expired() || !finite(item.position) || item.position[1] < VOID_Y {
                self.entities.remove(handle);
                report.despawned += 1;
                continue;
            }
            let before = item.position;
            if !item.resting() && physics(&mut item, world).is_some() && !finite(item.position) {
                item.position = before;
                item.velocity = [0.0; 3];
            }
            let to = item.chunk();
            if to != from && self.entities.relocate(handle, to).is_err() {
                item.position = before;
                item.velocity = [0.0, item.velocity[1], 0.0];
            }
            if changed(item.position, item.sent_position)
                || changed(item.velocity, item.sent_velocity)
            {
                item.sent_position = item.position;
                item.sent_velocity = item.velocity;
                report.moved.push(handle);
            }
            if let Some(slot) = self.entities.get_mut(handle).and_then(|e| e.item_mut()) {
                *slot = item;
            }
        }
        for &handle in &handles {
            if self.try_merge(ids, table, handle) {
                report.merged += 1;
            }
        }
        report
    }

    fn try_merge(&mut self, ids: &mut RuntimeIds, table: &ItemTable, handle: Handle) -> bool {
        let Some((_, item)) = self.get(handle) else {
            return false;
        };
        let max = table.max_stack(item.stack.item);
        let interval = if item.resting() && item.age > FRESH_TICKS {
            RESTING_MERGE_INTERVAL
        } else {
            MERGE_INTERVAL
        };
        let turn = item.age.wrapping_add(handle.slot()) % interval == 0;
        if !turn || item.pickup_delay > 0 || item.stack.count >= max {
            return false;
        }
        let reach = grown(item);
        let stack = item.stack;
        let mut found = None;
        for chunk in around(item.chunk()) {
            for &other in self.in_chunk(chunk) {
                if other == handle {
                    continue;
                }
                let Some((_, o)) = self.get(other) else {
                    continue;
                };
                if o.stack.comparable(&stack) && o.stack.count < max && reach.intersects(&bounds(o))
                {
                    found = Some(other);
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        let Some(other) = found else {
            return false;
        };
        self.merge(ids, table, handle, other)
    }

    fn merge(
        &mut self,
        ids: &mut RuntimeIds,
        table: &ItemTable,
        from: Handle,
        into: Handle,
    ) -> bool {
        let (Some(a), Some(b)) = (self.entities.remove(from), self.entities.remove(into)) else {
            return false;
        };
        let (Some(a), Some(mut b)) = (a.item().cloned(), b.item().cloned()) else {
            return false;
        };
        let max = table.max_stack(b.stack.item);
        let moved = a.stack.count.min(max.saturating_sub(b.stack.count));
        b.stack.count += moved;
        b.age = b.age.max(a.age);
        b.sent_position = b.position;
        b.sent_velocity = b.velocity;
        let rest = a.stack.count - moved;
        let _ = self.insert(ids, b, Source::Moved);
        if rest > 0 {
            let mut a = a;
            a.stack.count = rest;
            a.sent_position = a.position;
            a.sent_velocity = a.velocity;
            let _ = self.insert(ids, a, Source::Moved);
        }
        true
    }

    pub fn pickups(&self, collectors: &[Aabb]) -> Vec<(Handle, usize)> {
        let mut out: Vec<(Handle, usize)> = Vec::new();
        for (index, body) in collectors.iter().enumerate() {
            if body.is_degenerate() {
                continue;
            }
            let centre = [
                (body.min.x + body.max.x) * 0.5,
                body.min.y,
                (body.min.z + body.max.z) * 0.5,
            ];
            for chunk in around(chunk_of(centre)) {
                for &h in self.in_chunk(chunk) {
                    let Some((_, item)) = self.get(h) else {
                        continue;
                    };
                    if item.pickup_delay == 0
                        && grown(item).intersects(body)
                        && !out.iter().any(|(o, _)| *o == h)
                    {
                        out.push((h, index));
                    }
                }
            }
        }
        out
    }

    pub fn take(
        &mut self,
        ids: &mut RuntimeIds,
        handle: Handle,
        count: u8,
    ) -> Option<(RuntimeId, Stack)> {
        let entity = self.entities.remove(handle)?;
        let item = entity.item()?.clone();
        let count = count.min(item.stack.count);
        let rest = item.stack.count - count;
        if rest > 0 {
            let mut left = item.clone();
            left.stack.count = rest;
            left.sent_position = left.position;
            left.sent_velocity = left.velocity;
            let _ = self.insert(ids, left, Source::Moved);
        }
        Some((
            entity.id,
            Stack {
                count,
                ..item.stack
            },
        ))
    }

    pub fn wake(&mut self, pos: BlockPos) {
        let centre = [pos.x as f32 + 0.5, pos.y as f32 + 0.5, pos.z as f32 + 0.5];
        let reach = WAKE_DISTANCE * WAKE_DISTANCE;
        let mut near = Vec::new();
        for chunk in around(pos.chunk()) {
            for &h in self.in_chunk(chunk) {
                if self
                    .get(h)
                    .is_some_and(|(_, i)| distance_sq(i.position, centre) <= reach)
                {
                    near.push(h);
                }
            }
        }
        for h in near {
            if let Some(item) = self.entities.get_mut(h).and_then(|e| e.item_mut()) {
                item.on_ground = false;
            }
        }
    }

    pub fn remove(&mut self, handle: Handle) -> Option<RuntimeId> {
        self.entities.remove(handle).map(|e| e.id)
    }
}

pub fn user_data(table: &ItemTable, stack: &Stack) -> Vec<u8> {
    let def = table.get(stack.item);
    let mut out = Vec::with_capacity(16);
    let nbt = (stack.damage > 0)
        .then(|| {
            nbt::write(
                "",
                &Tag::Compound(vec![("Damage".into(), Tag::Int(i32::from(stack.damage)))]),
                Encoding::LittleEndian,
            )
            .ok()
        })
        .flatten();
    match nbt {
        Some(bytes) => {
            out.extend_from_slice(&(-1i16).to_le_bytes());
            out.push(1);
            out.extend_from_slice(&bytes);
        }
        None => out.extend_from_slice(&0i16.to_le_bytes()),
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    if def.is_some_and(|d| &*d.name == SHIELD) {
        out.extend_from_slice(&0i64.to_le_bytes());
    }
    out
}

pub fn wire_item(
    table: &ItemTable,
    states: &BlockStates,
    mode: BlockIdMode,
    stack: Option<&Stack>,
    stack_network_id: Option<i32>,
) -> ItemInstance {
    let Some((stack, def)) = stack
        .filter(|s| s.count > 0)
        .and_then(|s| Some((s, table.get(s.item)?)))
    else {
        return ItemInstance::default();
    };
    ItemInstance {
        network_id: def.network_id,
        count: u16::from(stack.count),
        metadata: 0,
        stack_network_id: stack_network_id.filter(|id| *id != 0),
        block_runtime_id: def
            .block
            .and_then(|b| states.network_id(b, mode))
            .unwrap_or(0),
        user_data: user_data(table, stack),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movement::testkit::TestWorld;
    use lesslands_world::Vanilla;
    use std::sync::LazyLock;

    static TABLE: LazyLock<Option<(ItemTable, BlockStates)>> = LazyLock::new(|| {
        let states = BlockStates::vanilla().ok()?;
        let table = ItemTable::new(&Vanilla::load().ok()?.items, &states).ok()?;
        Some((table, states))
    });

    fn table() -> &'static ItemTable {
        &TABLE.as_ref().unwrap_or_else(|| unreachable!()).0
    }

    fn stack(name: &str, count: u8) -> Stack {
        Stack::new(
            table().by_name(name).unwrap_or_else(|| unreachable!()),
            count,
        )
    }

    fn floor() -> TestWorld {
        TestWorld::flat()
    }

    fn items() -> Items {
        Items::new(Caps::default(), 4096, 7)
    }

    #[test]
    fn a_block_drop_falls_and_rests_on_the_floor() {
        let mut ids = RuntimeIds::new();
        let mut it = items();
        assert_eq!(
            it.spawn_block_drop(
                &mut ids,
                table(),
                stack("minecraft:dirt", 1),
                BlockPos::new(3, 2, 3)
            ),
            Ok(())
        );
        let world = floor();
        for _ in 0..100 {
            it.step(&world, &mut ids, table());
        }
        let (_, item) = it
            .entities()
            .iter()
            .find_map(|(_, e)| e.item().map(|i| (e.id, i)))
            .unwrap_or_else(|| unreachable!());
        assert!(item.on_ground);
        assert!(item.resting());
        assert!(item.position[1].abs() < 1e-4, "{:?}", item.position);
        assert!((item.position[0] - 3.5).abs() < 2.0);
    }

    #[test]
    fn resting_items_fall_again_once_woken() {
        let mut ids = RuntimeIds::new();
        let mut it = items();
        let mut world = floor();
        assert!(
            it.spawn_thrown(
                &mut ids,
                stack("minecraft:dirt", 1),
                [0.5, -1.4, 0.5],
                0.0,
                90.0
            )
            .is_ok()
        );
        for _ in 0..30 {
            it.step(&world, &mut ids, table());
        }
        let y = |it: &Items| {
            it.entities()
                .iter()
                .find_map(|(_, e)| e.item().map(|i| i.position[1]))
        };
        assert_eq!(y(&it), Some(0.0));
        world.floor_top = -3;
        for _ in 0..30 {
            it.step(&world, &mut ids, table());
        }
        assert_eq!(y(&it), Some(0.0), "resting items do not look at the world");
        it.wake(BlockPos::new(0, -1, 0));
        for _ in 0..30 {
            it.step(&world, &mut ids, table());
        }
        assert_eq!(y(&it), Some(-3.0));
    }

    #[test]
    fn items_despawn_after_five_minutes() {
        let mut ids = RuntimeIds::new();
        let mut it = items();
        assert!(
            it.spawn_thrown(
                &mut ids,
                stack("minecraft:dirt", 1),
                [0.5, 1.0, 0.5],
                0.0,
                0.0
            )
            .is_ok()
        );
        let world = floor();
        let mut despawned = 0;
        for _ in 0..lesslands_entity::item::DESPAWN_TICKS {
            despawned += it.step(&world, &mut ids, table()).despawned;
        }
        assert_eq!(despawned, 1);
        assert!(it.is_empty());
    }

    #[test]
    fn nearby_identical_stacks_merge() {
        let mut ids = RuntimeIds::new();
        let mut it = items();
        for (name, x) in [
            ("minecraft:dirt", 0.5),
            ("minecraft:dirt", 1.2),
            ("minecraft:stone", 0.8),
        ] {
            assert!(
                it.spawn_thrown(
                    &mut ids,
                    stack(name, if name == "minecraft:dirt" { 30 } else { 1 }),
                    [x, 0.0, 0.5],
                    0.0,
                    90.0
                )
                .is_ok()
            );
        }
        let world = floor();
        for _ in 0..80 {
            it.step(&world, &mut ids, table());
        }
        let mut counts: Vec<u8> = it
            .entities()
            .iter()
            .filter_map(|(_, e)| e.item().map(|i| i.stack.count))
            .collect();
        counts.sort_unstable();
        assert_eq!(counts, [1, 60]);
    }

    #[test]
    fn merging_never_exceeds_the_stack_size() {
        let mut ids = RuntimeIds::new();
        let mut it = items();
        for _ in 0..3 {
            assert_eq!(
                it.spawn_block_drop(
                    &mut ids,
                    table(),
                    stack("minecraft:dirt", 40),
                    BlockPos::new(2, 1, 2)
                ),
                Ok(())
            );
        }
        let world = floor();
        for _ in 0..60 {
            it.step(&world, &mut ids, table());
        }
        let counts: Vec<u8> = it
            .entities()
            .iter()
            .filter_map(|(_, e)| e.item().map(|i| i.stack.count))
            .collect();
        assert_eq!(counts.iter().map(|&c| u32::from(c)).sum::<u32>(), 120);
        assert!(counts.iter().all(|&c| c <= 64));
    }

    #[test]
    fn pickup_waits_for_the_delay_and_splits_stacks() {
        let mut ids = RuntimeIds::new();
        let mut it = items();
        let handle = it
            .spawn_thrown(
                &mut ids,
                stack("minecraft:dirt", 10),
                [0.5, 1.0, 0.5],
                0.0,
                90.0,
            )
            .unwrap_or_else(|_| unreachable!());
        let body = Aabb::new(vec3(0.2, 0.0, 0.2), vec3(0.8, 1.8, 0.8));
        assert!(it.pickups(&[body]).is_empty());
        let world = floor();
        for _ in 0..lesslands_entity::item::THROWN_PICKUP_DELAY_TICKS {
            it.step(&world, &mut ids, table());
        }
        let found = it.pickups(&[body]);
        assert_eq!(found.len(), 1);
        let (h, who) = found[0];
        assert_eq!(who, 0);
        assert_eq!(h, handle);
        let (_, taken) = it.take(&mut ids, h, 4).unwrap_or_else(|| unreachable!());
        assert_eq!(taken.count, 4);
        assert_eq!(it.len(), 1);
        let rest = it
            .entities()
            .iter()
            .find_map(|(_, e)| e.item().map(|i| i.stack.count));
        assert_eq!(rest, Some(6));
    }

    #[test]
    fn block_drops_past_the_cap_merge_or_evict() {
        let caps = Caps {
            item: lesslands_entity::ClassCaps { soft: 2, hard: 3 },
            ..Caps::default()
        };
        let mut ids = RuntimeIds::new();
        let mut it = Items::new(caps, 4096, 1);
        let pos = BlockPos::new(1, 1, 1);
        for name in ["minecraft:dirt", "minecraft:stone", "minecraft:sand"] {
            assert_eq!(
                it.spawn_block_drop(&mut ids, table(), stack(name, 1), pos),
                Ok(())
            );
        }
        assert_eq!(it.len(), 3);
        assert_eq!(
            it.spawn_block_drop(&mut ids, table(), stack("minecraft:dirt", 1), pos),
            Ok(())
        );
        assert_eq!(it.len(), 3);
        let dirt: u32 = it
            .entities()
            .iter()
            .filter_map(|(_, e)| e.item())
            .filter(|i| i.stack.item == stack("minecraft:dirt", 1).item)
            .map(|i| u32::from(i.stack.count))
            .sum();
        assert_eq!(dirt, 2);
        assert_eq!(
            it.spawn_block_drop(&mut ids, table(), stack("minecraft:gravel", 1), pos),
            Ok(())
        );
        assert_eq!(it.len(), 3);
        assert_eq!(it.drop_room(pos.chunk()), 0);
        assert_eq!(
            it.spawn_thrown(
                &mut ids,
                stack("minecraft:dirt", 1),
                [1.5, 1.0, 1.5],
                0.0,
                0.0
            ),
            Err(Refused::ChunkFull)
        );
    }

    #[test]
    fn death_drops_pass_the_hard_cap_by_merging_or_evicting() {
        let caps = Caps {
            item: lesslands_entity::ClassCaps { soft: 2, hard: 3 },
            ..Caps::default()
        };
        let mut ids = RuntimeIds::new();
        let mut it = Items::new(caps, 4096, 1);
        let at = [1.5, 2.62, 1.5];
        for name in [
            "minecraft:dirt",
            "minecraft:stone",
            "minecraft:sand",
            "minecraft:gravel",
            "minecraft:dirt",
        ] {
            assert_eq!(
                it.spawn_death_drop(&mut ids, table(), stack(name, 5), at),
                Ok(())
            );
        }
        assert_eq!(it.len(), 3);
        let kept: Vec<_> = it
            .entities()
            .iter()
            .filter_map(|(_, e)| e.item())
            .map(|i| (i.position, i.velocity[1], i.pickup_delay))
            .collect();
        assert!(kept.iter().all(|(p, lift, delay)| {
            (p[0] - at[0]).abs() < 1e-6 && (p[1] - at[1]).abs() < 1e-6 && *lift > 0.0 && *delay > 0
        }));
        assert_eq!(
            it.spawn_death_drop(
                &mut ids,
                table(),
                stack("minecraft:dirt", 1),
                [f32::NAN, 0.0, 0.0]
            ),
            Err(Refused::Full)
        );
    }

    #[test]
    fn items_do_not_fall_through_unloaded_chunks() {
        struct Nothing;
        impl BlockQuery for Nothing {
            fn shape(&self, _: BlockPos) -> Option<crate::movement::Shape> {
                None
            }
        }
        let mut ids = RuntimeIds::new();
        let mut it = items();
        assert!(
            it.spawn_thrown(
                &mut ids,
                stack("minecraft:dirt", 1),
                [0.5, 10.0, 0.5],
                0.0,
                0.0
            )
            .is_ok()
        );
        for _ in 0..20 {
            it.step(&Nothing, &mut ids, table());
        }
        let y = it
            .entities()
            .iter()
            .find_map(|(_, e)| e.item().map(|i| i.position[1]));
        assert_eq!(y, Some(10.0 + lesslands_entity::item::THROW_HEIGHT));
    }

    #[test]
    fn user_data_matches_the_wire_layout() {
        assert_eq!(user_data(table(), &stack("minecraft:dirt", 1)), [0u8; 10]);
        let mut pick = stack("minecraft:wooden_pickaxe", 1);
        pick.damage = 3;
        let data = user_data(table(), &pick);
        assert_eq!(&data[..3], &[0xFF, 0xFF, 1]);
        assert_eq!(&data[data.len() - 8..], &[0u8; 8]);
        let shield = user_data(table(), &stack("minecraft:shield", 1));
        assert_eq!(shield.len(), 18);
        let states = &TABLE.as_ref().unwrap_or_else(|| unreachable!()).1;
        let wire = wire_item(
            table(),
            states,
            BlockIdMode::Sequential,
            Some(&stack("minecraft:dirt", 5)),
            Some(9),
        );
        assert_eq!(wire.count, 5);
        assert_eq!(wire.stack_network_id, Some(9));
        assert_ne!(wire.block_runtime_id, 0);
        assert_eq!(
            wire_item(table(), states, BlockIdMode::Sequential, None, Some(9)),
            ItemInstance::default()
        );
    }
    #[test]
    #[ignore = "benchmark: cargo test --release -p lesslands-sim -- --ignored --nocapture"]
    fn bench_item_step() -> Result<(), Box<dyn std::error::Error>> {
        use crate::movement::{SolidBlocks, WorldView};
        use lesslands_world::{FlatGenerator, Region};
        let states = BlockStates::vanilla()?;
        let generator = FlatGenerator::vanilla(&states)?;
        let side = 14;
        let mut region = Region::whole_world(4096);
        for x in -side..side {
            for z in -side..side {
                region.adopt(generator.generate(ChunkPos::new(x, z)))?;
            }
        }
        let solids = SolidBlocks::from_states(&states);
        let world = WorldView::new(&region, &solids);
        let kinds: Vec<_> = table().ids().take(512).collect();
        let mut ids = RuntimeIds::new();
        let mut it = Items::new(Caps::default(), 1 << 16, 3);
        let mut rng = Rng::new(9);
        let span = (side * 16) as u64;
        for n in 0..200_000usize {
            let x = (rng.next_u64() % (2 * span)) as i32 - side * 16;
            let z = (rng.next_u64() % (2 * span)) as i32 - side * 16;
            let item = kinds[n % kinds.len()];
            let _ = it.spawn_block_drop(
                &mut ids,
                table(),
                Stack::new(item, 1),
                BlockPos::new(x, -60, z),
            );
        }
        let settle = std::time::Instant::now();
        for _ in 0..40 {
            it.step(&world, &mut ids, table());
        }
        let falling = settle.elapsed() / 40;
        for _ in 0..FRESH_TICKS {
            it.step(&world, &mut ids, table());
        }
        let resting_from = std::time::Instant::now();
        let rounds = 100;
        for _ in 0..rounds {
            std::hint::black_box(it.step(&world, &mut ids, table()));
        }
        let resting = resting_from.elapsed() / rounds;
        let bodies: Vec<Aabb> = (0..100)
            .map(|i| {
                let x = (i % 10) as f32 * 40.0 - 200.0;
                let z = (i / 10) as f32 * 40.0 - 200.0;
                Aabb::new(vec3(x, -60.0, z), vec3(x + 0.6, -58.2, z + 0.6))
            })
            .collect();
        let pick_from = std::time::Instant::now();
        for _ in 0..rounds {
            std::hint::black_box(it.pickups(&bodies));
        }
        let pick = pick_from.elapsed() / rounds;
        println!(
            "item step: {} items in {} chunks; {:.2} ms per tick while falling, {:.2} ms at rest after {FRESH_TICKS} ticks; pickup scan for 100 players {:.3} ms",
            it.len(),
            it.entities().indexed_chunks(),
            falling.as_secs_f64() * 1e3,
            resting.as_secs_f64() * 1e3,
            pick.as_secs_f64() * 1e3,
        );
        Ok(())
    }
}
