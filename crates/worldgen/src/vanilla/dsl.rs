use crate::density::{
    Axis, BinaryOp, Graph, GraphError, Marker, Node, NodeId, SplinePoint, SplineValue, Tiling,
    UnaryOp,
};
use crate::noise::BlendedParams;

use super::router::Name;
use super::{noises, surface_noises};
use crate::noise::FbmParams;

#[derive(Debug, Clone, PartialEq)]
pub enum F {
    Named(Name),
    Constant(f64),
    Noise {
        noise: &'static str,
        xz_scale: f64,
        y_scale: f64,
        shift: Option<Box<[F; 3]>>,
    },
    ShiftA(&'static str),
    ShiftB(&'static str),
    OldBlendedNoise(BlendedParams),
    Gradient {
        axis: Axis,
        from: i32,
        to: i32,
        from_value: f64,
        to_value: f64,
    },
    Binary(BinaryOp, Box<F>, Box<F>),
    Unary(UnaryOp, Box<F>),
    Clamp(Box<F>, f64, f64),
    RangeChoice {
        input: Box<F>,
        min_inclusive: f64,
        max_exclusive: f64,
        when_in_range: Box<F>,
        when_out_of_range: Box<F>,
    },
    Select {
        input: Box<F>,
        thresholds: Vec<f64>,
        functions: Vec<F>,
    },
    Lerp(Box<F>, Box<F>, Box<F>),
    Spline(Box<S>),
    Cache(Box<F>),
    Interpolated(i32, i32, Box<F>),
    BlendAlpha,
    BlendOffset,
    Beardifier,
    BlendDensity(Box<F>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct S {
    pub coordinate: F,
    pub points: Vec<P>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct P {
    pub location: f32,
    pub value: V,
    pub derivative: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum V {
    Constant(f64),
    Spline(Box<S>),
}

pub fn noise_params(name: &str) -> Option<FbmParams> {
    noises::params(name).or_else(|| surface_noises::params(name))
}

pub fn named(name: Name) -> F {
    F::Named(name)
}

pub fn c(value: f64) -> F {
    F::Constant(value)
}

pub fn noise(noise: &'static str, xz_scale: f64, y_scale: f64) -> F {
    F::Noise {
        noise,
        xz_scale,
        y_scale,
        shift: None,
    }
}

pub fn shifted_noise(noise: &'static str, xz_scale: f64, y_scale: f64, x: F, z: F) -> F {
    F::Noise {
        noise,
        xz_scale,
        y_scale,
        shift: Some(Box::new([x, c(0.0), z])),
    }
}

pub fn shift_a(noise: &'static str) -> F {
    F::ShiftA(noise)
}

pub fn shift_b(noise: &'static str) -> F {
    F::ShiftB(noise)
}

pub fn old_blended_noise(
    xz_scale: f64,
    y_scale: f64,
    xz_factor: f64,
    y_factor: f64,
    smear_scale_multiplier: f64,
) -> F {
    F::OldBlendedNoise(BlendedParams {
        xz_scale,
        y_scale,
        xz_factor,
        y_factor,
        smear_scale_multiplier,
    })
}

pub fn gradient(axis: Axis, from: i32, to: i32, from_value: f64, to_value: f64) -> F {
    F::Gradient {
        axis,
        from,
        to,
        from_value,
        to_value,
    }
}

fn binary(op: BinaryOp, a: F, b: F) -> F {
    F::Binary(op, Box::new(a), Box::new(b))
}

pub fn add(a: F, b: F) -> F {
    binary(BinaryOp::Add, a, b)
}

pub fn sub(a: F, b: F) -> F {
    binary(BinaryOp::Sub, a, b)
}

pub fn mul(a: F, b: F) -> F {
    binary(BinaryOp::Mul, a, b)
}

pub fn div(a: F, b: F) -> F {
    binary(BinaryOp::Div, a, b)
}

pub fn min(a: F, b: F) -> F {
    binary(BinaryOp::Min, a, b)
}

pub fn max(a: F, b: F) -> F {
    binary(BinaryOp::Max, a, b)
}

fn unary(op: UnaryOp, input: F) -> F {
    F::Unary(op, Box::new(input))
}

pub fn abs(input: F) -> F {
    unary(UnaryOp::Abs, input)
}

pub fn square(input: F) -> F {
    unary(UnaryOp::Square, input)
}

pub fn cube(input: F) -> F {
    unary(UnaryOp::Cube, input)
}

pub fn half_negative(input: F) -> F {
    unary(UnaryOp::HalfNegative, input)
}

pub fn quarter_negative(input: F) -> F {
    unary(UnaryOp::QuarterNegative, input)
}

pub fn squeeze(input: F) -> F {
    unary(UnaryOp::Squeeze, input)
}

pub fn negate(input: F) -> F {
    unary(UnaryOp::Negate, input)
}

pub fn clamp(input: F, min: f64, max: f64) -> F {
    F::Clamp(Box::new(input), min, max)
}

pub fn range_choice(
    input: F,
    min_inclusive: f64,
    max_exclusive: f64,
    when_in_range: F,
    when_out_of_range: F,
) -> F {
    F::RangeChoice {
        input: Box::new(input),
        min_inclusive,
        max_exclusive,
        when_in_range: Box::new(when_in_range),
        when_out_of_range: Box::new(when_out_of_range),
    }
}

pub fn interval_select(input: F, thresholds: &[f64], functions: Vec<F>) -> F {
    F::Select {
        input: Box::new(input),
        thresholds: thresholds.to_vec(),
        functions,
    }
}

pub fn lerp(alpha: F, first: F, second: F) -> F {
    F::Lerp(Box::new(alpha), Box::new(first), Box::new(second))
}

pub fn cache(input: F) -> F {
    F::Cache(Box::new(input))
}

pub fn interpolated(cell_width: i32, cell_height: i32, input: F) -> F {
    F::Interpolated(cell_width, cell_height, Box::new(input))
}

pub fn blend_alpha() -> F {
    F::BlendAlpha
}

pub fn blend_offset() -> F {
    F::BlendOffset
}

pub fn beardifier() -> F {
    F::Beardifier
}

pub fn blend_density(input: F) -> F {
    F::BlendDensity(Box::new(input))
}

pub fn spline(coordinate: F, points: Vec<P>) -> F {
    F::Spline(Box::new(S { coordinate, points }))
}

pub fn p(location: f32, value: V, derivative: f32) -> P {
    P {
        location,
        value,
        derivative,
    }
}

pub fn v(value: f64) -> V {
    V::Constant(value)
}

pub fn sp(coordinate: F, points: Vec<P>) -> V {
    V::Spline(Box::new(S { coordinate, points }))
}

pub struct Lowering {
    graph: Graph,
    named: Vec<(Name, NodeId)>,
}

impl Lowering {
    pub fn new() -> Self {
        Self {
            graph: Graph::new(),
            named: Vec::new(),
        }
    }

    pub fn finish(self) -> Graph {
        self.graph
    }

    pub fn named(&self, name: Name) -> Result<NodeId, GraphError> {
        self.named
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, id)| *id)
            .ok_or(GraphError::UnknownNode)
    }

    pub fn define(&mut self, name: Name, function: &F) -> Result<NodeId, GraphError> {
        let id = self.lower(function)?;
        self.named.push((name, id));
        Ok(id)
    }

    fn push(&mut self, node: Node) -> Result<NodeId, GraphError> {
        let shared = !matches!(node, Node::Spline(_) | Node::Select(_));
        if shared && let Some(index) = self.graph.nodes().iter().position(|n| *n == node) {
            return Ok(NodeId::from_index(index));
        }
        self.graph.push(node)
    }

    fn noise_id(&mut self, name: &'static str) -> Result<crate::density::NoiseId, GraphError> {
        if let Some(id) = self.graph.noise_id(name) {
            return Ok(id);
        }
        let params = noise_params(name).ok_or(GraphError::UnknownNoise)?;
        self.graph.add_noise(name, params)
    }

    pub fn lower(&mut self, function: &F) -> Result<NodeId, GraphError> {
        let node = match function {
            F::Named(name) => return self.named(*name),
            F::Constant(value) => Node::Constant(*value),
            F::Noise {
                noise,
                xz_scale,
                y_scale,
                shift,
            } => {
                let id = self.noise_id(noise)?;
                match shift {
                    None => Node::Noise {
                        noise: id,
                        xz_scale: *xz_scale,
                        y_scale: *y_scale,
                    },
                    Some(shift) => {
                        let [x, y, z] = shift.as_ref();
                        Node::ShiftedNoise {
                            noise: id,
                            xz_scale: *xz_scale,
                            y_scale: *y_scale,
                            shift_x: self.lower(x)?,
                            shift_y: self.lower(y)?,
                            shift_z: self.lower(z)?,
                        }
                    }
                }
            }
            F::ShiftA(noise) => Node::ShiftA(self.noise_id(noise)?),
            F::ShiftB(noise) => Node::ShiftB(self.noise_id(noise)?),
            F::OldBlendedNoise(params) => Node::LayeredBlendedNoise(*params),
            F::Gradient {
                axis,
                from,
                to,
                from_value,
                to_value,
            } => Node::Gradient {
                axis: *axis,
                tiling: Tiling::ClampToEdge,
                from: *from,
                to: *to,
                from_value: *from_value,
                to_value: *to_value,
            },
            F::Binary(op, a, b) => Node::Binary {
                op: *op,
                a: self.lower(a)?,
                b: self.lower(b)?,
            },
            F::Unary(op, input) => Node::Unary {
                op: *op,
                input: self.lower(input)?,
            },
            F::Clamp(input, min, max) => Node::Clamp {
                input: self.lower(input)?,
                min: *min,
                max: *max,
            },
            F::RangeChoice {
                input,
                min_inclusive,
                max_exclusive,
                when_in_range,
                when_out_of_range,
            } => Node::RangeChoice {
                input: self.lower(input)?,
                min_inclusive: *min_inclusive,
                max_exclusive: *max_exclusive,
                when_in_range: self.lower(when_in_range)?,
                when_out_of_range: self.lower(when_out_of_range)?,
            },
            F::Select {
                input,
                thresholds,
                functions,
            } => {
                let input = self.lower(input)?;
                let functions = functions
                    .iter()
                    .map(|f| self.lower(f))
                    .collect::<Result<Vec<_>, _>>()?;
                Node::Select(
                    self.graph
                        .add_select(input, thresholds.clone(), functions)?,
                )
            }
            F::Lerp(alpha, first, second) => Node::Lerp {
                alpha: self.lower(alpha)?,
                first: self.lower(first)?,
                second: self.lower(second)?,
            },
            F::Spline(spline) => match self.spline(spline)? {
                SplineValue::Spline(id) => Node::Spline(id),
                SplineValue::Constant(value) => Node::Constant(value),
            },
            F::Cache(input) => Node::Marker {
                kind: Marker::CacheOnce,
                input: self.lower(input)?,
            },
            F::Interpolated(width, height, input) => Node::Interpolate {
                input: self.lower(input)?,
                cell_width: *width,
                cell_height: *height,
            },
            F::BlendAlpha => Node::BlendAlpha,
            F::BlendOffset => Node::BlendOffset,
            F::Beardifier => Node::Beardifier,
            F::BlendDensity(input) => Node::BlendDensity(self.lower(input)?),
        };
        self.push(node)
    }

    fn spline(&mut self, spline: &S) -> Result<SplineValue, GraphError> {
        let coordinate = self.lower(&spline.coordinate)?;
        let mut points = Vec::with_capacity(spline.points.len());
        for point in &spline.points {
            let value = match &point.value {
                V::Constant(value) => SplineValue::Constant(*value),
                V::Spline(inner) => self.spline(inner)?,
            };
            points.push(SplinePoint {
                location: point.location,
                value,
                derivative: point.derivative,
            });
        }
        Ok(SplineValue::Spline(
            self.graph.add_spline(coordinate, points)?,
        ))
    }
}

impl Default for Lowering {
    fn default() -> Self {
        Self::new()
    }
}
