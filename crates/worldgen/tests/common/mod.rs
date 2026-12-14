#![allow(dead_code)]

use std::collections::HashMap;
use std::path::PathBuf;

use lesslands_worldgen::density::{
    BinaryOp, Graph, Marker, Node, NodeId, NoiseId, Options, Precision, Rarity, SplinePoint,
    SplineRounding, SplineValue, UnaryOp,
};
use lesslands_worldgen::noise::{BlendedParams, NoiseParams};
use serde_json::Value;

pub const VECTORS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/worldgen/deepslate-synthetic/"
);

pub const PACK: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tools/oracles/deepslate/fixtures/synthetic-pack/data/"
);

pub const ROUTER_FIELDS: [&str; 15] = [
    "barrier",
    "fluid_level_floodedness",
    "fluid_level_spread",
    "lava",
    "temperature",
    "vegetation",
    "continents",
    "erosion",
    "depth",
    "ridges",
    "initial_density_without_jaggedness",
    "final_density",
    "vein_toggle",
    "vein_ridged",
    "vein_gap",
];

pub fn load(name: &str) -> Value {
    let path = format!("{VECTORS}{name}.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

pub fn array(v: &Value) -> &Vec<Value> {
    v.as_array().unwrap_or_else(|| panic!("not an array: {v}"))
}

pub fn i64_of(v: &Value) -> i64 {
    match v {
        Value::String(s) => s.parse().unwrap_or_else(|e| panic!("{s}: {e}")),
        other => other
            .as_i64()
            .unwrap_or_else(|| panic!("not an i64: {other}")),
    }
}

pub fn u64_of(v: &Value) -> u64 {
    match v {
        Value::String(s) => s.parse().unwrap_or_else(|e| panic!("{s}: {e}")),
        other => other
            .as_u64()
            .unwrap_or_else(|| panic!("not a u64: {other}")),
    }
}

pub fn f64_of(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

pub fn f64s(v: &Value) -> Vec<f64> {
    array(v).iter().map(f64_of).collect()
}

pub fn points(v: &Value) -> Vec<[f64; 3]> {
    array(v)
        .iter()
        .map(|p| {
            let p = f64s(p);
            [p[0], p[1], p[2]]
        })
        .collect()
}

pub fn same(a: f64, b: f64) -> bool {
    a == b || (a.is_nan() && b.is_nan())
}

pub fn ulps(a: f64, b: f64) -> u64 {
    if same(a, b) {
        return 0;
    }
    let key = |v: f64| {
        let bits = v.to_bits() as i64;
        if bits < 0 { i64::MIN - bits } else { bits }
    };
    key(a).abs_diff(key(b))
}

pub struct Pack {
    pub graph: Graph,
    pub router: Vec<(&'static str, NodeId)>,
    pub cell_width: i32,
    pub cell_height: i32,
    pub min_y: i32,
    pub height: i32,
}

impl Pack {
    pub fn options(&self, rounding: SplineRounding) -> Options {
        Options {
            cell_width: self.cell_width,
            cell_height: self.cell_height,
            rounding,
            precision: Precision::Double,
        }
    }

    pub fn roots(&self) -> Vec<NodeId> {
        self.router.iter().map(|(_, id)| *id).collect()
    }

    pub fn field(&self, name: &str) -> usize {
        self.router
            .iter()
            .position(|(n, _)| *n == name)
            .unwrap_or_else(|| panic!("no router field {name}"))
    }
}

struct Loader {
    graph: Graph,
    functions: HashMap<String, NodeId>,
}

fn file(kind: &str, name: &str) -> Value {
    let (namespace, path) = name.split_once(':').unwrap_or(("minecraft", name));
    let full = format!("{PACK}{namespace}/worldgen/{kind}/{path}.json");
    let text = std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{full}: {e}"))
}

fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    v.get(key).unwrap_or_else(|| panic!("missing {key} in {v}"))
}

impl Loader {
    fn noise(&mut self, v: &Value) -> NoiseId {
        let name = v
            .as_str()
            .unwrap_or_else(|| panic!("inline noise not supported: {v}"));
        if let Some(id) = self.graph.noise_id(name) {
            return id;
        }
        let def = file("noise", name);
        let first_octave = i32::try_from(i64_of(field(&def, "firstOctave"))).expect("octave");
        let params =
            NoiseParams::new(first_octave, f64s(field(&def, "amplitudes"))).expect("noise");
        self.graph.add_noise(name, params).expect("noise")
    }

    fn push(&mut self, node: Node) -> NodeId {
        self.graph.push(node).expect("node")
    }

    fn function(&mut self, v: &Value) -> NodeId {
        match v {
            Value::Number(n) => {
                let value = n.as_f64().expect("number");
                self.push(Node::Constant(value))
            }
            Value::String(name) => {
                if let Some(id) = self.functions.get(name) {
                    return *id;
                }
                let def = file("density_function", name);
                let id = self.function(&def);
                self.functions.insert(name.clone(), id);
                id
            }
            Value::Object(_) => self.object(v),
            other => panic!("bad density function {other}"),
        }
    }

    fn arg(&mut self, v: &Value, key: &str) -> NodeId {
        self.function(field(v, key))
    }

    fn object(&mut self, v: &Value) -> NodeId {
        let kind = field(v, "type").as_str().expect("type");
        let kind = kind.strip_prefix("minecraft:").unwrap_or(kind);
        let num = |key: &str| f64_of(field(v, key));
        let node = match kind {
            "constant" => Node::Constant(num("argument")),
            "noise" => Node::Noise {
                noise: self.noise(field(v, "noise")),
                xz_scale: num("xz_scale"),
                y_scale: num("y_scale"),
            },
            "shifted_noise" => Node::ShiftedNoise {
                noise: self.noise(field(v, "noise")),
                xz_scale: num("xz_scale"),
                y_scale: num("y_scale"),
                shift_x: self.arg(v, "shift_x"),
                shift_y: self.arg(v, "shift_y"),
                shift_z: self.arg(v, "shift_z"),
            },
            "shift_a" => Node::ShiftA(self.noise(field(v, "argument"))),
            "shift_b" => Node::ShiftB(self.noise(field(v, "argument"))),
            "shift" => Node::Shift(self.noise(field(v, "argument"))),
            "old_blended_noise" => Node::OldBlendedNoise(BlendedParams {
                xz_scale: num("xz_scale"),
                y_scale: num("y_scale"),
                xz_factor: num("xz_factor"),
                y_factor: num("y_factor"),
                smear_scale_multiplier: num("smear_scale_multiplier"),
            }),
            "y_clamped_gradient" => Node::YClampedGradient {
                from_y: i32::try_from(i64_of(field(v, "from_y"))).expect("from_y"),
                to_y: i32::try_from(i64_of(field(v, "to_y"))).expect("to_y"),
                from_value: num("from_value"),
                to_value: num("to_value"),
            },
            "add" | "mul" | "min" | "max" => Node::Binary {
                op: match kind {
                    "add" => BinaryOp::Add,
                    "mul" => BinaryOp::Mul,
                    "min" => BinaryOp::Min,
                    _ => BinaryOp::Max,
                },
                a: self.arg(v, "argument1"),
                b: self.arg(v, "argument2"),
            },
            "abs" | "square" | "cube" | "half_negative" | "quarter_negative" | "squeeze" => {
                Node::Unary {
                    op: match kind {
                        "abs" => UnaryOp::Abs,
                        "square" => UnaryOp::Square,
                        "cube" => UnaryOp::Cube,
                        "half_negative" => UnaryOp::HalfNegative,
                        "quarter_negative" => UnaryOp::QuarterNegative,
                        _ => UnaryOp::Squeeze,
                    },
                    input: self.arg(v, "argument"),
                }
            }
            "clamp" => Node::Clamp {
                input: self.arg(v, "input"),
                min: num("min"),
                max: num("max"),
            },
            "range_choice" => Node::RangeChoice {
                input: self.arg(v, "input"),
                min_inclusive: num("min_inclusive"),
                max_exclusive: num("max_exclusive"),
                when_in_range: self.arg(v, "when_in_range"),
                when_out_of_range: self.arg(v, "when_out_of_range"),
            },
            "spline" => match self.spline(field(v, "spline")) {
                SplineValue::Constant(value) => Node::Constant(value),
                SplineValue::Spline(id) => Node::Spline(id),
            },
            "weird_scaled_sampler" => Node::WeirdScaledSampler {
                input: self.arg(v, "input"),
                noise: self.noise(field(v, "noise")),
                rarity: match field(v, "rarity_value_mapper").as_str() {
                    Some("type_1") => Rarity::Type1,
                    _ => Rarity::Type2,
                },
            },
            "interpolated" | "flat_cache" | "cache_2d" | "cache_once" | "cache_all_in_cell" => {
                Node::Marker {
                    kind: match kind {
                        "interpolated" => Marker::Interpolated,
                        "flat_cache" => Marker::FlatCache,
                        "cache_2d" => Marker::Cache2d,
                        "cache_once" => Marker::CacheOnce,
                        _ => Marker::CacheAllInCell,
                    },
                    input: self.arg(v, "argument"),
                }
            }
            "blend_alpha" => Node::BlendAlpha,
            "blend_offset" => Node::BlendOffset,
            "beardifier" => Node::Beardifier,
            "blend_density" => Node::BlendDensity(self.arg(v, "argument")),
            other => panic!("unsupported density function type {other}"),
        };
        self.push(node)
    }

    fn spline(&mut self, v: &Value) -> SplineValue {
        if let Some(value) = v.as_f64() {
            return SplineValue::Constant(value);
        }
        let coordinate = self.arg(v, "coordinate");
        let points = array(field(v, "points"))
            .iter()
            .map(|p| SplinePoint {
                location: f64_of(field(p, "location")) as f32,
                value: self.spline(field(p, "value")),
                derivative: f64_of(field(p, "derivative")) as f32,
            })
            .collect::<Vec<_>>();
        if points.is_empty() {
            return SplineValue::Constant(0.0);
        }
        SplineValue::Spline(self.graph.add_spline(coordinate, points).expect("spline"))
    }
}

pub fn synthetic_pack() -> Pack {
    let settings = file("noise_settings", "lesslands_test:synthetic");
    let noise = field(&settings, "noise");
    let int = |key: &str| i32::try_from(i64_of(field(noise, key))).expect("noise setting");
    let router = field(&settings, "noise_router");
    let mut loader = Loader {
        graph: Graph::new(),
        functions: HashMap::new(),
    };
    let fields = ROUTER_FIELDS
        .iter()
        .map(|name| (*name, loader.function(field(router, name))))
        .collect();
    Pack {
        graph: loader.graph,
        router: fields,
        cell_width: int("size_horizontal") * 4,
        cell_height: int("size_vertical") * 4,
        min_y: int("min_y"),
        height: int("height"),
    }
}

pub fn pack_dir() -> PathBuf {
    PathBuf::from(PACK)
}
