use super::SplineRounding;
use super::graph::{BinaryOp, Graph, Node, Rarity, Spline, SplineValue, UnaryOp};
use super::spline::{apply_unary, rounded_constant};
use crate::math::{java_max, java_min, round32};
use crate::noise::layered_max_value;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: f64,
    pub max: f64,
}

impl Bounds {
    const fn new(min: f64, max: f64) -> Self {
        Self { min, max }
    }

    const fn symmetric(max: f64) -> Self {
        Self { min: -max, max }
    }

    const UNBOUNDED: Self = Self::new(f64::NEG_INFINITY, f64::INFINITY);
}

fn or_zero(value: f64) -> f64 {
    if value.is_nan() || value == 0.0 {
        0.0
    } else {
        value
    }
}

fn binary(op: BinaryOp, a: Bounds, b: Bounds) -> Bounds {
    match op {
        BinaryOp::Add => Bounds::new(a.min + b.min, a.max + b.max),
        BinaryOp::Sub => Bounds::new(a.min - b.max, a.max - b.min),
        BinaryOp::Div => Bounds::UNBOUNDED,
        BinaryOp::Mul => {
            let positive = a.min > 0.0 && b.min > 0.0;
            let negative = a.max < 0.0 && b.max < 0.0;
            let min = if positive {
                or_zero(a.min * b.min)
            } else if negative {
                or_zero(a.max * b.max)
            } else {
                java_min(or_zero(a.min * b.max), or_zero(b.min * a.max))
            };
            let max = if positive {
                or_zero(a.max * b.max)
            } else if negative {
                or_zero(a.min * b.min)
            } else {
                java_max(or_zero(a.min * b.min), or_zero(a.max * b.max))
            };
            Bounds::new(min, max)
        }
        BinaryOp::Min => Bounds::new(java_min(a.min, b.min), java_min(a.max, b.max)),
        BinaryOp::Max => Bounds::new(java_max(a.min, b.min), java_max(a.max, b.max)),
    }
}

fn unary(op: UnaryOp, input: Bounds) -> Bounds {
    let min = apply_unary(op, input.min);
    let max = apply_unary(op, input.max);
    match op {
        UnaryOp::Abs | UnaryOp::Square => Bounds::new(java_max(0.0, input.min), java_max(min, max)),
        UnaryOp::Negate => Bounds::new(max, min),
        _ => Bounds::new(min, max),
    }
}

pub fn node_bounds(graph: &Graph, rounding: SplineRounding) -> Vec<Bounds> {
    let mut bounds: Vec<Bounds> = Vec::with_capacity(graph.nodes().len());
    let mut splines: Vec<Option<Bounds>> = vec![None; graph.splines().len()];
    for node in graph.nodes() {
        let of = |id: super::NodeId| bounds.get(id.index()).copied().unwrap_or(Bounds::UNBOUNDED);
        let noise_max = |id: super::NoiseId| graph.noise(id).map_or(2.0, |n| n.params.max_value());
        let value = match *node {
            Node::Constant(v) => Bounds::new(v, v),
            Node::Noise { noise, .. } | Node::ShiftedNoise { noise, .. } => {
                Bounds::symmetric(noise_max(noise))
            }
            Node::ShiftA(noise) | Node::ShiftB(noise) | Node::Shift(noise) => {
                Bounds::symmetric(noise_max(noise) * 4.0)
            }
            Node::OldBlendedNoise(params) => Bounds::symmetric(params.max_value()),
            Node::LayeredBlendedNoise(params) => Bounds::symmetric(layered_max_value(&params)),
            Node::Gradient {
                from_value,
                to_value,
                ..
            } => Bounds::new(
                java_min(from_value, to_value),
                java_max(from_value, to_value),
            ),
            Node::Lerp { .. } => Bounds::UNBOUNDED,
            Node::Select(id) => graph.select(id).map_or(Bounds::UNBOUNDED, |select| {
                select
                    .functions
                    .iter()
                    .map(|f| of(*f))
                    .reduce(|a, b| Bounds::new(java_min(a.min, b.min), java_max(a.max, b.max)))
                    .unwrap_or(Bounds::UNBOUNDED)
            }),
            Node::Interpolate { input, .. } => of(input),
            Node::YClampedGradient {
                from_value,
                to_value,
                ..
            } => Bounds::new(
                java_min(from_value, to_value),
                java_max(from_value, to_value),
            ),
            Node::Binary { op, a, b } => binary(op, of(a), of(b)),
            Node::Unary { op, input } => unary(op, of(input)),
            Node::Clamp { min, max, .. } => Bounds::new(min, max),
            Node::RangeChoice {
                when_in_range,
                when_out_of_range,
                ..
            } => {
                let a = of(when_in_range);
                let b = of(when_out_of_range);
                Bounds::new(java_min(a.min, b.min), java_max(a.max, b.max))
            }
            Node::Spline(id) => spline_bounds(graph, id.index(), &bounds, &mut splines, rounding),
            Node::WeirdScaledSampler { rarity, .. } => match rarity {
                Rarity::Type1 => Bounds::new(0.0, 2.0),
                Rarity::Type2 => Bounds::new(0.0, 3.0),
            },
            Node::Marker { input, .. } => of(input),
            Node::BlendAlpha => Bounds::new(0.0, 1.0),
            Node::BlendOffset | Node::Beardifier | Node::BlendDensity(_) => Bounds::UNBOUNDED,
        };
        bounds.push(value);
    }
    bounds
}

