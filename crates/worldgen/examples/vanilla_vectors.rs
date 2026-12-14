#![forbid(unsafe_code)]

use std::path::PathBuf;

use lesslands_types::ChunkPos;
use lesslands_world::BlockStates;
use lesslands_worldgen::density::Precision;
use lesslands_worldgen::vanilla::{JAVA_VERSION, OVERWORLD, QUARTS_Y, VanillaGenerator};
use serde_json::{Value, json};

const USAGE: &str = "usage: vanilla_vectors --out DIR [--precision double|single] [--seeds LIST] [--grid N --step S] [--qy LIST] [--stride N]";

struct Args {
    out: PathBuf,
    precision: Precision,
    seeds: Vec<i64>,
    grid: i32,
    step: i32,
    levels: Vec<i32>,
    stride: usize,
}

fn list<T: std::str::FromStr>(value: &str) -> Result<Vec<T>, String> {
    value
        .split(',')
        .map(|v| v.trim().parse().map_err(|_| format!("bad value {v}")))
        .collect()
}

fn parse() -> Result<Args, String> {
    let mut args = Args {
        out: PathBuf::new(),
        precision: Precision::Double,
        seeds: vec![12345, -4_172_144_997_902_289_642, 8_675_309],
        grid: 20,
        step: 16,
        levels: vec![15, -8, 40],
        stride: 4,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let value = it.next().ok_or(USAGE)?;
        match flag.as_str() {
            "--out" => args.out = PathBuf::from(value),
            "--precision" => {
                args.precision = match value.as_str() {
                    "double" => Precision::Double,
                    "single" => Precision::Single,
                    _ => return Err(USAGE.into()),
                }
            }
            "--seeds" => args.seeds = list(&value)?,
            "--grid" => args.grid = value.parse().map_err(|_| USAGE)?,
            "--step" => args.step = value.parse().map_err(|_| USAGE)?,
            "--qy" => args.levels = list(&value)?,
            "--stride" => args.stride = value.parse().map_err(|_| USAGE)?,
            _ => return Err(USAGE.into()),
        }
    }
    if args.out.as_os_str().is_empty() || args.stride == 0 || 16 % args.stride != 0 {
        return Err(USAGE.into());
    }
    Ok(args)
}

fn chunks(grid: i32, step: i32) -> Vec<[i32; 2]> {
    let half = grid / 2;
    let mut out = Vec::new();
    for j in 0..grid {
        for i in 0..grid {
            out.push([(i - half) * step, (j - half) * step]);
        }
    }
    out
}

fn top(density: &[f64], column: usize) -> Option<i32> {
    let height = OVERWORLD.height as usize;
    density
        .get(column * height..(column + 1) * height)?
        .iter()
        .rposition(|d| *d > 0.0)
        .map(|y| OVERWORLD.min_y + y as i32)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse()?;
    let states = BlockStates::vanilla()?;
    let chunk_list = chunks(args.grid, args.step);
    let mut palette: Vec<&'static str> = Vec::new();
    let mut index_of = |name: &'static str| match palette.iter().position(|p| *p == name) {
        Some(i) => i,
        None => {
            palette.push(name);
            palette.len() - 1
        }
    };
    let mut biome_seeds = Vec::new();
    let mut height_seeds = Vec::new();
    for seed in &args.seeds {
        let generator = VanillaGenerator::with_precision(&states, *seed, args.precision)?;
        let mut biome_chunks = Vec::new();
        let mut heights = Vec::new();
        for [cx, cz] in &chunk_list {
            let pos = ChunkPos::new(*cx, *cz);
            let density = generator.density(pos)?;
            let quarts = generator.quart_biomes(pos)?;
            let biome = |qx: usize, qy: i32, qz: usize| {
                let level = usize::try_from(qy - OVERWORLD.min_y / 4).unwrap_or(0);
                quarts
                    .get((qx * 4 + qz) * QUARTS_Y + level.min(QUARTS_Y - 1))
                    .map_or("minecraft:plains", |b| b.java_name())
            };
            let mut levels = serde_json::Map::new();
            for qy in &args.levels {
                let mut row = Vec::new();
                for qz in 0..4 {
                    for qx in 0..4 {
                        row.push(index_of(biome(qx, *qy, qz)));
                    }
                }
                levels.insert(qy.to_string(), json!(row));
            }
            let mut ys = Vec::new();
            let mut surface = Vec::new();
            for qz in 0..4 {
                for qx in 0..4 {
                    let y = top(&density, qx * 4 * 16 + qz * 4);
                    ys.push(y);
                    surface.push(index_of(biome(qx, y.unwrap_or(OVERWORLD.min_y) >> 2, qz)));
                }
            }
            biome_chunks.push(json!({"cx": cx, "cz": cz, "levels": levels, "surface": {"y": ys, "biomes": surface}}));
            let mut row = Vec::new();
            for dz in (0..16).step_by(args.stride) {
                for dx in (0..16).step_by(args.stride) {
                    row.push(top(&density, dx * 16 + dz));
                }
            }
            heights.push(row);
        }
        biome_seeds.push(json!({"seed": seed.to_string(), "chunks": biome_chunks}));
        height_seeds.push(json!({"seed": seed.to_string(), "heights": heights}));
    }
    let meta = json!({
        "generator": "crates/worldgen/examples/vanilla_vectors.rs",
        "oracle": "lesslands",
        "java_version": JAVA_VERSION,
        "precision": format!("{:?}", args.precision),
        "biome_search": "quantized parameters, warm start reset per chunk, as VanillaGenerator",
    });
    std::fs::create_dir_all(&args.out)?;
    let biomes: Value = json!({"meta": meta, "min_y": OVERWORLD.min_y, "levels": args.levels, "palette": palette, "seeds": biome_seeds});
    let height: Value =
        json!({"meta": meta, "stride": args.stride, "chunks": chunk_list, "seeds": height_seeds});
    std::fs::write(
        args.out.join("biomes.json"),
        serde_json::to_string(&biomes)?,
    )?;
    std::fs::write(
        args.out.join("height.json"),
        serde_json::to_string(&height)?,
    )?;
    Ok(())
}
