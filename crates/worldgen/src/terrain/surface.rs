use super::Block;
use super::bands::Bands;
use super::field::{Noise, Point, compile};
use super::material::{Condition, OreVein, Rule, Surface};
use crate::density::{Evaluator, Grid, Instance, Precision};
use crate::math::floor_int;
use crate::rng::{Xoroshiro, XoroshiroPositional};
use crate::vanilla::VanillaError;
use crate::vanilla::biomes::{BIOMES, Biome};
use crate::vanilla::dsl::F;

pub const ORE_RANDOM: &str = "minecraft:ore";
pub const SURFACE_NOISE: &str = "minecraft:surface";
pub const SECONDARY_NOISE: &str = "minecraft:surface_secondary";
const MAX_RULE_NODES: usize = 4096;

#[derive(Debug, Clone, Copy)]
enum Node {
    Block(Block),
    Sequence { start: u32, len: u32 },
    Condition { condition: u32, then: u32 },
    Bandlands,
    OreVein(u32),
}

#[derive(Debug, Clone, Copy)]
enum Cond {
    Biome(u128),
    Noise {
        slot: u32,
        min: f64,
        max: f64,
        is_3d: bool,
    },
    Gradient {
        slot: u32,
        true_y: i32,
        false_y: i32,
    },
    YAbove {
        y: i32,
        multiplier: i32,
        add_stone_depth: bool,
    },
    Water {
        offset: i32,
        multiplier: i32,
        add_stone_depth: bool,
    },
    StoneDepth {
        offset: i32,
        add_surface_depth: bool,
        secondary_range: i32,
        ceiling: bool,
    },
    Steep,
    Hole,
    AbovePreliminarySurface,
    Not(u32),
}

#[derive(Debug, Clone)]
struct Vein {
    density: usize,
    richness: usize,
    gap: Point,
    filler: Block,
    ore: Block,
    raw_ore: Block,
    raw_ore_chance: f64,
}

#[derive(Debug, Clone)]
struct GradientSlot {
    name: &'static str,
    random: XoroshiroPositional,
}

#[derive(Debug, Clone)]
pub struct SurfaceSystem {
    nodes: Vec<Node>,
    children: Vec<u32>,
    conds: Vec<Cond>,
    root: u32,
    noises: Vec<Noise>,
    gradients: Vec<GradientSlot>,
    veins: Vec<Vein>,
    vein_fields: Option<Instance>,
    vein_window: (i32, i32),
    surface: Noise,
    secondary: Noise,
    random: XoroshiroPositional,
    ore_random: XoroshiroPositional,
    bands: Bands,
    min_y: i32,
}

struct Builder {
    nodes: Vec<Node>,
    children: Vec<u32>,
    conds: Vec<Cond>,
    cond_keys: Vec<Condition>,
    noises: Vec<&'static str>,
    gradients: Vec<&'static str>,
    veins: Vec<OreVein>,
    min_y: i32,
    height: i32,
}

fn biome_index(biome: Biome) -> Option<u32> {
    BIOMES
        .iter()
        .position(|b| *b == biome)
        .and_then(|i| u32::try_from(i).ok())
        .filter(|i| *i < 128)
}

impl Builder {
    fn push(&mut self, node: Node) -> Result<u32, VanillaError> {
        if self.nodes.len() >= MAX_RULE_NODES {
            return Err(VanillaError::Rules("too many material rule nodes"));
        }
        self.nodes.push(node);
        Ok((self.nodes.len() - 1) as u32)
    }

    fn slot(list: &mut Vec<&'static str>, name: &'static str) -> u32 {
        match list.iter().position(|n| *n == name) {
            Some(i) => i as u32,
            None => {
                list.push(name);
                (list.len() - 1) as u32
            }
        }
    }

