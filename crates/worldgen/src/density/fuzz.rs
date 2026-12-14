use super::{
    Axis, BinaryOp, Evaluator, Graph, Grid, Instance, Marker, Node, NodeId, NoiseId, Options,
    Precision, Program, Rarity, SplineId, SplinePoint, SplineRounding, SplineValue, Tiling,
    UnaryOp,
};
use crate::noise::{BlendedParams, FbmParams, NoiseConfig, NoiseParams, Normalize};

pub const MAX_FUZZ_NODES: usize = 48;
pub const RADIUS_BLOCKS: i32 = 30_000_000;

#[derive(Debug, Clone)]
pub struct Case {
    pub graph: Graph,
    pub roots: Vec<NodeId>,
    pub seed: i64,
    pub options: Options,
    pub grid: Grid,
}

struct Bytes<'a> {
    data: std::slice::Iter<'a, u8>,
}

impl Bytes<'_> {
    fn byte(&mut self) -> u8 {
        self.data.next().copied().unwrap_or(0)
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::from(self.byte()) % bound.max(1)
    }

    fn i32(&mut self) -> i32 {
        i32::from_le_bytes([self.byte(), self.byte(), self.byte(), self.byte()])
    }

    fn i64(&mut self) -> i64 {
        let mut raw = [0u8; 8];
        for b in &mut raw {
            *b = self.byte();
        }
        i64::from_le_bytes(raw)
    }

    fn value(&mut self) -> f64 {
        const TABLE: [f64; 12] = [
            0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 0.25, 2.0, 1.5625, -64.0, 320.0, 1.0e6,
        ];
        match self.byte() % 4 {
            0 => {
                let index = self.below(TABLE.len());
                TABLE.get(index).copied().unwrap_or(0.0)
            }
            1 => f64::from(self.i32()) / 65_536.0,
            2 => f64::from(self.byte() as i8) / 8.0,
            _ => {
                let raw = f64::from_bits(self.i64() as u64);
                if raw.is_finite() { raw } else { 0.0 }
            }
        }
    }

    fn pick(&mut self, count: usize) -> NodeId {
        NodeId::from_index(self.below(count))
    }
}

fn blended(bytes: &mut Bytes<'_>) -> BlendedParams {
    const SCALES: [f64; 4] = [0.25, 1.0, 0.125, 0.3];
    let mut pick = |table: &[f64]| table.get(bytes.below(table.len())).copied().unwrap_or(1.0);
    BlendedParams {
        xz_scale: pick(&SCALES),
        y_scale: pick(&SCALES),
        xz_factor: pick(&[80.0, 70.0, 1.0]),
        y_factor: pick(&[160.0, 140.0, 0.5]),
        smear_scale_multiplier: pick(&[8.0, 6.0, 1.0]),
    }
}

fn noise_params(bytes: &mut Bytes<'_>) -> Option<NoiseConfig> {
    const AMPLITUDES: [f64; 5] = [0.0, 0.5, 1.0, 1.5, 2.0];
    let fbm = bytes.byte().is_multiple_of(2);
    let first_octave = -(bytes.below(12) as i32) + 2;
    let count = 1 + bytes.below(4);
    let amplitudes: Vec<f64> = (0..count)
        .map(|_| {
            AMPLITUDES
                .get(bytes.below(AMPLITUDES.len()))
                .copied()
                .unwrap_or(1.0)
        })
        .collect();
    if fbm {
        let normalize = [Normalize::Enabled, Normalize::Disabled, Normalize::Legacy]
            .get(bytes.below(3))
            .copied()
            .unwrap_or_default();
        let base = f64::from(bytes.byte()) / 128.0;
        let octaves = count + bytes.below(3);
        FbmParams::new(base, first_octave, octaves, normalize, amplitudes)
            .ok()
            .map(NoiseConfig::from)
    } else {
        NoiseParams::new(first_octave, amplitudes)
            .ok()
            .map(NoiseConfig::from)
    }
}

fn select(bytes: &mut Bytes<'_>, graph: &mut Graph, nodes: usize) -> Option<Node> {
    let arms = 1 + bytes.below(5);
    let mut thresholds = Vec::with_capacity(arms - 1);
    let mut threshold = -1.0;
    for _ in 1..arms {
        threshold += f64::from(bytes.byte()) / 128.0;
        thresholds.push(threshold);
    }
    let functions = (0..arms).map(|_| bytes.pick(nodes)).collect();
    let input = bytes.pick(nodes);
    let id = graph.add_select(input, thresholds, functions).ok()?;
    Some(Node::Select(id))
}

fn spline(bytes: &mut Bytes<'_>, graph: &mut Graph, nodes: usize) -> Option<Node> {
    let coordinate = bytes.pick(nodes);
    let count = 1 + bytes.below(4);
    let mut location = -1.5f32;
    let mut points = Vec::with_capacity(count);
    for _ in 0..count {
        location += f32::from(bytes.byte()) / 128.0;
        let value = if bytes.byte().is_multiple_of(3) && !graph.splines().is_empty() {
            let index = bytes.below(graph.splines().len());
            SplineValue::Spline(SplineId::from_index(index))
        } else {
            SplineValue::Constant(bytes.value())
        };
        points.push(SplinePoint {
            location,
            value,
            derivative: f32::from(bytes.byte() as i8) / 64.0,
        });
    }
    let id = graph.add_spline(coordinate, points).ok()?;
    Some(Node::Spline(id))
}

