use std::cell::Cell;

use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::block_states::{BlockIdMode, BlockStates, StateId};
use lesslands_world::{Chunk, Region};

use super::aabb::{Aabb, vec3};
use super::constants::MAX_SCAN_BLOCKS;

pub const NON_SOLID_BLOCKS: &[&str] = &[
    "minecraft:air",
    "minecraft:structure_void",
    "minecraft:water",
    "minecraft:flowing_water",
    "minecraft:lava",
    "minecraft:flowing_lava",
    "minecraft:short_grass",
    "minecraft:tall_grass",
    "minecraft:fern",
    "minecraft:large_fern",
    "minecraft:deadbush",
    "minecraft:dandelion",
    "minecraft:poppy",
    "minecraft:torch",
    "minecraft:redstone_wire",
    "minecraft:rail",
    "minecraft:fire",
    "minecraft:portal",
    "minecraft:end_portal",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Empty,
    Full,
    Box(Aabb),
}

pub trait BlockQuery {
    fn shape(&self, pos: BlockPos) -> Option<Shape>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolidBlocks {
    bits: Vec<u64>,
}

impl SolidBlocks {
    pub fn from_states(states: &BlockStates) -> Self {
        let len = states.len();
        let mut bits = vec![0u64; len.div_ceil(64)];
        for n in 0..len {
            let Ok(raw) = u32::try_from(n) else { break };
            let solid = states
                .from_network_id(raw, BlockIdMode::Sequential)
                .and_then(|id| states.state(id))
                .is_some_and(|s| !NON_SOLID_BLOCKS.contains(&&*s.name));
            if let (true, Some(word)) = (solid, bits.get_mut(n / 64)) {
                *word |= 1 << (n % 64);
            }
        }
        Self { bits }
    }

    pub fn is_solid(&self, id: StateId) -> bool {
        let n = id.get() as usize;
        self.bits
            .get(n / 64)
            .is_some_and(|word| word >> (n % 64) & 1 == 1)
    }
}

#[derive(Debug)]
pub struct WorldView<'a> {
    region: &'a Region,
    solids: &'a SolidBlocks,
    last: Cell<Option<(ChunkPos, &'a Chunk)>>,
}

impl<'a> WorldView<'a> {
    pub fn new(region: &'a Region, solids: &'a SolidBlocks) -> Self {
        Self {
            region,
            solids,
            last: Cell::new(None),
        }
    }

    fn chunk(&self, pos: ChunkPos) -> Option<&'a Chunk> {
        if let Some((cached, chunk)) = self.last.get()
            && cached == pos
        {
            return Some(chunk);
        }
        let chunk = self.region.chunk(pos)?;
        self.last.set(Some((pos, chunk)));
        Some(chunk)
    }
}

impl BlockQuery for WorldView<'_> {
    fn shape(&self, pos: BlockPos) -> Option<Shape> {
        let chunk = self.chunk(pos.chunk())?;
        let solid = chunk
            .block(pos.local_x(), pos.y, pos.local_z())
            .is_some_and(|state| self.solids.is_solid(state));
        Some(if solid { Shape::Full } else { Shape::Empty })
    }
}

fn block_range(lo: f32, hi: f32) -> (i32, i32) {
    (lo.floor() as i32, hi.floor() as i32)
}

pub fn for_each_box<W: BlockQuery + ?Sized>(
    world: &W,
    area: &Aabb,
    mut f: impl FnMut(&Aabb),
) -> Option<()> {
    let (x0, x1) = block_range(area.min.x, area.max.x);
    let (y0, y1) = block_range(area.min.y, area.max.y);
    let (z0, z1) = block_range(area.min.z, area.max.z);
    let span = |a: i32, b: i32| i64::from(b) - i64::from(a) + 1;
    let count = span(x0, x1)
        .saturating_mul(span(y0, y1))
        .saturating_mul(span(z0, z1));
    if !(1..=MAX_SCAN_BLOCKS).contains(&count) {
        return None;
    }
    for x in x0..=x1 {
        for z in z0..=z1 {
            for y in y0..=y1 {
                let pos = BlockPos::new(x, y, z);
                match world.shape(pos)? {
                    Shape::Empty => {}
                    Shape::Full => f(&Aabb::block(pos)),
                    Shape::Box(local) => {
                        f(&local.offset(vec3(x as f32, y as f32, z as f32)));
                    }
                }
            }
        }
    }
    Some(())
}

pub fn intersects_any<W: BlockQuery + ?Sized>(world: &W, area: &Aabb) -> Option<bool> {
    let mut hit = false;
    for_each_box(world, area, |b| hit |= b.intersects(area))?;
    Some(hit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_world::FlatGenerator;

    #[test]
    fn solid_table_follows_the_block_names() -> Result<(), Box<dyn std::error::Error>> {
        let states = BlockStates::vanilla()?;
        let solids = SolidBlocks::from_states(&states);
        assert!(!solids.is_solid(states.air()));
        for name in ["minecraft:stone", "minecraft:dirt", "minecraft:grass_block"] {
            let id = states.default_state(name).ok_or(name)?;
            assert!(solids.is_solid(id), "{name}");
        }
        let water = states.default_state("minecraft:water").ok_or("water")?;
        assert!(!solids.is_solid(water));
        Ok(())
    }

    #[test]
    fn view_reads_loaded_chunks_only() -> Result<(), Box<dyn std::error::Error>> {
        let states = BlockStates::vanilla()?;
        let solids = SolidBlocks::from_states(&states);
        let generator = FlatGenerator::vanilla(&states)?;
        let mut region = Region::whole_world(16);
        region.load_or_generate(ChunkPos::new(0, 0), &generator)?;
        let view = WorldView::new(&region, &solids);
        assert_eq!(view.shape(BlockPos::new(3, -61, 3)), Some(Shape::Full));
        assert_eq!(view.shape(BlockPos::new(3, -60, 3)), Some(Shape::Empty));
        assert_eq!(view.shape(BlockPos::new(3, -1000, 3)), Some(Shape::Empty));
        assert_eq!(view.shape(BlockPos::new(16, -61, 3)), None);
        assert_eq!(view.shape(BlockPos::new(-1, -61, 3)), None);
        Ok(())
    }

    #[test]
    fn huge_scans_are_refused() {
        struct Everything;
        impl BlockQuery for Everything {
            fn shape(&self, _: BlockPos) -> Option<Shape> {
                Some(Shape::Full)
            }
        }
        let huge = Aabb::new(vec3(-100.0, -100.0, -100.0), vec3(100.0, 100.0, 100.0));
        assert_eq!(for_each_box(&Everything, &huge, |_| {}), None);
        let inverted = Aabb::new(vec3(1.0, 1.0, 1.0), vec3(-1.0, -1.0, -1.0));
        assert_eq!(for_each_box(&Everything, &inverted, |_| {}), None);
        let mut n = 0;
        let small = Aabb::new(vec3(0.5, 0.5, 0.5), vec3(1.5, 1.5, 1.5));
        assert_eq!(for_each_box(&Everything, &small, |_| n += 1), Some(()));
        assert_eq!(n, 8);
    }
}