    fn condition(&mut self, condition: &Condition) -> Result<u32, VanillaError> {
        if let Some(i) = self.cond_keys.iter().position(|c| c == condition) {
            return Ok(i as u32);
        }
        let compiled = match condition {
            Condition::Biome(biomes) => {
                let mut mask = 0u128;
                for biome in biomes {
                    let index = biome_index(*biome)
                        .ok_or(VanillaError::Rules("unknown biome in a rule"))?;
                    mask |= 1u128 << index;
                }
                Cond::Biome(mask)
            }
            Condition::NoiseThreshold {
                noise,
                min,
                max,
                is_3d,
            } => Cond::Noise {
                slot: Self::slot(&mut self.noises, noise),
                min: *min,
                max: *max,
                is_3d: *is_3d,
            },
            Condition::VerticalGradient {
                random,
                true_at_and_below,
                false_at_and_above,
            } => Cond::Gradient {
                slot: Self::slot(&mut self.gradients, random),
                true_y: true_at_and_below.resolve(self.min_y, self.height),
                false_y: false_at_and_above.resolve(self.min_y, self.height),
            },
            Condition::YAbove {
                anchor,
                surface_depth_multiplier,
                add_stone_depth,
            } => Cond::YAbove {
                y: anchor.resolve(self.min_y, self.height),
                multiplier: *surface_depth_multiplier,
                add_stone_depth: *add_stone_depth,
            },
            Condition::Water {
                offset,
                surface_depth_multiplier,
                add_stone_depth,
            } => Cond::Water {
                offset: *offset,
                multiplier: *surface_depth_multiplier,
                add_stone_depth: *add_stone_depth,
            },
            Condition::StoneDepth {
                offset,
                add_surface_depth,
                secondary_depth_range,
                surface,
            } => Cond::StoneDepth {
                offset: *offset,
                add_surface_depth: *add_surface_depth,
                secondary_range: *secondary_depth_range,
                ceiling: *surface == Surface::Ceiling,
            },
            Condition::Steep => Cond::Steep,
            Condition::Hole => Cond::Hole,
            Condition::AbovePreliminarySurface => Cond::AbovePreliminarySurface,
            Condition::Not(inner) => Cond::Not(self.condition(inner)?),
        };
        if self.conds.len() >= MAX_RULE_NODES {
            return Err(VanillaError::Rules("too many material conditions"));
        }
        self.conds.push(compiled);
        self.cond_keys.push(condition.clone());
        Ok((self.conds.len() - 1) as u32)
    }

    fn rule(&mut self, rule: &Rule, depth: usize) -> Result<u32, VanillaError> {
        if depth > 64 {
            return Err(VanillaError::Rules("material rules nested too deep"));
        }
        match rule {
            Rule::Block(block) => self.push(Node::Block(*block)),
            Rule::Bandlands => self.push(Node::Bandlands),
            Rule::Sequence(rules) => {
                let mut ids = Vec::with_capacity(rules.len());
                for r in rules {
                    ids.push(self.rule(r, depth + 1)?);
                }
                let start = self.children.len() as u32;
                self.children.extend(ids);
                self.push(Node::Sequence {
                    start,
                    len: rules.len() as u32,
                })
            }
            Rule::Condition(condition, then) => {
                let condition = self.condition(condition)?;
                let then = self.rule(then, depth + 1)?;
                self.push(Node::Condition { condition, then })
            }
            Rule::OreVein(vein) => {
                self.veins.push((**vein).clone());
                self.push(Node::OreVein((self.veins.len() - 1) as u32))
            }
        }
    }
}

fn vein_window(function: &F, min_y: i32, max_y: i32) -> (i32, i32) {
    if let F::RangeChoice {
        input,
        min_inclusive,
        max_exclusive,
        when_out_of_range,
        ..
    } = function
        && matches!(**input, F::Named(crate::vanilla::Name::Y))
        && matches!(**when_out_of_range, F::Constant(v) if v <= 0.0)
    {
        let low = min_inclusive.ceil().max(f64::from(min_y)) as i32;
        let high = max_exclusive.ceil().min(f64::from(max_y + 1)) as i32;
        return (low, high.max(low));
    }
    (min_y, max_y + 1)
}

