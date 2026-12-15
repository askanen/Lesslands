use std::cell::Cell;

use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::block_states::{BlockIdMode, BlockStates, PropertyValue, StateId};
use lesslands_world::{Chunk, Region};

use super::aabb::{Aabb, vec3};
use super::constants::{LADDER_DEPTH, MAX_SCAN_BLOCKS};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Empty,
    Full,
    Box(Aabb),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Medium {
    #[default]
    Air,
    Water,
    Lava,
    Climbable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FluidKind {
    Water,
    Lava,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fluid {
    pub kind: FluidKind,
    pub depth: u8,
}

impl Fluid {
    pub const fn source(kind: FluidKind) -> Self {
        Self { kind, depth: 0 }
    }

    pub const fn new(kind: FluidKind, depth: u8) -> Self {
        Self {
            kind,
            depth: depth & 15,
        }
    }

    pub const fn falling(self) -> bool {
        self.depth & 8 != 0
    }

    pub const fn decay(self) -> i32 {
        if self.falling() {
            0
        } else {
            (self.depth & 7) as i32
        }
    }

    pub fn height(self) -> f32 {
        if self.falling() {
            1.0
        } else {
            (9 - self.decay()) as f32 / 9.0
        }
    }
}

pub trait BlockQuery {
    fn shape(&self, pos: BlockPos) -> Option<Shape>;

    fn fluid(&self, _pos: BlockPos) -> Option<Option<Fluid>> {
        Some(None)
    }

    fn climbable(&self, _pos: BlockPos) -> Option<bool> {
        Some(false)
    }
}

pub const WATER_BLOCKS: [&str; 2] = ["minecraft:water", "minecraft:flowing_water"];
pub const LAVA_BLOCKS: [&str; 2] = ["minecraft:lava", "minecraft:flowing_lava"];
pub const WATERLOGGED_BLOCKS: [&str; 3] = [
    "minecraft:seagrass",
    "minecraft:kelp",
    "minecraft:bubble_column",
];
pub const CLIMBABLE_BLOCKS: [&str; 8] = [
    "minecraft:ladder",
    "minecraft:vine",
    "minecraft:scaffolding",
    "minecraft:twisting_vines",
    "minecraft:weeping_vines",
    "minecraft:cave_vines",
    "minecraft:cave_vines_body_with_berries",
    "minecraft:cave_vines_head_with_berries",
];
pub const LADDER: &str = "minecraft:ladder";
pub const SCAFFOLDING: &str = "minecraft:scaffolding";

const SHAPE_EMPTY: u8 = 0;
const SHAPE_FULL: u8 = 1;
const FLUID_NONE: u8 = 0;
const FLUID_LAVA_BASE: u8 = 17;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolidBlocks {
    shapes: Vec<u8>,
    fluids: Vec<u8>,
    climbable: Vec<u64>,
}

fn has_bit(bits: &[u64], id: StateId) -> bool {
    let n = id.get() as usize;
    bits.get(n / 64)
        .is_some_and(|word| word >> (n % 64) & 1 == 1)
}

fn int_property(state: &lesslands_world::BlockState, name: &str) -> Option<i32> {
    state.properties.iter().find_map(|(k, v)| match v {
        PropertyValue::Int(n) if &**k == name => Some(*n),
        _ => None,
    })
}

pub fn ladder_box(facing_direction: i32) -> Option<Aabb> {
    let thin = 1.0 - LADDER_DEPTH;
    let (min, max) = match facing_direction {
        2 => (vec3(0.0, 0.0, LADDER_DEPTH), vec3(1.0, 1.0, 1.0)),
        3 => (vec3(0.0, 0.0, 0.0), vec3(1.0, 1.0, thin)),
        4 => (vec3(LADDER_DEPTH, 0.0, 0.0), vec3(1.0, 1.0, 1.0)),
        5 => (vec3(0.0, 0.0, 0.0), vec3(thin, 1.0, 1.0)),
        _ => return None,
    };
    Some(Aabb::new(min, max))
}

fn fluid_code(fluid: Option<Fluid>) -> u8 {
    match fluid {
        None => FLUID_NONE,
        Some(Fluid {
            kind: FluidKind::Water,
            depth,
        }) => 1 + (depth & 15),
        Some(Fluid {
            kind: FluidKind::Lava,
            depth,
        }) => FLUID_LAVA_BASE + (depth & 15),
    }
}

fn fluid_of_code(code: u8) -> Option<Fluid> {
    match code {
        FLUID_NONE => None,
        1..FLUID_LAVA_BASE => Some(Fluid::new(FluidKind::Water, code - 1)),
        _ => Some(Fluid::new(
            FluidKind::Lava,
            code.wrapping_sub(FLUID_LAVA_BASE),
        )),
    }
}

impl SolidBlocks {
    pub fn from_states(states: &BlockStates) -> Self {
        let len = states.len();
        let mut shapes = vec![SHAPE_EMPTY; len];
        let mut fluids = vec![FLUID_NONE; len];
        let mut climbable = vec![0u64; len.div_ceil(64)];
        for n in 0..len {
            let Ok(raw) = u32::try_from(n) else { break };
            let Some(id) = states.from_network_id(raw, BlockIdMode::Sequential) else {
                continue;
            };
            let Some(state) = states.state(id) else {
                continue;
            };
            let name = &*state.name;
            let depth = || {
                int_property(state, "liquid_depth").map_or(0, |d| u8::try_from(d & 15).unwrap_or(0))
            };
            let fluid = if WATER_BLOCKS.contains(&name) {
                Some(Fluid::new(FluidKind::Water, depth()))
            } else if LAVA_BLOCKS.contains(&name) {
                Some(Fluid::new(FluidKind::Lava, depth()))
            } else if WATERLOGGED_BLOCKS.contains(&name) {
                Some(Fluid::source(FluidKind::Water))
            } else {
                None
            };
            let climbs = CLIMBABLE_BLOCKS.contains(&name);
            let shape = if name == LADDER {
                int_property(state, "facing_direction")
                    .filter(|f| ladder_box(*f).is_some())
                    .and_then(|f| u8::try_from(f).ok())
                    .unwrap_or(SHAPE_FULL)
            } else if name == SCAFFOLDING {
                SHAPE_FULL
            } else if climbs || fluid.is_some() || !states.is_solid(id) {
                SHAPE_EMPTY
            } else {
                SHAPE_FULL
            };
            if let Some(slot) = shapes.get_mut(n) {
                *slot = shape;
            }
            if let Some(slot) = fluids.get_mut(n) {
                *slot = fluid_code(fluid);
            }
            if let (true, Some(word)) = (climbs, climbable.get_mut(n / 64)) {
                *word |= 1 << (n % 64);
            }
        }
        Self {
            shapes,
            fluids,
            climbable,
        }
    }

    pub fn is_solid(&self, id: StateId) -> bool {
        self.shape(id) != Shape::Empty
    }

    pub fn shape(&self, id: StateId) -> Shape {
        match self.shapes.get(id.get() as usize).copied() {
            None | Some(SHAPE_EMPTY) => Shape::Empty,
            Some(SHAPE_FULL) => Shape::Full,
            Some(code) => ladder_box(i32::from(code)).map_or(Shape::Full, Shape::Box),
        }
    }

    pub fn fluid(&self, id: StateId) -> Option<Fluid> {
        self.fluids
            .get(id.get() as usize)
            .copied()
            .and_then(fluid_of_code)
    }

    pub fn is_climbable(&self, id: StateId) -> bool {
        has_bit(&self.climbable, id)
    }

    pub fn medium(&self, id: StateId) -> Medium {
        match self.fluid(id) {
            Some(Fluid {
                kind: FluidKind::Water,
                ..
            }) => Medium::Water,
            Some(Fluid {
                kind: FluidKind::Lava,
                ..
            }) => Medium::Lava,
            None if self.is_climbable(id) => Medium::Climbable,
            None => Medium::Air,
        }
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
        Some(
            chunk
                .block(pos.local_x(), pos.y, pos.local_z())
                .map_or(Shape::Empty, |state| self.solids.shape(state)),
        )
    }

    fn fluid(&self, pos: BlockPos) -> Option<Option<Fluid>> {
        let chunk = self.chunk(pos.chunk())?;
        let (x, z) = (pos.local_x(), pos.local_z());
        let primary = chunk
            .block(x, pos.y, z)
            .and_then(|state| self.solids.fluid(state));
        Some(primary.or_else(|| {
            chunk
                .liquid(x, pos.y, z)
                .and_then(|state| self.solids.fluid(state))
        }))
    }

    fn climbable(&self, pos: BlockPos) -> Option<bool> {
        let chunk = self.chunk(pos.chunk())?;
        Some(
            chunk
                .block(pos.local_x(), pos.y, pos.local_z())
                .is_some_and(|state| self.solids.is_climbable(state)),
        )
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
        assert_eq!(solids.medium(water), Medium::Water);
        for name in WATER_BLOCKS {
            let id = states.default_state(name).ok_or(name)?;
            assert_eq!(solids.medium(id), Medium::Water, "{name}");
        }
        for name in CLIMBABLE_BLOCKS {
            let id = states.default_state(name).ok_or(name)?;
            assert_eq!(solids.medium(id), Medium::Climbable, "{name}");
        }
        let stone = states.default_state("minecraft:stone").ok_or("stone")?;
        assert_eq!(solids.medium(stone), Medium::Air);
        assert_eq!(solids.medium(states.air()), Medium::Air);
        assert_eq!(solids.fluid(stone), None);
        Ok(())
    }

    #[test]
    fn fluid_table_reads_the_liquid_depth() -> Result<(), Box<dyn std::error::Error>> {
        let states = BlockStates::vanilla()?;
        let solids = SolidBlocks::from_states(&states);
        for (name, kind) in [
            ("minecraft:water", FluidKind::Water),
            ("minecraft:flowing_water", FluidKind::Water),
            ("minecraft:lava", FluidKind::Lava),
            ("minecraft:flowing_lava", FluidKind::Lava),
        ] {
            for depth in 0..16 {
                let id = states
                    .find(name, &[("liquid_depth", PropertyValue::Int(depth))])
                    .ok_or(name)?;
                let fluid = solids.fluid(id).ok_or(name)?;
                assert_eq!(fluid, Fluid::new(kind, depth as u8), "{name} {depth}");
                assert_eq!(solids.shape(id), Shape::Empty);
            }
        }
        for name in WATERLOGGED_BLOCKS {
            let id = states.default_state(name).ok_or(name)?;
            assert_eq!(
                solids.fluid(id),
                Some(Fluid::source(FluidKind::Water)),
                "{name}"
            );
            assert_eq!(solids.shape(id), Shape::Empty, "{name}");
        }
        let scaffolding = states.default_state(SCAFFOLDING).ok_or(SCAFFOLDING)?;
        assert_eq!(solids.shape(scaffolding), Shape::Full);
        for name in CLIMBABLE_BLOCKS
            .iter()
            .filter(|n| **n != LADDER && **n != SCAFFOLDING)
        {
            let id = states.default_state(name).ok_or(*name)?;
            assert_eq!(solids.shape(id), Shape::Empty, "{name}");
            assert!(solids.is_climbable(id));
        }
        for (facing, side) in [(2, 2usize), (3, 2), (4, 0), (5, 0)] {
            let id = states
                .find(LADDER, &[("facing_direction", PropertyValue::Int(facing))])
                .ok_or("ladder")?;
            let Shape::Box(b) = solids.shape(id) else {
                return Err(format!("ladder {facing} is not thin").into());
            };
            let thickness = [b.max.x - b.min.x, b.max.y - b.min.y, b.max.z - b.min.z];
            assert_eq!(thickness.get(side), Some(&0.1875), "{facing}");
            assert_eq!(b.max.y - b.min.y, 1.0);
        }
        Ok(())
    }

    #[test]
    fn heights_follow_the_depth() {
        let water = |d| Fluid::new(FluidKind::Water, d);
        assert_eq!(water(0).height(), 1.0);
        assert_eq!(water(1).height(), 8.0 / 9.0);
        assert_eq!(water(7).height(), 2.0 / 9.0);
        assert_eq!(water(8).height(), 1.0);
        assert_eq!(water(13).height(), 1.0);
        assert_eq!(
            (water(0).decay(), water(5).decay(), water(12).decay()),
            (0, 5, 0)
        );
        assert!(water(9).falling() && !water(7).falling());
        assert_eq!(Fluid::new(FluidKind::Lava, 0xF3).depth, 3);
    }

    #[test]
    fn view_reads_both_block_layers() -> Result<(), Box<dyn std::error::Error>> {
        let states = BlockStates::vanilla()?;
        let solids = SolidBlocks::from_states(&states);
        let generator = FlatGenerator::vanilla(&states)?;
        let mut region = Region::whole_world(16);
        let chunk = region.adopt(generator.generate(ChunkPos::new(0, 0)))?;
        let water = states.default_state("minecraft:water").ok_or("water")?;
        let fence = states.default_state("minecraft:oak_fence").ok_or("fence")?;
        let lava = states
            .find(
                "minecraft:flowing_lava",
                &[("liquid_depth", PropertyValue::Int(3))],
            )
            .ok_or("lava")?;
        chunk.set_block(1, -60, 1, water)?;
        chunk.set_block(2, -60, 1, fence)?;
        chunk.set_block(3, -60, 1, lava)?;
        let section = lesslands_world::chunk::section_of(-60).ok_or("section")?;
        let sub = chunk.section_mut(section).ok_or("section")?;
        let mut liquid = lesslands_world::PalettedStorage::uniform(states.air());
        liquid.set(
            lesslands_world::LocalPos::new(2, (-60i32 & 15) as u8, 1),
            water,
        );
        sub.liquid = Some(liquid);
        let view = WorldView::new(&region, &solids);
        let at = |x| view.fluid(BlockPos::new(x, -60, 1));
        assert_eq!(at(1), Some(Some(Fluid::source(FluidKind::Water))));
        assert_eq!(at(2), Some(Some(Fluid::source(FluidKind::Water))));
        assert_eq!(view.shape(BlockPos::new(2, -60, 1)), Some(Shape::Full));
        assert_eq!(at(3), Some(Some(Fluid::new(FluidKind::Lava, 3))));
        assert_eq!(at(4), Some(None));
        assert_eq!(view.fluid(BlockPos::new(1, 2000, 1)), Some(None));
        assert_eq!(view.fluid(BlockPos::new(17, -60, 1)), None);
        assert_eq!(view.climbable(BlockPos::new(17, -60, 1)), None);
        assert_eq!(view.climbable(BlockPos::new(1, -60, 1)), Some(false));
        Ok(())
    }

    #[test]
    fn view_reads_loaded_chunks_only() -> Result<(), Box<dyn std::error::Error>> {
        let states = BlockStates::vanilla()?;
        let solids = SolidBlocks::from_states(&states);
        let generator = FlatGenerator::vanilla(&states)?;
        let mut region = Region::whole_world(16);
        region.adopt(generator.generate(ChunkPos::new(0, 0)))?;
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
