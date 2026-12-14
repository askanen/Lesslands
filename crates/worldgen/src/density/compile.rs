use std::fmt;

use super::bounds::{Bounds, node_bounds};
use super::graph::{
    Axis, BinaryOp, Graph, Marker, Node, NodeId, Rarity, SplineValue, Tiling, UnaryOp,
};
use super::spline::{CompiledPoint, CompiledSpline, CompiledValue, rounded_constant};
use super::{Options, Precision, SplineRounding};
use crate::math::round32;
use crate::noise::BlendedParams;

pub const MAX_PASSES: usize = 32;
pub const MAX_REGISTERS: usize = 2048;
pub const MAX_ROOTS: usize = 64;
pub const MAX_CELL_SIZE: i32 = 64;

const UNSET: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Domain {
    Root,
    Corners { width: i32, height: i32 },
    Quarts,
    Columns,
}

impl Domain {
    fn spans_y(self) -> bool {
        matches!(self, Self::Root | Self::Corners { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendKind {
    Classic,
    Layered,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Constant {
        dst: u32,
        value: f64,
    },
    Noise {
        dst: u32,
        noise: u32,
        xz_scale: f64,
        y_scale: f64,
    },
    ShiftedNoise {
        dst: u32,
        noise: u32,
        xz_scale: f64,
        y_scale: f64,
        x: u32,
        y: u32,
        z: u32,
    },
    ShiftA {
        dst: u32,
        noise: u32,
    },
    ShiftB {
        dst: u32,
        noise: u32,
    },
    Shift {
        dst: u32,
        noise: u32,
    },
    Blended {
        dst: u32,
        index: u32,
    },
    Gradient {
        dst: u32,
        axis: Axis,
        tiling: Tiling,
        from: f64,
        to: f64,
        from_value: f64,
        to_value: f64,
    },
    Add {
        dst: u32,
        a: u32,
        b: u32,
    },
    Sub {
        dst: u32,
        a: u32,
        b: u32,
    },
    Mul {
        dst: u32,
        a: u32,
        b: u32,
    },
    Div {
        dst: u32,
        a: u32,
        b: u32,
    },
    Lerp {
        dst: u32,
        alpha: u32,
        first: u32,
        second: u32,
    },
    Select {
        dst: u32,
        input: u32,
        select: u32,
    },
    Min {
        dst: u32,
        a: u32,
        b: u32,
        bound: f64,
    },
    Max {
        dst: u32,
        a: u32,
        b: u32,
        bound: f64,
    },
    Unary {
        dst: u32,
        op: UnaryOp,
        input: u32,
    },
    Clamp {
        dst: u32,
        input: u32,
        min: f64,
        max: f64,
    },
    RangeChoice {
        dst: u32,
        input: u32,
        min: f64,
        max: f64,
        inside: u32,
        outside: u32,
    },
    Spline {
        dst: u32,
        spline: u32,
    },
    Weird {
        dst: u32,
        input: u32,
        noise: u32,
        rarity: Rarity,
    },
    Gather {
        dst: u32,
        pass: u32,
        slot: u32,
    },
}

impl Op {
    pub(crate) fn dst(&self) -> u32 {
        match *self {
            Self::Constant { dst, .. }
            | Self::Noise { dst, .. }
            | Self::ShiftedNoise { dst, .. }
            | Self::ShiftA { dst, .. }
            | Self::ShiftB { dst, .. }
            | Self::Shift { dst, .. }
            | Self::Blended { dst, .. }
            | Self::Gradient { dst, .. }
            | Self::Add { dst, .. }
            | Self::Sub { dst, .. }
            | Self::Mul { dst, .. }
            | Self::Div { dst, .. }
            | Self::Lerp { dst, .. }
            | Self::Select { dst, .. }
            | Self::Min { dst, .. }
            | Self::Max { dst, .. }
            | Self::Unary { dst, .. }
            | Self::Clamp { dst, .. }
            | Self::RangeChoice { dst, .. }
            | Self::Spline { dst, .. }
            | Self::Weird { dst, .. }
            | Self::Gather { dst, .. } => dst,
        }
    }

    fn dst_mut(&mut self) -> &mut u32 {
        match self {
            Self::Constant { dst, .. }
            | Self::Noise { dst, .. }
            | Self::ShiftedNoise { dst, .. }
            | Self::ShiftA { dst, .. }
            | Self::ShiftB { dst, .. }
            | Self::Shift { dst, .. }
            | Self::Blended { dst, .. }
            | Self::Gradient { dst, .. }
            | Self::Add { dst, .. }
            | Self::Sub { dst, .. }
            | Self::Mul { dst, .. }
            | Self::Div { dst, .. }
            | Self::Lerp { dst, .. }
            | Self::Select { dst, .. }
            | Self::Min { dst, .. }
            | Self::Max { dst, .. }
            | Self::Unary { dst, .. }
            | Self::Clamp { dst, .. }
            | Self::RangeChoice { dst, .. }
            | Self::Spline { dst, .. }
            | Self::Weird { dst, .. }
            | Self::Gather { dst, .. } => dst,
        }
    }

    fn inputs_mut(&mut self) -> [Option<&mut u32>; 3] {
        match self {
            Self::ShiftedNoise { x, y, z, .. } => [Some(x), Some(y), Some(z)],
            Self::Add { a, b, .. }
            | Self::Sub { a, b, .. }
            | Self::Mul { a, b, .. }
            | Self::Div { a, b, .. }
            | Self::Min { a, b, .. }
            | Self::Max { a, b, .. } => [Some(a), Some(b), None],
            Self::Lerp {
                alpha,
                first,
                second,
                ..
            } => [Some(alpha), Some(first), Some(second)],
            Self::Unary { input, .. }
            | Self::Clamp { input, .. }
            | Self::Weird { input, .. }
            | Self::Select { input, .. } => [Some(input), None, None],
            Self::RangeChoice {
                input,
                inside,
                outside,
                ..
            } => [Some(input), Some(inside), Some(outside)],
            _ => [None, None, None],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pass {
    pub domain: Domain,
    pub parent: usize,
    pub tape: Vec<Op>,
    pub registers: usize,
    pub exports: Vec<u32>,
    pub splines: Vec<CompiledSpline>,
    pub selects: Vec<CompiledSelect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledSelect {
    pub thresholds: Vec<f64>,
    pub arms: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub(crate) passes: Vec<Pass>,
    pub(crate) roots: usize,
    pub(crate) noises: Vec<super::graph::NoiseDef>,
    pub(crate) blended: Vec<(BlendedParams, BlendKind)>,
    pub(crate) options: Options,
    pub(crate) max_registers: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompileError {
    NoRoots,
    TooManyRoots,
    UnknownRoot,
    BadCellSize,
    TooManyPasses,
    TooManyRegisters,
    Malformed,
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoRoots => "nothing to compile",
            Self::TooManyRoots => "too many outputs",
            Self::UnknownRoot => "an output is not a node of the graph",
            Self::BadCellSize => "cell size out of range",
            Self::TooManyPasses => "caching markers nested too deep",
            Self::TooManyRegisters => "too many values alive at once",
            Self::Malformed => "malformed graph",
        })
    }
}

impl std::error::Error for CompileError {}

struct PassBuild {
    domain: Domain,
    parent: usize,
    roots: Vec<NodeId>,
    children: Vec<(Domain, usize)>,
}

struct Compiler<'g> {
    graph: &'g Graph,
    bounds: Vec<Bounds>,
    y_dependent: Vec<bool>,
    rounding: SplineRounding,
    precision: Precision,
    options: Options,
    builds: Vec<PassBuild>,
    blended: Vec<(BlendedParams, BlendKind)>,
}

impl Program {
    pub fn compile(
        graph: &Graph,
        roots: &[NodeId],
        options: Options,
    ) -> Result<Self, CompileError> {
        if roots.is_empty() {
            return Err(CompileError::NoRoots);
        }
        if roots.len() > MAX_ROOTS {
            return Err(CompileError::TooManyRoots);
        }
        if roots.iter().any(|r| graph.node(*r).is_none()) {
            return Err(CompileError::UnknownRoot);
        }
        if !(1..=MAX_CELL_SIZE).contains(&options.cell_width)
            || !(1..=MAX_CELL_SIZE).contains(&options.cell_height)
        {
            return Err(CompileError::BadCellSize);
        }
        let mut compiler = Compiler {
            graph,
            bounds: node_bounds(graph, options.rounding),
            y_dependent: y_dependence(graph),
            rounding: options.rounding,
            precision: options.precision,
            options,
            builds: vec![PassBuild {
                domain: Domain::Root,
                parent: 0,
                roots: roots.to_vec(),
                children: Vec::new(),
            }],
            blended: Vec::new(),
        };
        let mut passes = Vec::new();
        let mut index = 0;
        while index < compiler.builds.len() {
            passes.push(compiler.pass(index)?);
            index += 1;
        }
        let max_registers = passes.iter().map(|p| p.registers).max().unwrap_or(0);
        Ok(Self {
            passes,
            roots: roots.len(),
            noises: graph.noises().to_vec(),
            blended: compiler.blended,
            options,
            max_registers,
        })
    }

    pub fn roots(&self) -> usize {
        self.roots
    }

    pub fn options(&self) -> Options {
        self.options
    }

    pub fn passes(&self) -> usize {
        self.passes.len()
    }

    pub fn instructions(&self) -> usize {
        self.passes.iter().map(|p| p.tape.len()).sum()
    }
}

fn spline_coordinates(graph: &Graph, root: usize, out: &mut Vec<NodeId>) {
    let mut stack = vec![root];
    while let Some(index) = stack.pop() {
        let Some(spline) = graph.splines().get(index) else {
            continue;
        };
        out.push(spline.coordinate);
        for point in &spline.points {
            if let SplineValue::Spline(inner) = point.value {
                stack.push(inner.index());
            }
        }
    }
}

fn y_dependence(graph: &Graph) -> Vec<bool> {
    let mut dependent: Vec<bool> = Vec::with_capacity(graph.nodes().len());
    let mut coordinates = Vec::new();
    for node in graph.nodes() {
        let of = |id: NodeId| dependent.get(id.index()).copied().unwrap_or(true);
        let value = match *node {
            Node::Constant(_) | Node::BlendAlpha | Node::BlendOffset | Node::Beardifier => false,
            Node::ShiftA(_) | Node::ShiftB(_) => false,
            Node::Shift(_)
            | Node::OldBlendedNoise(_)
            | Node::LayeredBlendedNoise(_)
            | Node::YClampedGradient { .. }
            | Node::WeirdScaledSampler { .. }
            | Node::Interpolate { .. } => true,
            Node::Noise { y_scale, .. } => y_scale != 0.0,
            Node::ShiftedNoise {
                y_scale,
                shift_x,
                shift_y,
                shift_z,
                ..
            } => y_scale != 0.0 || of(shift_x) || of(shift_y) || of(shift_z),
            Node::Gradient { axis, .. } => axis == Axis::Y,
            Node::Binary { a, b, .. } => of(a) || of(b),
            Node::Lerp {
                alpha,
                first,
                second,
            } => of(alpha) || of(first) || of(second),
            Node::Unary { input, .. } | Node::Clamp { input, .. } | Node::BlendDensity(input) => {
                of(input)
            }
            Node::RangeChoice {
                input,
                when_in_range,
                when_out_of_range,
                ..
            } => of(input) || of(when_in_range) || of(when_out_of_range),
            Node::Select(id) => graph
                .select(id)
                .is_none_or(|select| of(select.input) || select.functions.iter().any(|f| of(*f))),
            Node::Spline(id) => {
                coordinates.clear();
                spline_coordinates(graph, id.index(), &mut coordinates);
                coordinates.iter().any(|c| of(*c))
            }
            Node::Marker { kind, input } => match kind {
                Marker::Interpolated => true,
                Marker::FlatCache | Marker::Cache2d => false,
                Marker::CacheOnce | Marker::CacheAllInCell => of(input),
            },
        };
        dependent.push(value);
    }
    dependent
}

impl Compiler<'_> {
    fn hoisted(&self, domain: Domain, id: NodeId) -> bool {
        if !domain.spans_y() || self.y_dependent.get(id.index()).copied().unwrap_or(true) {
            return false;
        }
        !matches!(
            self.graph.node(id),
            None | Some(
                Node::Constant(_)
                    | Node::BlendAlpha
                    | Node::BlendOffset
                    | Node::Beardifier
                    | Node::Marker {
                        kind: Marker::FlatCache | Marker::Cache2d,
                        ..
                    }
            )
        )
    }

    fn child(&mut self, pass: usize, domain: Domain) -> Result<usize, CompileError> {
        let existing = self.builds.get(pass).and_then(|b| {
            b.children
                .iter()
                .find(|(d, _)| *d == domain)
                .map(|(_, child)| *child)
        });
        if let Some(child) = existing {
            return Ok(child);
        }
        if self.builds.len() >= MAX_PASSES {
            return Err(CompileError::TooManyPasses);
        }
        let child = self.builds.len();
        self.builds.push(PassBuild {
            domain,
            parent: pass,
            roots: Vec::new(),
            children: Vec::new(),
        });
        if let Some(build) = self.builds.get_mut(pass) {
            build.children.push((domain, child));
        }
        Ok(child)
    }

    fn export(
        &mut self,
        pass: usize,
        domain: Domain,
        node: NodeId,
    ) -> Result<(u32, u32), CompileError> {
        let child = self.child(pass, domain)?;
        let build = self.builds.get_mut(child).ok_or(CompileError::Malformed)?;
        let slot = match build.roots.iter().position(|r| *r == node) {
            Some(slot) => slot,
            None => {
                build.roots.push(node);
                build.roots.len() - 1
            }
        };
        Ok((child as u32, slot as u32))
    }

    fn reachable(&self, domain: Domain, roots: &[NodeId]) -> Vec<bool> {
        let mut seen = vec![false; self.graph.nodes().len()];
        let mut stack: Vec<NodeId> = roots.to_vec();
        let mut coordinates = Vec::new();
        while let Some(id) = stack.pop() {
            match seen.get_mut(id.index()) {
                Some(flag) if !*flag => *flag = true,
                _ => continue,
            }
            if self.hoisted(domain, id) {
                continue;
            }
            let Some(node) = self.graph.node(id) else {
                continue;
            };
            match *node {
                Node::ShiftedNoise {
                    shift_x,
                    shift_y,
                    shift_z,
                    ..
                } => stack.extend([shift_x, shift_y, shift_z]),
                Node::Binary { a, b, .. } => stack.extend([a, b]),
                Node::Lerp {
                    alpha,
                    first,
                    second,
                } => stack.extend([alpha, first, second]),
                Node::Select(select) => {
                    if let Some(select) = self.graph.select(select) {
                        stack.push(select.input);
                        stack.extend(select.functions.iter().copied());
                    }
                }
                Node::Unary { input, .. }
                | Node::Clamp { input, .. }
                | Node::WeirdScaledSampler { input, .. }
                | Node::BlendDensity(input) => stack.push(input),
                Node::Marker { kind, input } => {
                    if matches!(kind, Marker::CacheOnce | Marker::CacheAllInCell) {
                        stack.push(input);
                    }
                }
                Node::RangeChoice {
                    input,
                    when_in_range,
                    when_out_of_range,
                    ..
                } => stack.extend([input, when_in_range, when_out_of_range]),
                Node::Spline(id) => {
                    coordinates.clear();
                    spline_coordinates(self.graph, id.index(), &mut coordinates);
                    stack.extend(coordinates.iter().copied());
                }
                _ => {}
            }
        }
        seen
    }

    fn blended_index(&mut self, params: BlendedParams, kind: BlendKind) -> u32 {
        match self.blended.iter().position(|p| *p == (params, kind)) {
            Some(index) => index as u32,
            None => {
                self.blended.push((params, kind));
                self.blended.len() as u32 - 1
            }
        }
    }

    fn value(&self, value: f64) -> f64 {
        match self.precision {
            Precision::Double => value,
            Precision::Single => round32(value),
        }
    }

    fn pass(&mut self, index: usize) -> Result<Pass, CompileError> {
        let (domain, parent, roots) = {
            let build = self.builds.get(index).ok_or(CompileError::Malformed)?;
            (build.domain, build.parent, build.roots.clone())
        };
        let seen = self.reachable(domain, &roots);
        let mut regs = vec![UNSET; self.graph.nodes().len()];
        let mut tape = Vec::new();
        let mut splines = Vec::new();
        let mut selects = Vec::new();
        let mut spline_map: Vec<Option<u32>> = vec![None; self.graph.splines().len()];
        let mut next = 0u32;
        let reg = |regs: &[u32], id: NodeId| -> Result<u32, CompileError> {
            match regs.get(id.index()).copied() {
                Some(r) if r != UNSET => Ok(r),
                _ => Err(CompileError::Malformed),
            }
        };
        for (position, node) in self.graph.nodes().iter().enumerate() {
            if !seen.get(position).copied().unwrap_or(false) {
                continue;
            }
            let dst = next;
            if self.hoisted(domain, NodeId::from_index(position)) {
                let (pass, slot) =
                    self.export(index, Domain::Columns, NodeId::from_index(position))?;
                if let Some(entry) = regs.get_mut(position) {
                    *entry = dst;
                }
                next += 1;
                tape.push(Op::Gather { dst, pass, slot });
                continue;
            }
            let op = match *node {
                Node::Marker {
                    kind: Marker::CacheOnce | Marker::CacheAllInCell,
                    input,
                }
                | Node::BlendDensity(input) => {
                    let alias = reg(&regs, input)?;
                    if let Some(slot) = regs.get_mut(position) {
                        *slot = alias;
                    }
                    continue;
                }
                Node::Constant(value) => Op::Constant {
                    dst,
                    value: self.value(value),
                },
                Node::BlendAlpha => Op::Constant { dst, value: 1.0 },
                Node::BlendOffset | Node::Beardifier => Op::Constant { dst, value: 0.0 },
                Node::Noise {
                    noise,
                    xz_scale,
                    y_scale,
                } => Op::Noise {
                    dst,
                    noise: noise.index() as u32,
                    xz_scale,
                    y_scale,
                },
                Node::ShiftedNoise {
                    noise,
                    xz_scale,
                    y_scale,
                    shift_x,
                    shift_y,
                    shift_z,
                } => Op::ShiftedNoise {
                    dst,
                    noise: noise.index() as u32,
                    xz_scale,
                    y_scale,
                    x: reg(&regs, shift_x)?,
                    y: reg(&regs, shift_y)?,
                    z: reg(&regs, shift_z)?,
                },
                Node::ShiftA(noise) => Op::ShiftA {
                    dst,
                    noise: noise.index() as u32,
                },
                Node::ShiftB(noise) => Op::ShiftB {
                    dst,
                    noise: noise.index() as u32,
                },
                Node::Shift(noise) => Op::Shift {
                    dst,
                    noise: noise.index() as u32,
                },
                Node::OldBlendedNoise(params) => Op::Blended {
                    dst,
                    index: self.blended_index(params, BlendKind::Classic),
                },
                Node::LayeredBlendedNoise(params) => Op::Blended {
                    dst,
                    index: self.blended_index(params, BlendKind::Layered),
                },
                Node::YClampedGradient {
                    from_y,
                    to_y,
                    from_value,
                    to_value,
                } => Op::Gradient {
                    dst,
                    axis: Axis::Y,
                    tiling: Tiling::ClampToEdge,
                    from: f64::from(from_y),
                    to: f64::from(to_y),
                    from_value: self.value(from_value),
                    to_value: self.value(to_value),
                },
                Node::Gradient {
                    axis,
                    tiling,
                    from,
                    to,
                    from_value,
                    to_value,
                } => Op::Gradient {
                    dst,
                    axis,
                    tiling,
                    from: f64::from(from),
                    to: f64::from(to),
                    from_value: self.value(from_value),
                    to_value: self.value(to_value),
                },
                Node::Lerp {
                    alpha,
                    first,
                    second,
                } => Op::Lerp {
                    dst,
                    alpha: reg(&regs, alpha)?,
                    first: reg(&regs, first)?,
                    second: reg(&regs, second)?,
                },
                Node::Select(id) => {
                    let select = self.graph.select(id).ok_or(CompileError::Malformed)?;
                    let arms = select
                        .functions
                        .iter()
                        .map(|f| reg(&regs, *f))
                        .collect::<Result<Vec<u32>, CompileError>>()?;
                    selects.push(CompiledSelect {
                        thresholds: select.thresholds.iter().map(|t| self.value(*t)).collect(),
                        arms,
                    });
                    Op::Select {
                        dst,
                        input: reg(&regs, select.input)?,
                        select: selects.len() as u32 - 1,
                    }
                }
                Node::Interpolate {
                    input,
                    cell_width,
                    cell_height,
                } => {
                    let (pass, slot) = self.export(
                        index,
                        Domain::Corners {
                            width: cell_width,
                            height: cell_height,
                        },
                        input,
                    )?;
                    Op::Gather { dst, pass, slot }
                }
                Node::Binary { op, a, b } => {
                    let a_reg = reg(&regs, a)?;
                    let b_reg = reg(&regs, b)?;
                    let b_bounds = match self.precision {
                        Precision::Double => self.bounds.get(b.index()).copied(),
                        Precision::Single => None,
                    };
                    match op {
                        BinaryOp::Add => Op::Add {
                            dst,
                            a: a_reg,
                            b: b_reg,
                        },
                        BinaryOp::Sub => Op::Sub {
                            dst,
                            a: a_reg,
                            b: b_reg,
                        },
                        BinaryOp::Mul => Op::Mul {
                            dst,
                            a: a_reg,
                            b: b_reg,
                        },
                        BinaryOp::Div => Op::Div {
                            dst,
                            a: a_reg,
                            b: b_reg,
                        },
                        BinaryOp::Min => Op::Min {
                            dst,
                            a: a_reg,
                            b: b_reg,
                            bound: b_bounds.map_or(f64::NEG_INFINITY, |b| b.min),
                        },
                        BinaryOp::Max => Op::Max {
                            dst,
                            a: a_reg,
                            b: b_reg,
                            bound: b_bounds.map_or(f64::INFINITY, |b| b.max),
                        },
                    }
                }
                Node::Unary { op, input } => Op::Unary {
                    dst,
                    op,
                    input: reg(&regs, input)?,
                },
                Node::Clamp { input, min, max } => Op::Clamp {
                    dst,
                    input: reg(&regs, input)?,
                    min: self.value(min),
                    max: self.value(max),
                },
                Node::RangeChoice {
                    input,
                    min_inclusive,
                    max_exclusive,
                    when_in_range,
                    when_out_of_range,
                } => Op::RangeChoice {
                    dst,
                    input: reg(&regs, input)?,
                    min: self.value(min_inclusive),
                    max: self.value(max_exclusive),
                    inside: reg(&regs, when_in_range)?,
                    outside: reg(&regs, when_out_of_range)?,
                },
                Node::Spline(id) => {
                    let spline =
                        self.spline(id.index(), &regs, &mut splines, &mut spline_map, 0)?;
                    Op::Spline { dst, spline }
                }
                Node::WeirdScaledSampler {
                    input,
                    noise,
                    rarity,
                } => Op::Weird {
                    dst,
                    input: reg(&regs, input)?,
                    noise: noise.index() as u32,
                    rarity,
                },
                Node::Marker { kind, input } => {
                    let child_domain = match kind {
                        Marker::Interpolated => Domain::Corners {
                            width: self.options.cell_width,
                            height: self.options.cell_height,
                        },
                        Marker::FlatCache => Domain::Quarts,
                        _ => Domain::Columns,
                    };
                    let (pass, slot) = self.export(index, child_domain, input)?;
                    Op::Gather { dst, pass, slot }
                }
            };
            if let Some(slot) = regs.get_mut(position) {
                *slot = dst;
            }
            next += 1;
            tape.push(op);
        }
        let exports = roots
            .iter()
            .map(|r| reg(&regs, *r))
            .collect::<Result<Vec<u32>, CompileError>>()?;
        let mut pass = Pass {
            domain,
            parent,
            tape,
            registers: next as usize,
            exports,
            splines,
            selects,
        };
        allocate(&mut pass)?;
        Ok(pass)
    }

    fn spline(
        &self,
        index: usize,
        regs: &[u32],
        splines: &mut Vec<CompiledSpline>,
        map: &mut [Option<u32>],
        depth: u32,
    ) -> Result<u32, CompileError> {
        if let Some(Some(known)) = map.get(index) {
            return Ok(*known);
        }
        if depth > super::graph::MAX_SPLINE_DEPTH {
            return Err(CompileError::Malformed);
        }
        let spline = self
            .graph
            .splines()
            .get(index)
            .ok_or(CompileError::Malformed)?;
        let coordinate = match regs.get(spline.coordinate.index()).copied() {
            Some(r) if r != UNSET => r,
            _ => return Err(CompileError::Malformed),
        };
        let mut points = Vec::with_capacity(spline.points.len());
        for point in &spline.points {
            let value = match point.value {
                SplineValue::Constant(v) => {
                    CompiledValue::Constant(rounded_constant(v, self.rounding))
                }
                SplineValue::Spline(inner) => CompiledValue::Spline(self.spline(
                    inner.index(),
                    regs,
                    splines,
                    map,
                    depth + 1,
                )?),
            };
            points.push(CompiledPoint {
                location: f64::from(point.location),
                derivative: f64::from(point.derivative),
                value,
            });
        }
        splines.push(CompiledSpline { coordinate, points });
        let compiled = splines.len() as u32 - 1;
        if let Some(slot) = map.get_mut(index) {
            *slot = Some(compiled);
        }
        Ok(compiled)
    }
}

fn spline_uses(splines: &[CompiledSpline], root: u32, out: &mut Vec<u32>) {
    let mut stack = vec![root];
    while let Some(index) = stack.pop() {
        let Some(spline) = splines.get(index as usize) else {
            continue;
        };
        out.push(spline.coordinate);
        for point in &spline.points {
            if let CompiledValue::Spline(inner) = point.value {
                stack.push(inner);
            }
        }
    }
}

fn op_uses(op: &Op, splines: &[CompiledSpline], selects: &[CompiledSelect], out: &mut Vec<u32>) {
    out.clear();
    let mut copy = *op;
    for input in copy.inputs_mut().into_iter().flatten() {
        out.push(*input);
    }
    if let Op::Spline { spline, .. } = op {
        spline_uses(splines, *spline, out);
    }
    if let Op::Select { select, .. } = op
        && let Some(select) = selects.get(*select as usize)
    {
        out.extend(select.arms.iter().copied());
    }
}

fn allocate(pass: &mut Pass) -> Result<(), CompileError> {
    let end = pass.tape.len();
    let mut last_use = vec![0usize; pass.registers];
    let mut uses = Vec::new();
    for (position, op) in pass.tape.iter().enumerate() {
        op_uses(op, &pass.splines, &pass.selects, &mut uses);
        for value in &uses {
            if let Some(slot) = last_use.get_mut(*value as usize) {
                *slot = (*slot).max(position);
            }
        }
    }
    for value in &pass.exports {
        if let Some(slot) = last_use.get_mut(*value as usize) {
            *slot = end;
        }
    }
    let mut physical = vec![UNSET; pass.registers];
    let mut free: Vec<u32> = Vec::new();
    let mut count = 0u32;
    let mut spline_coordinates = vec![UNSET; pass.splines.len()];
    for position in 0..end {
        let Some(op) = pass.tape.get(position).copied() else {
            break;
        };
        op_uses(&op, &pass.splines, &pass.selects, &mut uses);
        let mut rewritten = op;
        for input in rewritten.inputs_mut().into_iter().flatten() {
            *input = physical.get(*input as usize).copied().unwrap_or(UNSET);
        }
        if let Op::Select { select, .. } = op
            && let Some(compiled) = pass.selects.get_mut(select as usize)
        {
            for arm in &mut compiled.arms {
                *arm = physical.get(*arm as usize).copied().unwrap_or(UNSET);
            }
        }
        if let Op::Spline { spline, .. } = op {
            let mut stack = vec![spline];
            while let Some(index) = stack.pop() {
                let Some(compiled) = pass.splines.get(index as usize) else {
                    continue;
                };
                if let Some(slot) = spline_coordinates.get_mut(index as usize) {
                    *slot = physical
                        .get(compiled.coordinate as usize)
                        .copied()
                        .unwrap_or(UNSET);
                }
                for point in &compiled.points {
                    if let CompiledValue::Spline(inner) = point.value {
                        stack.push(inner);
                    }
                }
            }
        }
        let dst = *rewritten.dst_mut();
        let target = match free.pop() {
            Some(r) => r,
            None => {
                count += 1;
                count - 1
            }
        };
        if let Some(slot) = physical.get_mut(dst as usize) {
            *slot = target;
        }
        *rewritten.dst_mut() = target;
        uses.sort_unstable();
        uses.dedup();
        for value in &uses {
            if last_use.get(*value as usize).copied() == Some(position)
                && let Some(r) = physical.get(*value as usize).copied()
            {
                free.push(r);
            }
        }
        if let Some(slot) = pass.tape.get_mut(position) {
            *slot = rewritten;
        }
    }
    for (compiled, coordinate) in pass.splines.iter_mut().zip(spline_coordinates) {
        compiled.coordinate = coordinate;
    }
    for value in &mut pass.exports {
        *value = physical.get(*value as usize).copied().unwrap_or(UNSET);
    }
    if pass.exports.contains(&UNSET) || count as usize > MAX_REGISTERS {
        return Err(if count as usize > MAX_REGISTERS {
            CompileError::TooManyRegisters
        } else {
            CompileError::Malformed
        });
    }
    pass.registers = count as usize;
    Ok(())
}
