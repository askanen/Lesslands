use super::SplineRounding;
use super::graph::UnaryOp;
use crate::math::{clamp, round32};

pub fn apply_unary(op: UnaryOp, value: f64) -> f64 {
    match op {
        UnaryOp::Abs => value.abs(),
        UnaryOp::Square => value * value,
        UnaryOp::Cube => value * value * value,
        UnaryOp::HalfNegative => {
            if value > 0.0 {
                value
            } else {
                value * 0.5
            }
        }
        UnaryOp::QuarterNegative => {
            if value > 0.0 {
                value
            } else {
                value * 0.25
            }
        }
        UnaryOp::Squeeze => {
            let c = clamp(value, -1.0, 1.0);
            c / 2.0 - c * c * c / 24.0
        }
    }
}

pub fn rounded_constant(value: f64, rounding: SplineRounding) -> f64 {
    match rounding {
        SplineRounding::Single => round32(value),
        SplineRounding::Deepslate => value,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CompiledValue {
    Constant(f64),
    Spline(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompiledPoint {
    pub location: f64,
    pub derivative: f64,
    pub value: CompiledValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledSpline {
    pub coordinate: u32,
    pub points: Vec<CompiledPoint>,
}

fn float_lerp(t: f64, a: f64, b: f64) -> f64 {
    round32(a + round32(t * round32(b - a)))
}

fn interval_start(points: &[CompiledPoint], coordinate: f64) -> usize {
    let mut low = 0usize;
    let mut count = points.len();
    while count > 0 {
        let half = count / 2;
        let middle = low + half;
        let above = points.get(middle).is_some_and(|p| coordinate < p.location);
        if above {
            count = half;
        } else {
            low = middle + 1;
            count -= half + 1;
        }
    }
    low
}

pub struct SplineEval<'a> {
    pub splines: &'a [CompiledSpline],
    pub registers: &'a [Vec<f64>],
    pub rounding: SplineRounding,
    pub lane: usize,
}

impl SplineEval<'_> {
    pub fn value(&self, value: CompiledValue, depth: u32) -> f64 {
        match value {
            CompiledValue::Constant(v) => v,
            CompiledValue::Spline(index) => self.spline(index as usize, depth),
        }
    }

    fn coordinate(&self, register: u32) -> f64 {
        let raw = self
            .registers
            .get(register as usize)
            .and_then(|r| r.get(self.lane))
            .copied()
            .unwrap_or(f64::NAN);
        match self.rounding {
            SplineRounding::Single => round32(raw),
            SplineRounding::Deepslate => raw,
        }
    }

    pub fn spline(&self, index: usize, depth: u32) -> f64 {
        let Some(spline) = self.splines.get(index) else {
            return f64::NAN;
        };
        if depth > super::graph::MAX_SPLINE_DEPTH {
            return f64::NAN;
        }
        let depth = depth + 1;
        let coordinate = self.coordinate(spline.coordinate);
        let points = spline.points.as_slice();
        let start = interval_start(points, coordinate);
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return 0.0;
        };
        if start == 0 {
            let value = self.value(first.value, depth);
            return round32(
                value + round32(first.derivative * round32(coordinate - first.location)),
            );
        }
        if start == points.len() {
            let value = self.value(last.value, depth);
            return round32(value + round32(last.derivative * round32(coordinate - last.location)));
        }
        let (Some(left), Some(right)) = (points.get(start - 1), points.get(start)) else {
            return f64::NAN;
        };
        let span = round32(right.location - left.location);
        let t = round32(round32(coordinate - left.location) / span);
        let v0 = self.value(left.value, depth);
        let v1 = self.value(right.value, depth);
        let rise = round32(v1 - v0);
        let a = round32(round32(left.derivative * span) - rise);
        let b = round32(round32(-right.derivative * span) + rise);
        round32(
            float_lerp(t, v0, v1) + round32(round32(t * round32(1.0 - t)) * float_lerp(t, a, b)),
        )
    }
}
