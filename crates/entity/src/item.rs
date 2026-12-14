use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::Stack;

use crate::rng::Rng;

pub type Vec3f = [f32; 3];

pub const PICKUP_DELAY_TICKS: u16 = 10;
pub const THROWN_PICKUP_DELAY_TICKS: u16 = 40;
pub const DESPAWN_TICKS: u32 = 6000;
pub const HALF_WIDTH: f32 = 0.125;
pub const HEIGHT: f32 = 0.25;
pub const GRAVITY: f32 = 0.04;
pub const DRAG: f32 = 0.02;
pub const GROUND_FRICTION: f32 = 0.6;
pub const THROW_HEIGHT: f32 = 1.4;
pub const THROW_SPEED: f32 = 0.4;
pub const BLOCK_DROP_SPREAD: f32 = 0.1;
pub const BLOCK_DROP_LIFT: f32 = 0.2;

#[derive(Debug, Clone, PartialEq)]
pub struct ItemEntity {
    pub stack: Stack,
    pub position: Vec3f,
    pub velocity: Vec3f,
    pub on_ground: bool,
    pub age: u32,
    pub pickup_delay: u16,
    pub sent_position: Vec3f,
    pub sent_velocity: Vec3f,
}

impl ItemEntity {
    pub fn new(stack: Stack, position: Vec3f, velocity: Vec3f, pickup_delay: u16) -> Self {
        Self {
            stack,
            position,
            velocity,
            on_ground: false,
            age: 0,
            pickup_delay,
            sent_position: position,
            sent_velocity: velocity,
        }
    }

    pub fn block_drop(stack: Stack, block: BlockPos, rng: &mut Rng) -> Self {
        let centre = [
            block.x as f32 + 0.5,
            block.y as f32 + 0.5,
            block.z as f32 + 0.5,
        ];
        Self::scattered(stack, centre, rng)
    }

    pub fn scattered(stack: Stack, at: Vec3f, rng: &mut Rng) -> Self {
        let spread = |rng: &mut Rng| rng.next_f32() * 2.0 * BLOCK_DROP_SPREAD - BLOCK_DROP_SPREAD;
        let velocity = [spread(rng), BLOCK_DROP_LIFT, spread(rng)];
        Self::new(stack, at, velocity, PICKUP_DELAY_TICKS)
    }

    pub fn thrown(stack: Stack, feet: Vec3f, yaw: f32, pitch: f32) -> Self {
        let (yaw, pitch) = (yaw.to_radians(), pitch.to_radians());
        let m = pitch.cos();
        let direction = [-m * yaw.sin(), -pitch.sin(), m * yaw.cos()];
        let velocity = direction.map(|d| {
            let v = d * THROW_SPEED;
            if v.is_finite() { v } else { 0.0 }
        });
        let [x, y, z] = feet;
        Self::new(
            stack,
            [x, y + THROW_HEIGHT, z],
            velocity,
            THROWN_PICKUP_DELAY_TICKS,
        )
    }

    pub fn chunk(&self) -> ChunkPos {
        chunk_of(self.position)
    }

    pub fn bounds(&self) -> (Vec3f, Vec3f) {
        let [x, y, z] = self.position;
        (
            [x - HALF_WIDTH, y, z - HALF_WIDTH],
            [x + HALF_WIDTH, y + HEIGHT, z + HALF_WIDTH],
        )
    }

    pub fn expired(&self) -> bool {
        self.age >= DESPAWN_TICKS
    }

    pub fn resting(&self) -> bool {
        self.on_ground && self.velocity.iter().all(|v| v.abs() < 1e-4)
    }
}

pub fn chunk_of(position: Vec3f) -> ChunkPos {
    let [x, _, z] = position;
    let block = |v: f32| {
        if v.is_finite() { v.floor() as i32 } else { 0 }
    };
    BlockPos::new(block(x), 0, block(z)).chunk()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_world::ItemId;

    fn stack() -> Option<Stack> {
        let table = lesslands_world::ItemTable::new(
            &lesslands_world::Vanilla::load().ok()?.items,
            &lesslands_world::BlockStates::vanilla().ok()?,
        )
        .ok()?;
        let id: ItemId = table.by_name("minecraft:dirt")?;
        Some(Stack::new(id, 1))
    }

    #[test]
    fn block_drops_start_at_the_centre_with_a_small_spread() {
        let Some(stack) = stack() else {
            return;
        };
        let mut rng = Rng::new(3);
        for _ in 0..100 {
            let e = ItemEntity::block_drop(stack, BlockPos::new(-1, -61, 4), &mut rng);
            assert_eq!(e.position, [-0.5, -60.5, 4.5]);
            assert!(e.velocity[0].abs() <= BLOCK_DROP_SPREAD);
            assert!(e.velocity[2].abs() <= BLOCK_DROP_SPREAD);
            assert_eq!(e.velocity[1], BLOCK_DROP_LIFT);
            assert_eq!(e.pickup_delay, PICKUP_DELAY_TICKS);
            assert_eq!(e.chunk(), ChunkPos::new(-1, 0));
        }
    }

    #[test]
    fn thrown_items_leave_from_the_eyes_along_the_look() {
        let Some(stack) = stack() else {
            return;
        };
        let e = ItemEntity::thrown(stack, [0.5, -60.0, 0.5], 0.0, 0.0);
        assert_eq!(e.position, [0.5, -58.6, 0.5]);
        assert!(e.velocity[2] > 0.39 && e.velocity[0].abs() < 1e-6);
        let e = ItemEntity::thrown(stack, [0.5, -60.0, 0.5], f32::NAN, 0.0);
        assert!(e.velocity.iter().all(|v| v.is_finite()));
        assert_eq!(e.pickup_delay, THROWN_PICKUP_DELAY_TICKS);
    }

    #[test]
    fn chunk_of_floors_and_ignores_non_finite_values() {
        assert_eq!(chunk_of([-0.1, 0.0, 15.9]), ChunkPos::new(-1, 0));
        assert_eq!(
            chunk_of([f32::NAN, 0.0, f32::INFINITY]),
            ChunkPos::new(0, 0)
        );
        assert_eq!(
            chunk_of([1e30, 0.0, -1e30]),
            ChunkPos::new(i32::MAX >> 4, i32::MIN >> 4)
        );
    }
}