impl SurfaceSystem {
    pub fn new(
        rule: &Rule,
        precision: Precision,
        seed: i64,
        min_y: i32,
        height: i32,
    ) -> Result<Self, VanillaError> {
        let mut builder = Builder {
            nodes: Vec::new(),
            children: Vec::new(),
            conds: Vec::new(),
            cond_keys: Vec::new(),
            noises: Vec::new(),
            gradients: Vec::new(),
            veins: Vec::new(),
            min_y,
            height,
        };
        let root = builder.rule(rule, 0)?;
        let random = Xoroshiro::from_seed(seed).fork_positional();
        let mut fields: Vec<&F> = Vec::new();
        let mut window: Option<(i32, i32)> = None;
        let mut veins = Vec::new();
        for vein in &builder.veins {
            let density = fields.len();
            fields.push(&vein.density);
            let richness = fields.len();
            fields.push(&vein.richness);
            let (low, high) = vein_window(&vein.density, min_y, min_y + height - 1);
            window = Some(match window {
                Some((a, b)) => (a.min(low), b.max(high)),
                None => (low, high),
            });
            veins.push(Vein {
                density,
                richness,
                gap: Point::new(&vein.filler_gap, precision, seed)?,
                filler: vein.filler,
                ore: vein.ore,
                raw_ore: vein.raw_ore,
                raw_ore_chance: vein.raw_ore_chance,
            });
        }
        let vein_fields = if fields.is_empty() {
            None
        } else {
            Some(Instance::new(compile(&fields, precision)?, seed))
        };
        let noises = builder
            .noises
            .iter()
            .map(|name| Noise::new(seed, name, precision))
            .collect::<Result<Vec<_>, VanillaError>>()?;
        let gradients = builder
            .gradients
            .iter()
            .map(|name| GradientSlot {
                name,
                random: random.from_hash_of(name).fork_positional(),
            })
            .collect();
        Ok(Self {
            nodes: builder.nodes,
            children: builder.children,
            conds: builder.conds,
            root,
            noises,
            gradients,
            veins,
            vein_fields,
            vein_window: window.unwrap_or((min_y, min_y)),
            surface: Noise::new(seed, SURFACE_NOISE, precision)?,
            secondary: Noise::new(seed, SECONDARY_NOISE, precision)?,
            random,
            ore_random: random.from_hash_of(ORE_RANDOM).fork_positional(),
            bands: Bands::new(seed, precision)?,
            min_y,
        })
    }

    pub fn reseeded(&self, seed: i64) -> Self {
        let random = Xoroshiro::from_seed(seed).fork_positional();
        Self {
            noises: self.noises.iter().map(|n| n.reseeded(seed)).collect(),
            gradients: self
                .gradients
                .iter()
                .map(|g| GradientSlot {
                    name: g.name,
                    random: random.from_hash_of(g.name).fork_positional(),
                })
                .collect(),
            veins: self
                .veins
                .iter()
                .map(|v| Vein {
                    gap: v.gap.reseeded(seed),
                    ..v.clone()
                })
                .collect(),
            vein_fields: self
                .vein_fields
                .as_ref()
                .map(|i| Instance::new(i.program().clone(), seed)),
            surface: self.surface.reseeded(seed),
            secondary: self.secondary.reseeded(seed),
            random,
            ore_random: random.from_hash_of(ORE_RANDOM).fork_positional(),
            bands: self.bands.reseeded(seed),
            ..self.clone()
        }
    }

    pub fn surface_depth(&self, x: i32, z: i32) -> i32 {
        let noise = self.surface.sample(f64::from(x), 0.0, f64::from(z));
        let offset = self.random.at(x, 0, z).next_double() * 0.25;
        floor_int(noise * 2.75 + 3.0 + offset)
    }

    pub fn bands(&self) -> &Bands {
        &self.bands
    }

    pub fn vein_window(&self) -> (i32, i32) {
        self.vein_window
    }

    pub fn run_veins(
        &self,
        evaluator: &mut Evaluator,
        origin: [i32; 2],
    ) -> Result<Option<VeinFields>, VanillaError> {
        let Some(instance) = &self.vein_fields else {
            return Ok(None);
        };
        let (low, high) = self.vein_window;
        if high <= low {
            return Ok(None);
        }
        let count = u32::try_from(high - low).unwrap_or(1);
        let grid = Grid::new([origin[0], low, origin[1]], [1, 1, 1], [16, count, 16])
            .map_err(|_| VanillaError::Rules("vein window outside the generation limits"))?;
        evaluator
            .run(instance, &grid)
            .map_err(|_| VanillaError::Rules("vein evaluation failed"))?;
        let mut values = Vec::new();
        for i in 0..self.veins.len() * 2 {
            values.extend_from_slice(evaluator.output(i).unwrap_or(&[]));
        }
        Ok(Some(VeinFields {
            low,
            count: count as usize,
            lanes: grid.lanes(),
            values,
        }))
    }