fn node(bytes: &mut Bytes<'_>, graph: &mut Graph, noises: usize) -> Option<Node> {
    let nodes = graph.nodes().len();
    let noise = NoiseId::from_index(bytes.below(noises));
    let kind = if nodes == 0 {
        bytes.below(11)
    } else {
        bytes.below(33)
    };
    let node = match kind {
        0 => Node::Constant(bytes.value()),
        1 => Node::Noise {
            noise,
            xz_scale: bytes.value(),
            y_scale: bytes.value(),
        },
        2 => Node::ShiftA(noise),
        3 => Node::ShiftB(noise),
        4 => Node::Shift(noise),
        5 => Node::OldBlendedNoise(blended(bytes)),
        6 => Node::YClampedGradient {
            from_y: i32::from(bytes.byte() as i8) * 4,
            to_y: i32::from(bytes.byte() as i8) * 4,
            from_value: bytes.value(),
            to_value: bytes.value(),
        },
        7 => Node::BlendAlpha,
        8 => [Node::BlendOffset, Node::Beardifier]
            .get(bytes.below(2))
            .cloned()
            .unwrap_or(Node::BlendOffset),
        9 => Node::LayeredBlendedNoise(blended(bytes)),
        10 => Node::Gradient {
            axis: [Axis::X, Axis::Y, Axis::Z]
                .get(bytes.below(3))
                .copied()
                .unwrap_or(Axis::Y),
            tiling: [Tiling::ClampToEdge, Tiling::Repeat, Tiling::MirroredRepeat]
                .get(bytes.below(3))
                .copied()
                .unwrap_or(Tiling::ClampToEdge),
            from: i32::from(bytes.byte() as i8) * 4,
            to: i32::from(bytes.byte() as i8) * 4,
            from_value: bytes.value(),
            to_value: bytes.value(),
        },
        11..=16 => Node::Binary {
            op: [
                BinaryOp::Add,
                BinaryOp::Mul,
                BinaryOp::Min,
                BinaryOp::Max,
                BinaryOp::Sub,
                BinaryOp::Div,
            ]
            .get(kind - 11)
            .copied()
            .unwrap_or(BinaryOp::Add),
            a: bytes.pick(nodes),
            b: bytes.pick(nodes),
        },
        17 => Node::Unary {
            op: [
                UnaryOp::Abs,
                UnaryOp::Square,
                UnaryOp::Cube,
                UnaryOp::HalfNegative,
                UnaryOp::QuarterNegative,
                UnaryOp::Squeeze,
                UnaryOp::Negate,
            ]
            .get(bytes.below(7))
            .copied()
            .unwrap_or(UnaryOp::Abs),
            input: bytes.pick(nodes),
        },
        18 => {
            let a = bytes.value();
            let b = bytes.value();
            Node::Clamp {
                input: bytes.pick(nodes),
                min: a.min(b),
                max: a.max(b),
            }
        }
        19 => Node::RangeChoice {
            input: bytes.pick(nodes),
            min_inclusive: bytes.value(),
            max_exclusive: bytes.value(),
            when_in_range: bytes.pick(nodes),
            when_out_of_range: bytes.pick(nodes),
        },
        20 | 21 => return spline(bytes, graph, nodes),
        22 => Node::WeirdScaledSampler {
            input: bytes.pick(nodes),
            noise,
            rarity: if bytes.byte().is_multiple_of(2) {
                Rarity::Type1
            } else {
                Rarity::Type2
            },
        },
        23..=27 => Node::Marker {
            kind: [
                Marker::Interpolated,
                Marker::FlatCache,
                Marker::Cache2d,
                Marker::CacheOnce,
                Marker::CacheAllInCell,
            ]
            .get(kind - 23)
            .copied()
            .unwrap_or(Marker::CacheOnce),
            input: bytes.pick(nodes),
        },
        28 => Node::BlendDensity(bytes.pick(nodes)),
        29 => Node::Lerp {
            alpha: bytes.pick(nodes),
            first: bytes.pick(nodes),
            second: bytes.pick(nodes),
        },
        30 => return select(bytes, graph, nodes),
        31 => Node::Interpolate {
            input: bytes.pick(nodes),
            cell_width: 1 + bytes.below(16) as i32,
            cell_height: 1 + bytes.below(16) as i32,
        },
        _ => Node::ShiftedNoise {
            noise,
            xz_scale: bytes.value(),
            y_scale: bytes.value(),
            shift_x: bytes.pick(nodes),
            shift_y: bytes.pick(nodes),
            shift_z: bytes.pick(nodes),
        },
    };
    Some(node)
}

