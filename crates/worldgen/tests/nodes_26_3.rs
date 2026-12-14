#![forbid(unsafe_code)]

use lesslands_worldgen::density::{
    Axis, BinaryOp, Evaluator, Graph, Grid, Instance, Node, NodeId, Options, Precision, Program,
    Tiling, UnaryOp,
};

fn constant(graph: &mut Graph, value: f64) -> NodeId {
    graph.push(Node::Constant(value)).expect("node")
}

fn gradient(graph: &mut Graph, axis: Axis, tiling: Tiling) -> NodeId {
    graph
        .push(Node::Gradient {
            axis,
            tiling,
            from: 0,
            to: 10,
            from_value: 0.0,
            to_value: 1.0,
        })
        .expect("node")
}

fn values(graph: &Graph, roots: &[NodeId], precision: Precision, at: [i32; 3]) -> Vec<f64> {
    let options = Options {
        precision,
        ..Options::default()
    };
    let program = Program::compile(graph, roots, options).expect("compile");
    let instance = Instance::new(program, 1);
    let mut evaluator = Evaluator::new();
    evaluator
        .run(&instance, &Grid::point(at[0], at[1], at[2]).expect("grid"))
        .expect("run");
    (0..roots.len())
        .map(|i| evaluator.output(i).expect("output")[0])
        .collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-12
}

#[test]
fn gradients_clamp_repeat_and_mirror() {
    let mut graph = Graph::new();
    let clamp = gradient(&mut graph, Axis::X, Tiling::ClampToEdge);
    let repeat = gradient(&mut graph, Axis::X, Tiling::Repeat);
    let mirror = gradient(&mut graph, Axis::X, Tiling::MirroredRepeat);
    let along_z = gradient(&mut graph, Axis::Z, Tiling::ClampToEdge);
    let roots = [clamp, repeat, mirror, along_z];
    let cases = [
        (13, [1.0, 0.3, 0.7]),
        (-2, [0.0, 0.8, 0.2]),
        (25, [1.0, 0.5, 0.5]),
        (-3, [0.0, 0.7, 0.3]),
        (4, [0.4, 0.4, 0.4]),
    ];
    for (x, expected) in cases {
        let got = values(&graph, &roots, Precision::Double, [x, 70, 5]);
        for (g, e) in got.iter().zip(expected) {
            assert!(close(*g, e), "x {x}: {got:?} vs {expected:?}");
        }
        assert!(close(got[3], 0.5));
    }
}

#[test]
fn interval_select_picks_the_first_threshold_above_the_input() {
    let mut graph = Graph::new();
    let input = gradient(&mut graph, Axis::Y, Tiling::ClampToEdge);
    let arms: Vec<NodeId> = [1.0, 2.0, 3.0]
        .iter()
        .map(|v| constant(&mut graph, *v))
        .collect();
    let select = graph
        .add_select(input, vec![0.25, 0.5], arms)
        .expect("select");
    let root = graph.push(Node::Select(select)).expect("node");
    for (y, expected) in [(0, 1.0), (2, 1.0), (3, 2.0), (5, 3.0), (9, 3.0)] {
        assert_eq!(
            values(&graph, &[root], Precision::Double, [0, y, 0]),
            [expected]
        );
    }
    assert!(graph.add_select(input, vec![0.0], vec![input]).is_err());
}

#[test]
fn lerp_sub_div_and_negate() {
    let mut graph = Graph::new();
    let quarter = constant(&mut graph, 0.25);
    let two = constant(&mut graph, 2.0);
    let four = constant(&mut graph, 4.0);
    let zero = constant(&mut graph, 0.0);
    let lerp = graph
        .push(Node::Lerp {
            alpha: quarter,
            first: two,
            second: four,
        })
        .expect("node");
    let sub = graph
        .push(Node::Binary {
            op: BinaryOp::Sub,
            a: two,
            b: four,
        })
        .expect("node");
    let div = graph
        .push(Node::Binary {
            op: BinaryOp::Div,
            a: two,
            b: four,
        })
        .expect("node");
    let div_zero = graph
        .push(Node::Binary {
            op: BinaryOp::Div,
            a: zero,
            b: zero,
        })
        .expect("node");
    let negate = graph
        .push(Node::Unary {
            op: UnaryOp::Negate,
            input: quarter,
        })
        .expect("node");
    let roots = [lerp, sub, div, div_zero, negate];
    assert_eq!(
        values(&graph, &roots, Precision::Double, [0, 0, 0]),
        [2.5, -2.0, 0.5, 0.0, -0.25]
    );
}

#[test]
fn interpolation_uses_the_node_cell_size() {
    let mut graph = Graph::new();
    let input = gradient(&mut graph, Axis::X, Tiling::ClampToEdge);
    let wide = graph
        .push(Node::Interpolate {
            input,
            cell_width: 8,
            cell_height: 2,
        })
        .expect("node");
    let narrow = graph
        .push(Node::Interpolate {
            input,
            cell_width: 2,
            cell_height: 4,
        })
        .expect("node");
    let got = values(&graph, &[wide, narrow, input], Precision::Double, [3, 9, 1]);
    assert!(
        close(got[0], 0.3) && close(got[1], 0.3) && close(got[2], 0.3),
        "{got:?}"
    );
    let clipped = values(
        &graph,
        &[wide, narrow, input],
        Precision::Double,
        [12, 9, 1],
    );
    assert!(
        close(clipped[0], 0.9) && close(clipped[1], 1.0),
        "{clipped:?}"
    );
    assert!(
        graph
            .push(Node::Interpolate {
                input,
                cell_width: 0,
                cell_height: 4,
            })
            .is_err()
    );
}

#[test]
fn single_precision_rounds_every_value_to_f32() {
    let mut graph = Graph::new();
    let tenth = constant(&mut graph, 0.1);
    let third = constant(&mut graph, 1.0 / 3.0);
    let sum = graph
        .push(Node::Binary {
            op: BinaryOp::Add,
            a: tenth,
            b: third,
        })
        .expect("node");
    let single = values(&graph, &[tenth, sum], Precision::Single, [0, 0, 0]);
    assert_eq!(single[0], f64::from(0.1f32));
    assert_eq!(single[1], f64::from(0.1f32 + (1.0f32 / 3.0)));
    let double = values(&graph, &[tenth, sum], Precision::Double, [0, 0, 0]);
    assert_eq!(double, [0.1, 0.1 + 1.0 / 3.0]);
}