    pub fn column<'a>(&'a self, ctx: ColumnContext<'a>) -> Column<'a> {
        Column {
            system: self,
            ctx,
            secondary: None,
            noise2d: Vec::new(),
            noise3d: Vec::new(),
            band_offset: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct VeinFields {
    low: i32,
    count: usize,
    lanes: usize,
    values: Vec<f64>,
}

impl VeinFields {
    fn get(&self, field: usize, lx: usize, y: i32, lz: usize) -> Option<f64> {
        let level = usize::try_from(y - self.low)
            .ok()
            .filter(|l| *l < self.count)?;
        self.values
            .get(field * self.lanes + (lx * 16 + lz) * self.count + level)
            .copied()
    }
}

pub struct ColumnContext<'a> {
    pub x: i32,
    pub z: i32,
    pub lx: usize,
    pub lz: usize,
    pub surface_depth: i32,
    pub min_surface_level: i32,
    pub steep: bool,
    pub biomes: &'a [Biome],
    pub quarts_y: usize,
    pub veins: Option<&'a VeinFields>,
    pub evaluator: &'a mut Evaluator,
}

pub struct Column<'a> {
    system: &'a SurfaceSystem,
    ctx: ColumnContext<'a>,
    secondary: Option<f64>,
    noise2d: Vec<Option<f64>>,
    noise3d: Vec<Option<(i32, f64)>>,
    band_offset: Option<i32>,
}

#[derive(Debug, Clone, Copy)]
pub struct BlockContext {
    pub y: i32,
    pub stone_above: i32,
    pub stone_below: i32,
    pub water_height: Option<i32>,
}

impl Column<'_> {
    pub fn apply(&mut self, block: BlockContext) -> Option<Block> {
        self.rule(self.system.root, &block, 0)
    }

    fn rule(&mut self, index: u32, block: &BlockContext, depth: usize) -> Option<Block> {
        if depth > 64 {
            return None;
        }
        match *self.system.nodes.get(index as usize)? {
            Node::Block(b) => Some(b),
            Node::Bandlands => Some(self.band(block.y)),
            Node::OreVein(vein) => self.vein(vein as usize, block.y),
            Node::Condition { condition, then } => {
                if self.condition(condition, block, 0) {
                    self.rule(then, block, depth + 1)
                } else {
                    None
                }
            }
            Node::Sequence { start, len } => {
                for i in start..start + len {
                    let child = *self.system.children.get(i as usize)?;
                    if let Some(result) = self.rule(child, block, depth + 1) {
                        return Some(result);
                    }
                }
                None
            }
        }
    }

    fn biome(&self, y: i32) -> Option<Biome> {
        let level = usize::try_from((y - self.system.min_y) >> 2).ok()?;
        let index = ((self.ctx.lx >> 2) * 4 + (self.ctx.lz >> 2)) * self.ctx.quarts_y
            + level.min(self.ctx.quarts_y.saturating_sub(1));
        self.ctx.biomes.get(index).copied()
    }

    fn secondary(&mut self) -> f64 {
        if let Some(v) = self.secondary {
            return v;
        }
        let v = self
            .system
            .secondary
            .sample(f64::from(self.ctx.x), 0.0, f64::from(self.ctx.z));
        self.secondary = Some(v);
        v
    }

    fn noise_value(&mut self, slot: u32, is_3d: bool, y: i32) -> f64 {
        let slot = slot as usize;
        let Some(noise) = self.system.noises.get(slot) else {
            return 0.0;
        };
        let (x, z) = (f64::from(self.ctx.x), f64::from(self.ctx.z));
        if is_3d {
            if self.noise3d.len() <= slot {
                self.noise3d.resize(slot + 1, None);
            }
            if let Some(Some((cached_y, v))) = self.noise3d.get(slot)
                && *cached_y == y
            {
                return *v;
            }
            let v = noise.sample(x, f64::from(y), z);
            if let Some(entry) = self.noise3d.get_mut(slot) {
                *entry = Some((y, v));
            }
            v
        } else {
            if self.noise2d.len() <= slot {
                self.noise2d.resize(slot + 1, None);
            }
            if let Some(Some(v)) = self.noise2d.get(slot) {
                return *v;
            }
            let v = noise.sample(x, 0.0, z);
            if let Some(entry) = self.noise2d.get_mut(slot) {
                *entry = Some(v);
            }
            v
        }
    }