fn value_bounds(
    graph: &Graph,
    value: SplineValue,
    nodes: &[Bounds],
    cache: &mut [Option<Bounds>],
    rounding: SplineRounding,
) -> Bounds {
    match value {
        SplineValue::Constant(v) => {
            let v = rounded_constant(v, rounding);
            Bounds::new(v, v)
        }
        SplineValue::Spline(id) => spline_bounds(graph, id.index(), nodes, cache, rounding),
    }
}

fn linear_extend(location: f64, point_location: f64, value: f64, derivative: f64) -> f64 {
    if derivative == 0.0 {
        value
    } else {
        round32(value + round32(derivative * round32(location - point_location)))
    }
}

fn spline_bounds(
    graph: &Graph,
    index: usize,
    nodes: &[Bounds],
    cache: &mut [Option<Bounds>],
    rounding: SplineRounding,
) -> Bounds {
    if let Some(Some(known)) = cache.get(index) {
        return *known;
    }
    let Some(spline) = graph.splines().get(index) else {
        return Bounds::UNBOUNDED;
    };
    let result = compute_spline_bounds(graph, spline, nodes, cache, rounding);
    if let Some(slot) = cache.get_mut(index) {
        *slot = Some(result);
    }
    result
}

fn compute_spline_bounds(
    graph: &Graph,
    spline: &Spline,
    nodes: &[Bounds],
    cache: &mut [Option<Bounds>],
    rounding: SplineRounding,
) -> Bounds {
    let coordinate = nodes
        .get(spline.coordinate.index())
        .copied()
        .unwrap_or(Bounds::UNBOUNDED);
    let (coordinate_min, coordinate_max) = match rounding {
        SplineRounding::Single => (round32(coordinate.min), round32(coordinate.max)),
        SplineRounding::Deepslate => (coordinate.min, coordinate.max),
    };
    let values: Vec<Bounds> = spline
        .points
        .iter()
        .map(|p| value_bounds(graph, p.value, nodes, cache, rounding))
        .collect();
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    if let (Some(first), Some(first_value)) = (spline.points.first(), values.first()) {
        let location = f64::from(first.location);
        if coordinate_min < location {
            let derivative = f64::from(first.derivative);
            let low = linear_extend(coordinate_min, location, first_value.min, derivative);
            let high = linear_extend(coordinate_min, location, first_value.max, derivative);
            min = java_min(min, java_min(low, high));
            max = java_max(max, java_max(low, high));
        }
    }
    if let (Some(last), Some(last_value)) = (spline.points.last(), values.last()) {
        let location = f64::from(last.location);
        if coordinate_max > location {
            let derivative = f64::from(last.derivative);
            let low = linear_extend(coordinate_max, location, last_value.min, derivative);
            let high = linear_extend(coordinate_max, location, last_value.max, derivative);
            min = java_min(min, java_min(low, high));
            max = java_max(max, java_max(low, high));
        }
    }
    for value in &values {
        min = java_min(min, value.min);
        max = java_max(max, value.max);
    }
    let pairs = spline.points.windows(2).zip(values.windows(2));
    for (points, bounds) in pairs {
        let (Some(left), Some(right), Some(left_bounds), Some(right_bounds)) =
            (points.first(), points.get(1), bounds.first(), bounds.get(1))
        else {
            continue;
        };
        let derivative_left = f64::from(left.derivative);
        let derivative_right = f64::from(right.derivative);
        if derivative_left == 0.0 && derivative_right == 0.0 {
            continue;
        }
        let delta = round32(f64::from(right.location) - f64::from(left.location));
        let value_delta_left = round32(derivative_left * delta);
        let value_delta_right = round32(derivative_right * delta);
        let min_value = java_min(left_bounds.min, right_bounds.min);
        let max_value = java_max(left_bounds.max, right_bounds.max);
        let min_delta_left =
            round32(round32(value_delta_left - right_bounds.max) + left_bounds.min);
        let max_delta_left =
            round32(round32(value_delta_left - right_bounds.min) + left_bounds.max);
        let min_delta_right =
            round32(round32(-value_delta_right + right_bounds.min) - left_bounds.max);
        let max_delta_right =
            round32(round32(-value_delta_right + right_bounds.max) - left_bounds.min);
        let min_delta = java_min(min_delta_left, min_delta_right);
        let max_delta = java_max(max_delta_left, max_delta_right);
        min = java_min(min, round32(min_value + round32(0.25 * min_delta)));
        max = java_max(max, round32(max_value + round32(0.25 * max_delta)));
    }
    Bounds::new(min, max)
}
