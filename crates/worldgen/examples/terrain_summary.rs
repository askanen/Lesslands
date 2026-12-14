#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use lesslands_types::ChunkPos;
use lesslands_world::BlockStates;
use lesslands_worldgen::density::Precision;
use lesslands_worldgen::terrain::{Block, Stage};
use lesslands_worldgen::vanilla::{OVERWORLD, QUARTS_Y, VanillaGenerator};
use serde_json::{Value, json};

const USAGE: &str = "usage: terrain_summary --out DIR [--stage before|noise|surface|carvers] [--precision double|single] [--seeds LIST] [--grid N --step S | --chunk-list FILE] [--stride N]";
const FLOOR_LEVELS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Before,
    Stage(Stage),
}

struct Args {
    out: PathBuf,
    mode: Mode,
    precision: Precision,
    seeds: Vec<i64>,
    grid: i32,
    step: i32,
    chunk_list: Option<PathBuf>,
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
        mode: Mode::Stage(Stage::Carvers),
        precision: Precision::Single,
        seeds: vec![12345, -4_172_144_997_902_289_642, 8_675_309],
        grid: 20,
        step: 16,
        chunk_list: None,
        stride: 4,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let value = it.next().ok_or(USAGE)?;
        match flag.as_str() {
            "--out" => args.out = PathBuf::from(value),
            "--stage" => {
                args.mode = match value.as_str() {
                    "before" => Mode::Before,
                    "noise" => Mode::Stage(Stage::Noise),
                    "surface" => Mode::Stage(Stage::Surface),
                    "carvers" => Mode::Stage(Stage::Carvers),
                    _ => return Err(USAGE.into()),
                }
            }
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
            "--stride" => args.stride = value.parse().map_err(|_| USAGE)?,
            "--chunk-list" => args.chunk_list = Some(PathBuf::from(value)),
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
    for i in 0..grid {
        for j in 0..grid {
            out.push([(i - half) * step, (j - half) * step]);
        }
    }
    out
}

struct Palette(Vec<String>);

impl Palette {
    fn id(&mut self, name: &str) -> usize {
        match self.0.iter().position(|p| p == name) {
            Some(i) => i,
            None => {
                self.0.push(name.to_string());
                self.0.len() - 1
            }
        }
    }
}

fn short(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

fn old_blocks(density: &[f64]) -> Vec<Block> {
    let height = OVERWORLD.height as usize;
    let mut out = vec![Block::Air; 256 * height];
    for (i, slot) in out.iter_mut().enumerate() {
        let y = OVERWORLD.min_y + (i % height) as i32;
        let d = density.get(i).copied().unwrap_or(0.0);
        *slot = if y == OVERWORLD.min_y {
            Block::Bedrock
        } else if d > 0.0 {
            Block::Stone
        } else if y < OVERWORLD.sea_level {
            Block::Water
        } else {
            Block::Air
        };
    }
    out
}

struct Column {
    height: Option<i32>,
    top: Block,
    cover: Block,
    wet: bool,
}

fn scan(blocks: &[Block], column: usize) -> Column {
    let height = OVERWORLD.height as usize;
    let mut cover = None;
    let mut wet = false;
    for level in (0..height).rev() {
        let block = blocks
            .get(column * height + level)
            .copied()
            .unwrap_or(Block::Air);
        if block.is_air() {
            continue;
        }
        cover.get_or_insert(block);
        if block.is_solid() && block != Block::Ice {
            return Column {
                height: Some(OVERWORLD.min_y + level as i32),
                top: block,
                cover: cover.unwrap_or(block),
                wet,
            };
        }
        wet = true;
    }
    Column {
        height: None,
        top: Block::Air,
        cover: cover.unwrap_or(Block::Air),
        wet,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse()?;
    let states = BlockStates::vanilla()?;
    let chunk_list: Vec<[i32; 2]> = match &args.chunk_list {
        Some(path) => serde_json::from_str(&std::fs::read_to_string(path)?)?,
        None => chunks(args.grid, args.step),
    };
    let height = OVERWORLD.height as usize;
    std::fs::create_dir_all(&args.out)?;
    for seed in &args.seeds {
        let generator = VanillaGenerator::with_precision(&states, *seed, args.precision)?;
        let mut blocks_palette = Palette(Vec::new());
        let mut biome_palette = Palette(Vec::new());
        let mut rows = Vec::new();
        for [cx, cz] in &chunk_list {
            let pos = ChunkPos::new(*cx, *cz);
            let blocks = match args.mode {
                Mode::Before => old_blocks(&generator.density(pos)?),
                Mode::Stage(stage) => generator.terrain(pos, stage)?.blocks,
            };
            let quarts = generator.quart_biomes(pos)?;
            let biome = |x: usize, y: i32, z: usize| {
                let level = usize::try_from((y - OVERWORLD.min_y) >> 2).unwrap_or(0);
                quarts
                    .get(((x >> 2) * 4 + (z >> 2)) * QUARTS_Y + level.min(QUARTS_Y - 1))
                    .map_or("plains", |b| short(b.java_name()))
            };
            let (mut hs, mut tops, mut covers, mut wets) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for dz in (0..16).step_by(args.stride) {
                for dx in (0..16).step_by(args.stride) {
                    let c = scan(&blocks, dx * 16 + dz);
                    hs.push(c.height);
                    tops.push(blocks_palette.id(short(c.top.bedrock_name())));
                    covers.push(blocks_palette.id(short(c.cover.bedrock_name())));
                    wets.push(u8::from(c.wet));
                }
            }
            let mut surface = Vec::new();
            for qz in 0..4 {
                for qx in 0..4 {
                    let c = scan(&blocks, qx * 4 * 16 + qz * 4);
                    let y = c.height.unwrap_or(OVERWORLD.min_y);
                    surface.push(biome_palette.id(biome(qx * 4, y, qz * 4)));
                }
            }
            let mut counts: Vec<BTreeMap<usize, u32>> = vec![BTreeMap::new(); height / 16];
            let mut floor = [0u32; FLOOR_LEVELS];
            for column in 0..256 {
                let top = scan(&blocks, column).height.unwrap_or(OVERWORLD.min_y - 1);
                for level in 0..height {
                    let y = OVERWORLD.min_y + level as i32;
                    let block = blocks
                        .get(column * height + level)
                        .copied()
                        .unwrap_or(Block::Air);
                    let mut name = short(block.bedrock_name()).to_string();
                    if y < top && !block.is_solid() {
                        name.push_str("@under");
                    }
                    if block == Block::Bedrock
                        && let Some(slot) = floor.get_mut(level)
                    {
                        *slot += 1;
                    }
                    let id = blocks_palette.id(&name);
                    if let Some(section) = counts.get_mut(level / 16) {
                        *section.entry(id).or_insert(0) += 1;
                    }
                }
            }
            let bands: Vec<Vec<u64>> = counts
                .iter()
                .map(|m| {
                    m.iter()
                        .flat_map(|(k, v)| [*k as u64, u64::from(*v)])
                        .collect()
                })
                .collect();
            rows.push(json!({
                "cx": cx, "cz": cz, "height": hs, "top": tops, "cover": covers, "wet": wets,
                "surface": surface, "bands": bands, "floor": floor,
            }));
        }
        let stage = match args.mode {
            Mode::Before => "before (stone, water below sea level, one bedrock layer)".to_string(),
            Mode::Stage(stage) => format!("{stage:?}"),
        };
        let meta = json!({
            "kind": "lesslands-terrain",
            "generator": "crates/worldgen/examples/terrain_summary.rs",
            "stage": stage,
            "precision": format!("{:?}", args.precision),
            "format": "bds-golden summary fields: height, top, cover, wet, surface, bands, floor (same definitions, Bedrock block names)",
        });
        let out: Value = json!({
            "meta": meta, "seed": seed.to_string(), "min_y": OVERWORLD.min_y, "stride": args.stride,
            "block_palette": blocks_palette.0, "biome_palette": biome_palette.0, "chunks": rows,
        });
        std::fs::write(
            args.out.join(format!("lesslands_{seed}.json")),
            serde_json::to_string(&out)?,
        )?;
    }
    Ok(())
}