    fn condition(&mut self, index: u32, block: &BlockContext, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        let Some(cond) = self.system.conds.get(index as usize).copied() else {
            return false;
        };
        let surface_depth = self.ctx.surface_depth;
        match cond {
            Cond::Biome(mask) => self
                .biome(block.y)
                .and_then(biome_index)
                .is_some_and(|i| mask & (1u128 << i) != 0),
            Cond::Noise {
                slot,
                min,
                max,
                is_3d,
            } => {
                let v = self.noise_value(slot, is_3d, block.y);
                min <= v && v <= max
            }
            Cond::Gradient {
                slot,
                true_y,
                false_y,
            } => {
                if block.y <= true_y {
                    return true;
                }
                if block.y >= false_y {
                    return false;
                }
                let probability = f64::from(false_y - block.y) / f64::from(false_y - true_y);
                self.system.gradients.get(slot as usize).is_some_and(|g| {
                    f64::from(g.random.at(self.ctx.x, block.y, self.ctx.z).next_float())
                        < probability
                })
            }
            Cond::YAbove {
                y,
                multiplier,
                add_stone_depth,
            } => {
                let stone = if add_stone_depth {
                    block.stone_above
                } else {
                    0
                };
                block.y + stone >= y + surface_depth * multiplier
            }
            Cond::Water {
                offset,
                multiplier,
                add_stone_depth,
            } => match block.water_height {
                None => true,
                Some(water) => {
                    let stone = if add_stone_depth {
                        block.stone_above
                    } else {
                        0
                    };
                    block.y + stone >= water + offset + surface_depth * multiplier
                }
            },
            Cond::StoneDepth {
                offset,
                add_surface_depth,
                secondary_range,
                ceiling,
            } => {
                let depth = if ceiling {
                    block.stone_below
                } else {
                    block.stone_above
                };
                let surface = if add_surface_depth { surface_depth } else { 0 };
                let secondary = if secondary_range == 0 {
                    0.0
                } else {
                    (self.secondary() + 1.0) / 2.0 * f64::from(secondary_range)
                };
                f64::from(depth) <= f64::from(1 + offset + surface) + secondary
            }
            Cond::Steep => self.ctx.steep,
            Cond::Hole => surface_depth <= 0,
            Cond::AbovePreliminarySurface => block.y >= self.ctx.min_surface_level,
            Cond::Not(inner) => !self.condition(inner, block, depth + 1),
        }
    }

    fn band(&mut self, y: i32) -> Block {
        let offset = match self.band_offset {
            Some(v) => v,
            None => {
                let v = self.system.bands.offset(self.ctx.x, self.ctx.z);
                self.band_offset = Some(v);
                v
            }
        };
        self.system.bands.at(y + offset)
    }

    fn vein(&mut self, vein: usize, y: i32) -> Option<Block> {
        let fields = self.ctx.veins?;
        let v = self.system.veins.get(vein)?;
        let density = fields.get(v.density, self.ctx.lx, y, self.ctx.lz)?;
        if density <= 0.0 {
            return None;
        }
        let mut random = self.system.ore_random.at(self.ctx.x, y, self.ctx.z);
        if f64::from(random.next_float()) > density {
            return None;
        }
        let richness = fields
            .get(v.richness, self.ctx.lx, y, self.ctx.lz)
            .unwrap_or(0.0);
        if f64::from(random.next_float()) < richness
            && v.gap.eval(self.ctx.evaluator, self.ctx.x, y, self.ctx.z) <= 0.0
        {
            return Some(if f64::from(random.next_float()) < v.raw_ore_chance {
                v.raw_ore
            } else {
                v.ore
            });
        }
        Some(v.filler)
    }
}
