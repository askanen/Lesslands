pub mod aquifer;
pub mod biomes;
pub mod carvers;
pub mod dsl;
pub mod features;
mod generator;
pub mod noises;
pub mod placement;
pub mod router;
pub mod settings;
pub mod surface_bedrock;
pub mod surface_noises;
pub mod surface_rules;

use crate::climate::{Coord, DIMENSIONS, Param, Space, Tree, TreeError, Warm, quantize};
use crate::density::{Graph, GraphError, NodeId, Options, Precision, Program, SplineRounding};

pub use biomes::Biome;
pub use generator::{
    QUARTS_Y, SPAWN_SEARCH_CHUNKS, VanillaError, VanillaGenerator, all_bedrock_biomes,
    bedrock_biome,
};
pub use router::{Name, ROUTER};
pub use settings::{NoiseSettings, OVERWORLD};

pub const JAVA_VERSION: &str = "26.3";

pub const CLIMATE: [Name; 6] = [
    ROUTER.temperature,
    ROUTER.vegetation,
    ROUTER.continents,
    ROUTER.erosion,
    ROUTER.depth,
    ROUTER.ridges,
];

#[derive(Debug, Clone)]
pub struct Overworld {
    graph: Graph,
    named: Vec<(Name, NodeId)>,
}

impl Overworld {
    pub fn new() -> Result<Self, GraphError> {
        let mut lowering = dsl::Lowering::new();
        let mut named = Vec::new();
        for (name, function) in router::definitions() {
            named.push((name, lowering.define(name, &function)?));
        }
        Ok(Self {
            graph: lowering.finish(),
            named,
        })
    }

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    pub fn node(&self, name: Name) -> Option<NodeId> {
        self.named
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, id)| *id)
    }

    pub fn nodes(&self, names: &[Name]) -> Result<Vec<NodeId>, GraphError> {
        names
            .iter()
            .map(|n| self.node(*n).ok_or(GraphError::UnknownNode))
            .collect()
    }

    pub fn compile(&self, names: &[Name], precision: Precision) -> Result<Program, VanillaError> {
        let roots = self.nodes(names).map_err(VanillaError::Graph)?;
        Program::compile(&self.graph, &roots, options(precision)).map_err(VanillaError::Compile)
    }
}

pub fn options(precision: Precision) -> Options {
    Options {
        cell_width: OVERWORLD.cell_width,
        cell_height: OVERWORLD.cell_height,
        rounding: match precision {
            Precision::Double => SplineRounding::Deepslate,
            Precision::Single => SplineRounding::Single,
        },
        precision,
    }
}

fn spaces<T: Coord>(convert: impl Fn(f64) -> T) -> Vec<(Space<T>, Biome)> {
    let range = |(min, max): (f64, f64)| Param::new(convert(min), convert(max));
    let table = |table: &[(f64, f64)], index: u8| {
        table
            .get(usize::from(index))
            .map_or(Param::point(convert(0.0)), |r| range(*r))
    };
    let mut out = Vec::with_capacity(biomes::SURFACE.len() * 2 + biomes::CAVES.len());
    for &[t, h, c, e, w, b] in biomes::SURFACE.iter() {
        let Some(biome) = biomes::BIOMES.get(usize::from(b)).copied() else {
            continue;
        };
        for depth in biomes::SURFACE_DEPTHS {
            let space: Space<T> = [
                table(&biomes::TEMPERATURE, t),
                table(&biomes::HUMIDITY, h),
                table(&biomes::CONTINENTALNESS, c),
                table(&biomes::EROSION, e),
                Param::point(convert(depth)),
                table(&biomes::WEIRDNESS, w),
                Param::point(convert(0.0)),
            ];
            out.push((space, biome));
        }
    }
    for cave in biomes::CAVES {
        let [t, h, c, e, d, w] = cave.ranges;
        out.push((
            [
                range(t),
                range(h),
                range(c),
                range(e),
                range(d),
                range(w),
                Param::point(convert(0.0)),
            ],
            cave.biome,
        ));
    }
    out
}

#[derive(Debug, Clone)]
pub struct BiomeList<T> {
    tree: Tree<T>,
    biomes: Vec<Biome>,
}

impl<T: Coord> BiomeList<T> {
    fn from_entries(entries: Vec<(Space<T>, Biome)>) -> Result<Self, TreeError> {
        let points: Vec<Space<T>> = entries.iter().map(|(s, _)| *s).collect();
        Ok(Self {
            tree: Tree::new(&points)?,
            biomes: entries.into_iter().map(|(_, b)| b).collect(),
        })
    }

    pub fn len(&self) -> usize {
        self.biomes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.biomes.is_empty()
    }

    pub fn find(&self, target: &[T; DIMENSIONS], warm: &mut Warm) -> Biome {
        let index = self.tree.search(target, warm);
        self.biomes.get(index).copied().unwrap_or(Biome::Plains)
    }
}

impl BiomeList<i64> {
    pub fn quantized() -> Result<Self, TreeError> {
        Self::from_entries(spaces(|v| quantize(v as f32)))
    }

    pub fn target(climate: [f64; 6]) -> [i64; DIMENSIONS] {
        let [t, h, c, e, d, w] = climate.map(|v| quantize(v as f32));
        [t, h, c, e, d, w, 0]
    }
}

impl BiomeList<f64> {
    pub fn unquantized() -> Result<Self, TreeError> {
        Self::from_entries(spaces(|v| v))
    }

    pub fn target(climate: [f64; 6]) -> [f64; DIMENSIONS] {
        let [t, h, c, e, d, w] = climate;
        [t, h, c, e, d, w, 0.0]
    }
}
