mod bounds;
mod compile;
mod eval;
#[cfg(any(test, feature = "fuzzing"))]
pub mod fuzz;
mod graph;
mod grid;
mod spline;

pub use bounds::Bounds;
pub use compile::{
    CompileError, Domain, MAX_CELL_SIZE, MAX_PASSES, MAX_REGISTERS, MAX_ROOTS, Program,
};
pub use eval::{BATCH, EvalError, Evaluator, Instance, TERRAIN_NOISE};
pub use graph::{
    BinaryOp, Graph, GraphError, MAX_NAME_LEN, MAX_NODES, MAX_NOISES, MAX_SPLINE_DEPTH,
    MAX_SPLINE_POINTS, MAX_SPLINES, Marker, Node, NodeId, NoiseDef, NoiseId, Rarity, Spline,
    SplineId, SplinePoint, SplineValue, UnaryOp,
};
pub use grid::{Grid, GridError, MAX_LANES, MAX_STEP, XZ_LIMIT, Y_LIMIT};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplineRounding {
    #[default]
    Single,
    Deepslate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub cell_width: i32,
    pub cell_height: i32,
    pub rounding: SplineRounding,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            cell_width: 4,
            cell_height: 8,
            rounding: SplineRounding::Single,
        }
    }
}

pub fn bounds(graph: &Graph, rounding: SplineRounding) -> Vec<Bounds> {
    bounds::node_bounds(graph, rounding)
}