pub fn decode(data: &[u8]) -> Option<Case> {
    let mut bytes = Bytes { data: data.iter() };
    let seed = bytes.i64();
    let options = Options {
        cell_width: 1 + bytes.below(16) as i32,
        cell_height: 1 + bytes.below(16) as i32,
        rounding: if bytes.byte().is_multiple_of(2) {
            SplineRounding::Single
        } else {
            SplineRounding::Deepslate
        },
        precision: if bytes.byte().is_multiple_of(2) {
            Precision::Double
        } else {
            Precision::Single
        },
    };
    let mut graph = Graph::new();
    let noise_count = 1 + bytes.below(3);
    for i in 0..noise_count {
        let params = noise_params(&mut bytes)?;
        graph.add_noise(&format!("fuzz:noise_{i}"), params).ok()?;
    }
    let node_count = 1 + bytes.below(MAX_FUZZ_NODES);
    for _ in 0..node_count {
        if let Some(candidate) = node(&mut bytes, &mut graph, noise_count) {
            let _ = graph.push(candidate);
        }
    }
    let nodes = graph.nodes().len();
    if nodes == 0 {
        return None;
    }
    let mut roots = vec![NodeId::from_index(nodes - 1)];
    for _ in 0..bytes.below(3) {
        roots.push(bytes.pick(nodes));
    }
    let x = bytes.i32() % RADIUS_BLOCKS;
    let z = bytes.i32() % RADIUS_BLOCKS;
    let y = i32::from(bytes.byte() as i8) * 16;
    let step = [
        1 + bytes.below(4) as i32,
        1 + bytes.below(8) as i32,
        1 + bytes.below(4) as i32,
    ];
    let count = [
        1 + bytes.below(5) as u32,
        1 + bytes.below(9) as u32,
        1 + bytes.below(5) as u32,
    ];
    let grid = Grid::new([x, y, z], step, count).ok()?;
    Some(Case {
        graph,
        roots,
        seed,
        options,
        grid,
    })
}

fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()) || a == b
}

pub fn check(case: &Case) -> Result<(), String> {
    let program = match Program::compile(&case.graph, &case.roots, case.options) {
        Ok(program) => program,
        Err(_) => return Ok(()),
    };
    let instance = Instance::new(program, case.seed);
    let mut batch = Evaluator::new();
    if batch.run(&instance, &case.grid).is_err() {
        return Ok(());
    }
    let mut again = Evaluator::new();
    again
        .run(&instance, &case.grid)
        .map_err(|e| e.to_string())?;
    batch
        .run(&instance, &case.grid)
        .map_err(|e| e.to_string())?;
    let mut single = Evaluator::new();
    for root in 0..case.roots.len() {
        let values = batch.output(root).ok_or("missing output")?;
        let repeat = again.output(root).ok_or("missing output")?;
        for (lane, (a, b)) in values.iter().zip(repeat).enumerate() {
            if !same(*a, *b) {
                return Err(format!("root {root} lane {lane}: {a} then {b}"));
            }
        }
    }
    for lane in 0..case.grid.lanes() {
        let [x, y, z] = case.grid.position(lane).ok_or("lane outside the grid")?;
        let point = Grid::point(x, y, z).map_err(|e| e.to_string())?;
        if single.run(&instance, &point).is_err() {
            continue;
        }
        for root in 0..case.roots.len() {
            let alone = single
                .output(root)
                .and_then(|v| v.first())
                .copied()
                .ok_or("missing point output")?;
            let together = batch
                .output(root)
                .and_then(|v| v.get(lane))
                .copied()
                .ok_or("missing batch output")?;
            if !same(alone, together) {
                return Err(format!(
                    "root {root} at {x} {y} {z}: batch {together} point {alone}"
                ));
            }
        }
    }
    Ok(())
}

pub fn run_bytes(data: &[u8]) -> Result<(), String> {
    match decode(data) {
        Some(case) => check(&case),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use proptest::prelude::*;
    use proptest::test_runner::Config;

    use super::*;

    fn config(cases: u32) -> Config {
        Config {
            cases,
            failure_persistence: None,
            ..Config::default()
        }
    }

    proptest! {
        #![proptest_config(config(256))]

        #[test]
        fn arbitrary_graphs_are_deterministic_and_batch_equals_points(
            data in proptest::collection::vec(any::<u8>(), 0..768),
        ) {
            if let Err(message) = run_bytes(&data) {
                panic!("{message}");
            }
        }
    }

    #[test]
    fn decoded_cases_reach_every_node_kind() {
        let mut kinds = std::collections::HashSet::new();
        let mut compiled = 0;
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for _ in 0..4000 {
            let data: Vec<u8> = (0..512)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    state as u8
                })
                .collect();
            let Some(case) = decode(&data) else {
                continue;
            };
            for node in case.graph.nodes() {
                kinds.insert(std::mem::discriminant(node));
            }
            if Program::compile(&case.graph, &case.roots, case.options).is_ok() {
                compiled += 1;
            }
            check(&case).unwrap();
        }
        assert_eq!(kinds.len(), 24, "node kinds reached");
        assert!(compiled > 100, "{compiled}");
    }
}
