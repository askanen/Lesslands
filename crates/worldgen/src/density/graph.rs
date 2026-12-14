use std::fmt;

use crate::noise::{BlendedParams, NoiseConfig};

pub const MAX_NODES: usize = 16_384;
pub const MAX_NOISES: usize = 1024;
pub const MAX_SPLINES: usize = 4096;
pub const MAX_SPLINE_POINTS: usize = 64;
pub const MAX_SPLINE_DEPTH: u32 = 16;
pub const MAX_NAME_LEN: usize = 256;
pub const MAX_SELECTS: usize = 1024;
pub const MAX_SELECT_ARMS: usize = 16;
pub const MAX_INTERPOLATION_CELL: i32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoiseId(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SplineId(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SelectId(u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    pub fn from_index(index: usize) -> Self {
        Self(u32::try_from(index).unwrap_or(u32::MAX))
    }
}

impl NoiseId {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    pub fn from_index(index: usize) -> Self {
        Self(u32::try_from(index).unwrap_or(u32::MAX))
    }
}

impl SplineId {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    pub fn from_index(index: usize) -> Self {
        Self(u32::try_from(index).unwrap_or(u32::MAX))
    }
}

impl SelectId {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    pub fn from_index(index: usize) -> Self {
        Self(u32::try_from(index).unwrap_or(u32::MAX))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Abs,
    Square,
    Cube,
    HalfNegative,
    QuarterNegative,
    Squeeze,
    Negate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rarity {
    Type1,
    Type2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tiling {
    ClampToEdge,
    Repeat,
    MirroredRepeat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Interpolated,
    FlatCache,
    Cache2d,
    CacheOnce,
    CacheAllInCell,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Constant(f64),
    Noise {
        noise: NoiseId,
        xz_scale: f64,
        y_scale: f64,
    },
    ShiftedNoise {
        noise: NoiseId,
        xz_scale: f64,
        y_scale: f64,
        shift_x: NodeId,
        shift_y: NodeId,
        shift_z: NodeId,
    },
    ShiftA(NoiseId),
    ShiftB(NoiseId),
    Shift(NoiseId),
    OldBlendedNoise(BlendedParams),
    LayeredBlendedNoise(BlendedParams),
    YClampedGradient {
        from_y: i32,
        to_y: i32,
        from_value: f64,
        to_value: f64,
    },
    Gradient {
        axis: Axis,
        tiling: Tiling,
        from: i32,
        to: i32,
        from_value: f64,
        to_value: f64,
    },
    Binary {
        op: BinaryOp,
        a: NodeId,
        b: NodeId,
    },
    Lerp {
        alpha: NodeId,
        first: NodeId,
        second: NodeId,
    },
    Select(SelectId),
    Interpolate {
        input: NodeId,
        cell_width: i32,
        cell_height: i32,
    },
    Unary {
        op: UnaryOp,
        input: NodeId,
    },
    Clamp {
        input: NodeId,
        min: f64,
        max: f64,
    },
    RangeChoice {
        input: NodeId,
        min_inclusive: f64,
        max_exclusive: f64,
        when_in_range: NodeId,
        when_out_of_range: NodeId,
    },
    Spline(SplineId),
    WeirdScaledSampler {
        input: NodeId,
        noise: NoiseId,
        rarity: Rarity,
    },
    Marker {
        kind: Marker,
        input: NodeId,
    },
    BlendAlpha,
    BlendOffset,
    Beardifier,
    BlendDensity(NodeId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SplineValue {
    Constant(f64),
    Spline(SplineId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplinePoint {
    pub location: f32,
    pub value: SplineValue,
    pub derivative: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spline {
    pub coordinate: NodeId,
    pub points: Vec<SplinePoint>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Select {
    pub input: NodeId,
    pub thresholds: Vec<f64>,
    pub functions: Vec<NodeId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NoiseDef {
    pub name: String,
    pub params: NoiseConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphError {
    TooManyNodes,
    TooManyNoises,
    TooManySplines,
    UnknownNode,
    UnknownNoise,
    UnknownSpline,
    NameTooLong,
    ConflictingNoise,
    NotFinite,
    NoSplinePoints,
    TooManySplinePoints,
    SplineTooDeep,
    InvalidBlendedNoise,
    TooManySelects,
    BadSelect,
    BadCellSize,
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooManyNodes => "too many density function nodes",
            Self::TooManyNoises => "too many noises",
            Self::TooManySplines => "too many splines",
            Self::UnknownNode => "reference to a node that does not exist yet",
            Self::UnknownNoise => "reference to an unknown noise",
            Self::UnknownSpline => "reference to a spline that does not exist yet",
            Self::NameTooLong => "noise name too long",
            Self::ConflictingNoise => "the same noise name with other parameters",
            Self::NotFinite => "a parameter is not finite",
            Self::NoSplinePoints => "a spline needs at least one point",
            Self::TooManySplinePoints => "too many spline points",
            Self::SplineTooDeep => "splines nested too deep",
            Self::InvalidBlendedNoise => "invalid old_blended_noise parameters",
            Self::TooManySelects => "too many interval selections",
            Self::BadSelect => {
                "an interval selection needs one more function than thresholds, at most 16"
            }
            Self::BadCellSize => "interpolation cell size out of range",
        })
    }
}

impl std::error::Error for GraphError {}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Graph {
    nodes: Vec<Node>,
    noises: Vec<NoiseDef>,
    splines: Vec<Spline>,
    spline_depth: Vec<u32>,
    selects: Vec<Select>,
}

fn finite(values: &[f64]) -> Result<(), GraphError> {
    if values.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(GraphError::NotFinite)
    }
}

impl Graph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.index())
    }

    pub fn noises(&self) -> &[NoiseDef] {
        &self.noises
    }

    pub fn noise(&self, id: NoiseId) -> Option<&NoiseDef> {
        self.noises.get(id.index())
    }

    pub fn splines(&self) -> &[Spline] {
        &self.splines
    }

    pub fn spline(&self, id: SplineId) -> Option<&Spline> {
        self.splines.get(id.index())
    }

    pub fn selects(&self) -> &[Select] {
        &self.selects
    }

    pub fn select(&self, id: SelectId) -> Option<&Select> {
        self.selects.get(id.index())
    }

    pub fn add_select(
        &mut self,
        input: NodeId,
        thresholds: Vec<f64>,
        functions: Vec<NodeId>,
    ) -> Result<SelectId, GraphError> {
        self.check_node(input)?;
        if functions.len() != thresholds.len() + 1 || functions.len() > MAX_SELECT_ARMS {
            return Err(GraphError::BadSelect);
        }
        for function in &functions {
            self.check_node(*function)?;
        }
        finite(&thresholds)?;
        if self.selects.len() >= MAX_SELECTS {
            return Err(GraphError::TooManySelects);
        }
        self.selects.push(Select {
            input,
            thresholds,
            functions,
        });
        Ok(SelectId(self.selects.len() as u32 - 1))
    }

    pub fn add_noise(
        &mut self,
        name: &str,
        params: impl Into<NoiseConfig>,
    ) -> Result<NoiseId, GraphError> {
        let params = params.into();
        if name.len() > MAX_NAME_LEN {
            return Err(GraphError::NameTooLong);
        }
        if let Some(index) = self.noises.iter().position(|n| n.name == name) {
            let existing = self.noises.get(index).ok_or(GraphError::UnknownNoise)?;
            return if existing.params == params {
                Ok(NoiseId(index as u32))
            } else {
                Err(GraphError::ConflictingNoise)
            };
        }
        if self.noises.len() >= MAX_NOISES {
            return Err(GraphError::TooManyNoises);
        }
        self.noises.push(NoiseDef {
            name: name.to_owned(),
            params,
        });
        Ok(NoiseId(self.noises.len() as u32 - 1))
    }

    pub fn noise_id(&self, name: &str) -> Option<NoiseId> {
        self.noises
            .iter()
            .position(|n| n.name == name)
            .map(|i| NoiseId(i as u32))
    }

    pub fn add_spline(
        &mut self,
        coordinate: NodeId,
        points: Vec<SplinePoint>,
    ) -> Result<SplineId, GraphError> {
        self.check_node(coordinate)?;
        if points.is_empty() {
            return Err(GraphError::NoSplinePoints);
        }
        if points.len() > MAX_SPLINE_POINTS {
            return Err(GraphError::TooManySplinePoints);
        }
        if self.splines.len() >= MAX_SPLINES {
            return Err(GraphError::TooManySplines);
        }
        let mut depth = 1;
        for point in &points {
            if !point.location.is_finite() || !point.derivative.is_finite() {
                return Err(GraphError::NotFinite);
            }
            match point.value {
                SplineValue::Constant(value) => finite(&[value])?,
                SplineValue::Spline(inner) => {
                    let inner_depth = self
                        .spline_depth
                        .get(inner.index())
                        .copied()
                        .ok_or(GraphError::UnknownSpline)?;
                    depth = depth.max(inner_depth + 1);
                }
            }
        }
        if depth > MAX_SPLINE_DEPTH {
            return Err(GraphError::SplineTooDeep);
        }
        self.splines.push(Spline { coordinate, points });
        self.spline_depth.push(depth);
        Ok(SplineId(self.splines.len() as u32 - 1))
    }

    pub fn push(&mut self, node: Node) -> Result<NodeId, GraphError> {
        if self.nodes.len() >= MAX_NODES {
            return Err(GraphError::TooManyNodes);
        }
        self.validate(&node)?;
        self.nodes.push(node);
        Ok(NodeId(self.nodes.len() as u32 - 1))
    }

    fn check_node(&self, id: NodeId) -> Result<(), GraphError> {
        if id.index() < self.nodes.len() {
            Ok(())
        } else {
            Err(GraphError::UnknownNode)
        }
    }

    fn check_noise(&self, id: NoiseId) -> Result<(), GraphError> {
        if id.index() < self.noises.len() {
            Ok(())
        } else {
            Err(GraphError::UnknownNoise)
        }
    }

    fn validate(&self, node: &Node) -> Result<(), GraphError> {
        match *node {
            Node::Constant(value) => finite(&[value]),
            Node::Noise {
                noise,
                xz_scale,
                y_scale,
            } => {
                self.check_noise(noise)?;
                finite(&[xz_scale, y_scale])
            }
            Node::ShiftedNoise {
                noise,
                xz_scale,
                y_scale,
                shift_x,
                shift_y,
                shift_z,
            } => {
                self.check_noise(noise)?;
                self.check_node(shift_x)?;
                self.check_node(shift_y)?;
                self.check_node(shift_z)?;
                finite(&[xz_scale, y_scale])
            }
            Node::ShiftA(noise) | Node::ShiftB(noise) | Node::Shift(noise) => {
                self.check_noise(noise)
            }
            Node::OldBlendedNoise(params) | Node::LayeredBlendedNoise(params) => {
                if params.is_valid() {
                    Ok(())
                } else {
                    Err(GraphError::InvalidBlendedNoise)
                }
            }
            Node::Gradient {
                from_value,
                to_value,
                ..
            } => finite(&[from_value, to_value]),
            Node::Lerp {
                alpha,
                first,
                second,
            } => {
                self.check_node(alpha)?;
                self.check_node(first)?;
                self.check_node(second)
            }
            Node::Select(id) => {
                if id.index() < self.selects.len() {
                    Ok(())
                } else {
                    Err(GraphError::BadSelect)
                }
            }
            Node::Interpolate {
                input,
                cell_width,
                cell_height,
            } => {
                self.check_node(input)?;
                if (1..=MAX_INTERPOLATION_CELL).contains(&cell_width)
                    && (1..=MAX_INTERPOLATION_CELL).contains(&cell_height)
                {
                    Ok(())
                } else {
                    Err(GraphError::BadCellSize)
                }
            }
            Node::YClampedGradient {
                from_value,
                to_value,
                ..
            } => finite(&[from_value, to_value]),
            Node::Binary { a, b, .. } => {
                self.check_node(a)?;
                self.check_node(b)
            }
            Node::Unary { input, .. } | Node::Marker { input, .. } | Node::BlendDensity(input) => {
                self.check_node(input)
            }
            Node::Clamp { input, min, max } => {
                self.check_node(input)?;
                finite(&[min, max])
            }
            Node::RangeChoice {
                input,
                min_inclusive,
                max_exclusive,
                when_in_range,
                when_out_of_range,
            } => {
                self.check_node(input)?;
                self.check_node(when_in_range)?;
                self.check_node(when_out_of_range)?;
                finite(&[min_inclusive, max_exclusive])
            }
            Node::Spline(id) => {
                if id.index() < self.splines.len() {
                    Ok(())
                } else {
                    Err(GraphError::UnknownSpline)
                }
            }
            Node::WeirdScaledSampler { input, noise, .. } => {
                self.check_node(input)?;
                self.check_noise(noise)
            }
            Node::BlendAlpha | Node::BlendOffset | Node::Beardifier => Ok(()),
        }
    }

    pub fn constant(&mut self, value: f64) -> Result<NodeId, GraphError> {
        self.push(Node::Constant(value))
    }

    pub fn binary(&mut self, op: BinaryOp, a: NodeId, b: NodeId) -> Result<NodeId, GraphError> {
        self.push(Node::Binary { op, a, b })
    }

    pub fn unary(&mut self, op: UnaryOp, input: NodeId) -> Result<NodeId, GraphError> {
        self.push(Node::Unary { op, input })
    }

    pub fn marker(&mut self, kind: Marker, input: NodeId) -> Result<NodeId, GraphError> {
        self.push(Node::Marker { kind, input })
    }
}
