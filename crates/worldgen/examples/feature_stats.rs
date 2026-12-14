#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lesslands_types::ChunkPos;
use lesslands_world::chunk::{MAX_Y, MIN_Y};
use lesslands_world::{
    BlockStates, Chunk, ChunkReady, ChunkRequest, ChunkSource, PropertyValue, RegionId,
    RequesterId, StateId,
};
use lesslands_worldgen::decorate::{Area, Logs, Snapshot, WriteLog};
use lesslands_worldgen::pipeline::{self, Staged};
use lesslands_worldgen::vanilla::{VanillaGenerator, all_bedrock_biomes};
use lesslands_worldgen::{GenerateError, Generator, Service, Settings};
use serde_json::{Value, json};

const BAND: i32 = 16;
const SEA: i32 = 63;

const TERRAIN: [&str; 32] = [
    "stone",
    "granite",
    "diorite",
    "andesite",
    "deepslate",
    "tuff",
    "calcite",
    "bedrock",
    "dirt",
    "coarse_dirt",
    "dirt_with_roots",
    "grass_block",
    "podzol",
    "mycelium",
    "mud",
    "clay",
    "sand",
    "red_sand",
    "sandstone",
    "red_sandstone",
    "gravel",
    "snow",
    "powder_snow",
    "packed_ice",
    "hardened_clay",
    "dripstone_block",
    "smooth_basalt",
    "magma",
    "raw_iron_block",
    "raw_copper_block",
    "suspicious_sand",
    "suspicious_gravel",
];

const PLANTS: [&str; 37] = [
    "short_grass",
    "tall_grass",
    "fern",
    "large_fern",
    "dandelion",
    "poppy",
    "blue_orchid",
    "allium",
    "azure_bluet",
    "red_tulip",
    "orange_tulip",
    "white_tulip",
    "pink_tulip",
    "oxeye_daisy",
    "cornflower",
    "lily_of_the_valley",
    "sunflower",
    "lilac",
    "rose_bush",
    "peony",
    "reeds",
    "pumpkin",
    "sweet_berry_bush",
    "brown_mushroom",
    "red_mushroom",
    "deadbush",
    "cactus",
    "waterlily",
    "seagrass",
    "kelp",
    "pink_petals",
    "short_dry_grass",
    "tall_dry_grass",
    "bush",
    "firefly_bush",
    "leaf_litter",
    "wildflowers",
];

fn is_terrain(name: &str) -> bool {
    TERRAIN.contains(&name)
        || name.ends_with("_terracotta")
        || name.ends_with("_ore")
        || name.starts_with("infested_")
}

fn is_log(name: &str) -> bool {
    name.ends_with("_log") && !name.starts_with("stripped_")
}

fn is_leaves(name: &str) -> bool {
    name.ends_with("leaves")
}

struct Crude {
    inner: VanillaGenerator,
    stone: StateId,
    grass: StateId,
    dirt: StateId,
    sand: StateId,
    water: StateId,
}

impl Crude {
    fn new(inner: VanillaGenerator, states: &BlockStates) -> Result<Self, Box<dyn Error>> {
        let get = |name: &str| {
            states
                .default_state(name)
                .ok_or_else(|| format!("no state {name}"))
        };
        Ok(Self {
            inner,
            stone: get("minecraft:stone")?,
            grass: get("minecraft:grass_block")?,
            dirt: get("minecraft:dirt")?,
            sand: get("minecraft:sand")?,
            water: get("minecraft:water")?,
        })
    }

    fn cover(&self, chunk: &mut Chunk) {
        for x in 0..16u8 {
            for z in 0..16u8 {
                let mut depth = 0;
                let mut wet = false;
                for y in (MIN_Y..=MAX_Y).rev() {
                    let Some(state) = chunk.block(x, y, z) else {
                        continue;
                    };
                    if state == self.water {
                        wet = true;
                        continue;
                    }
                    if state != self.stone {
                        if depth > 0 {
                            break;
                        }
                        continue;
                    }
                    let next = match (depth, wet || y < SEA - 1) {
                        (0, false) => self.grass,
                        (_, true) => self.sand,
                        _ => self.dirt,
                    };
                    let _ = chunk.set_block(x, y, z, next);
                    depth += 1;
                    if depth == 4 {
                        break;
                    }
                }
            }
        }
    }
}

impl Generator for Crude {
    fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
        pipeline::alone(self, pos)
    }

    fn staged(&self) -> Option<&dyn Staged> {
        Some(self)
    }
}

impl Staged for Crude {
    fn terrain(&self, pos: ChunkPos) -> Result<Snapshot, GenerateError> {
        let mut chunk = self.inner.terrain_chunk(pos)?;
        self.cover(&mut chunk);
        Ok(Snapshot::new(chunk))
    }

    fn decorate(&self, pos: ChunkPos, area: &Area) -> Result<WriteLog, GenerateError> {
        self.inner.decorate(pos, area)
    }

    fn finish(
        &self,
        pos: ChunkPos,
        terrain: &Snapshot,
        logs: &Logs,
    ) -> Result<Chunk, GenerateError> {
        self.inner.finish(pos, terrain, logs)
    }
}

#[derive(Default)]
struct BiomeStats {
    chunks: u64,
    trunks: u64,
    logs: u64,
    leaves: u64,
}

#[derive(Default)]
struct Stats {
    chunks: u64,
    ores: BTreeMap<String, Vec<u64>>,
    logs: BTreeMap<String, u64>,
    leaves: BTreeMap<String, u64>,
    plants: BTreeMap<String, u64>,
    biomes: BTreeMap<String, BiomeStats>,
    cover: BTreeMap<String, u64>,
    top: BTreeMap<String, u64>,
    leaf_states: BTreeSet<String>,
}

struct Names {
    blocks: HashMap<StateId, (String, String)>,
    biomes: HashMap<u32, &'static str>,
}

impl Names {
    fn new() -> Self {
        let biomes = all_bedrock_biomes()
            .map(|(b, id)| {
                (
                    u32::from(id.0),
                    b.java_name().trim_start_matches("minecraft:"),
                )
            })
            .collect();
        Self {
            blocks: HashMap::new(),
            biomes,
        }
    }
}

fn block_name<'a>(
    blocks: &'a mut HashMap<StateId, (String, String)>,
    states: &BlockStates,
    id: StateId,
) -> &'a (String, String) {
    blocks.entry(id).or_insert_with(|| match states.state(id) {
        Some(s) => {
            let name = s.name.trim_start_matches("minecraft:").to_string();
            let mut props: Vec<String> = s
                .properties
                .iter()
                .map(|(k, v)| format!("{k}={}", value(v)))
                .collect();
            props.sort();
            (name, format!("[{}]", props.join(",")))
        }
        None => ("invalid".to_string(), String::new()),
    })
}

fn value(v: &PropertyValue) -> String {
    match v {
        PropertyValue::Byte(b) => b.to_string(),
        PropertyValue::Short(s) => s.to_string(),
        PropertyValue::Int(i) => i.to_string(),
        PropertyValue::String(s) => s.to_string(),
    }
}

impl Stats {
    fn add(&mut self, chunk: &Chunk, states: &BlockStates, names: &mut Names) {
        self.chunks += 1;
        let bands = ((MAX_Y - MIN_Y + 1) / BAND) as usize;
        let Names { blocks, biomes } = names;
        let mut get = |x: u8, y: i32, z: u8| -> (String, String) {
            chunk.block(x, y, z).map_or_else(
                || ("air".into(), String::new()),
                |id| block_name(blocks, states, id).clone(),
            )
        };
        let mut height = MIN_Y;
        for y in (MIN_Y..=MAX_Y).rev() {
            if is_terrain(&get(8, y, 8).0) {
                height = y;
                break;
            }
        }
        let biome = chunk
            .biome(8, height, 8)
            .and_then(|b| biomes.get(&u32::from(b.0)).copied())
            .unwrap_or("none")
            .to_string();
        let entry = self.biomes.entry(biome).or_default();
        entry.chunks += 1;
        for x in 0..16u8 {
            for z in 0..16u8 {
                let mut cover = None;
                let mut top = None;
                for y in (MIN_Y..=MAX_Y).rev() {
                    let (n, props) = get(x, y, z);
                    if n == "air" {
                        continue;
                    }
                    if cover.is_none() {
                        cover = Some(n.clone());
                    }
                    if top.is_none() && is_terrain(&n) {
                        top = Some(n.clone());
                    }
                    if n.ends_with("_ore") {
                        let row = self.ores.entry(n).or_insert_with(|| vec![0; bands]);
                        if let Some(slot) = row.get_mut(((y - MIN_Y) / BAND) as usize) {
                            *slot += 1;
                        }
                    } else if is_log(&n) {
                        *self.logs.entry(n).or_default() += 1;
                        entry.logs += 1;
                        if y > MIN_Y && is_terrain(&get(x, y - 1, z).0) {
                            entry.trunks += 1;
                        }
                    } else if is_leaves(&n) {
                        self.leaf_states.insert(format!("{n}{props}"));
                        *self.leaves.entry(n).or_default() += 1;
                        entry.leaves += 1;
                    } else if PLANTS.contains(&n.as_str()) {
                        *self.plants.entry(n).or_default() += 1;
                    }
                }
                *self
                    .cover
                    .entry(cover.unwrap_or_else(|| "air".into()))
                    .or_default() += 1;
                *self
                    .top
                    .entry(top.unwrap_or_else(|| "air".into()))
                    .or_default() += 1;
            }
        }
    }

    fn json(&self) -> Value {
        let biomes: BTreeMap<_, _> = self
            .biomes
            .iter()
            .map(|(k, b)| {
                (
                    k.clone(),
                    json!({"chunks": b.chunks, "trunks": b.trunks, "logs": b.logs, "leaves": b.leaves}),
                )
            })
            .collect();
        let bands: Vec<i32> = (MIN_Y..=MAX_Y).step_by(BAND as usize).collect();
        json!({
            "chunks": self.chunks,
            "bands": bands,
            "ores": self.ores,
            "logs": self.logs,
            "leaves": self.leaves,
            "plants": self.plants,
            "biomes": biomes,
            "cover": self.cover,
            "top": self.top,
            "leaf_states": self.leaf_states,
        })
    }
}

fn grid(n: i32, step: i32) -> Vec<ChunkPos> {
    let half = n / 2;
    let mut out = Vec::new();
    for j in 0..n {
        for i in 0..n {
            out.push(ChunkPos::new((i - half) * step, (j - half) * step));
        }
    }
    out
}

fn collect(
    generator: Arc<dyn Generator>,
    chunks: &[ChunkPos],
    states: &BlockStates,
) -> Result<(Stats, Duration), Box<dyn Error>> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let service = Service::start(
        Settings {
            threads,
            per_player_rate: 100_000,
            per_player_burst: 100_000,
            per_player_in_flight: 4096,
            queue: 4096,
            cache_bytes: 512 << 20,
            outbox: 4096,
            radius_limit: 1 << 16,
        },
        generator,
    )?;
    let requester = RequesterId(1);
    service.update_interest(requester, ChunkPos::new(0, 0), None);
    let start = Instant::now();
    for &pos in chunks {
        service.request(ChunkRequest {
            pos,
            requester,
            region: RegionId(0),
        })?;
    }
    let mut stats = Stats::default();
    let mut names = Names::new();
    let mut got = 0;
    let mut batch = Vec::new();
    while got < chunks.len() {
        service.drain_ready(RegionId(0), 256, &mut batch);
        for ready in batch.drain(..) {
            match ready {
                ChunkReady::Generated(chunk) | ChunkReady::Loaded(chunk) => {
                    stats.add(&chunk, states, &mut names);
                }
                ChunkReady::Refused(pos, why) => return Err(format!("{pos:?}: {why:?}").into()),
            }
            got += 1;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok((stats, start.elapsed()))
}

fn per_chunk(v: u64, chunks: u64) -> f64 {
    v as f64 / chunks.max(1) as f64
}

fn compare(ours: &Value, bds: &Value, crude: &Value) {
    let n = |v: &Value| v["chunks"].as_u64().unwrap_or(0);
    let (a, b, c) = (n(ours), n(bds), n(crude));
    let km2 = |chunks: u64| chunks as f64 * 256.0 / 1_000_000.0;
    println!("chunks: lesslands {a}, bds {b}");
    println!("\nores per km2 by band (lesslands / bds):");
    let bands: Vec<i64> = bds["bands"]
        .as_array()
        .map(|v| v.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let mut ores: BTreeSet<String> = BTreeSet::new();
    for side in [ours, bds] {
        if let Some(map) = side["ores"].as_object() {
            ores.extend(map.keys().cloned());
        }
    }
    for ore in &ores {
        let row = |side: &Value, chunks: u64| -> Vec<f64> {
            side["ores"][ore.as_str()]
                .as_array()
                .map(|v| {
                    v.iter()
                        .map(|x| x.as_u64().unwrap_or(0) as f64 / km2(chunks).max(1e-9))
                        .collect()
                })
                .unwrap_or_else(|| vec![0.0; bands.len()])
        };
        let (l, r) = (row(ours, a), row(bds, b));
        let total = |v: &[f64]| v.iter().sum::<f64>();
        let cells: Vec<String> = bands
            .iter()
            .enumerate()
            .filter_map(|(i, y)| {
                let x = l.get(i).copied().unwrap_or(0.0);
                let z = r.get(i).copied().unwrap_or(0.0);
                (x > 0.0 || z > 0.0).then(|| format!("{y}:{x:.0}/{z:.0}"))
            })
            .collect();
        println!(
            "  {ore}: total {:.0}/{:.0}  {}",
            total(&l),
            total(&r),
            cells.join(" ")
        );
    }
    println!("\ntrunks per chunk by biome (crude surface / bds), chunks in brackets:");
    let mut biomes: BTreeSet<String> = BTreeSet::new();
    for side in [crude, bds] {
        if let Some(map) = side["biomes"].as_object() {
            biomes.extend(map.keys().cloned());
        }
    }
    for biome in &biomes {
        let f = |side: &Value, key: &str| side["biomes"][biome.as_str()][key].as_u64().unwrap_or(0);
        let (lc, bc) = (f(crude, "chunks"), f(bds, "chunks"));
        println!(
            "  {biome}: trunks {:.1}/{:.1}, leaves {:.0}/{:.0} [{lc}/{bc}]",
            per_chunk(f(crude, "trunks"), lc),
            per_chunk(f(bds, "trunks"), bc),
            per_chunk(f(crude, "leaves"), lc),
            per_chunk(f(bds, "leaves"), bc),
        );
    }
    for key in ["cover", "top"] {
        println!("\n{key} blocks, share of columns (lesslands / crude / bds):");
        let mut names: BTreeSet<String> = BTreeSet::new();
        for side in [ours, crude, bds] {
            if let Some(map) = side[key].as_object() {
                names.extend(map.keys().cloned());
            }
        }
        let share = |side: &Value, name: &str, chunks: u64| {
            side[key][name].as_u64().unwrap_or(0) as f64 * 100.0 / (chunks.max(1) * 256) as f64
        };
        let mut rows: Vec<(f64, String)> = names
            .iter()
            .map(|name| {
                let s = share(bds, name, b)
                    .max(share(ours, name, a))
                    .max(share(crude, name, c));
                (s, name.clone())
            })
            .collect();
        rows.sort_by(|x, y| y.0.total_cmp(&x.0));
        for (_, name) in rows.iter().take(14) {
            println!(
                "  {name}: {:.2} % / {:.2} % / {:.2} %",
                share(ours, name, a),
                share(crude, name, c),
                share(bds, name, b)
            );
        }
    }
    println!("\nplants per chunk (crude / bds):");
    let mut plants: BTreeSet<String> = BTreeSet::new();
    for side in [crude, bds] {
        if let Some(map) = side["plants"].as_object() {
            plants.extend(map.keys().cloned());
        }
    }
    for p in &plants {
        let f = |side: &Value| side["plants"][p.as_str()].as_u64().unwrap_or(0);
        println!(
            "  {p}: {:.2} / {:.2}",
            per_chunk(f(crude), c),
            per_chunk(f(bds), b)
        );
    }
    println!(
        "\nleaf states: lesslands {} / bds {}",
        crude["leaf_states"], bds["leaf_states"]
    );
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let mut seed = 12345i64;
    let mut bds = None;
    let mut out = None;
    let mut n = 20;
    let mut step = 16;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seed" => seed = args.next().ok_or("--seed needs a value")?.parse()?,
            "--bds" => bds = args.next(),
            "--out" => out = args.next(),
            "--grid" => n = args.next().ok_or("--grid needs a value")?.parse()?,
            "--step" => step = args.next().ok_or("--step needs a value")?.parse()?,
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    let states = BlockStates::vanilla()?;
    let chunks = grid(n, step);
    let plain = VanillaGenerator::new(&states, seed)?;
    let crude = Crude::new(plain.reseeded(seed), &states)?;
    let (ours, t1) = collect(Arc::new(plain), &chunks, &states)?;
    let (rough, t2) = collect(Arc::new(crude), &chunks, &states)?;
    eprintln!(
        "{} chunks: {:.1} s plain, {:.1} s crude surface",
        chunks.len(),
        t1.as_secs_f64(),
        t2.as_secs_f64()
    );
    let ours = ours.json();
    let rough = rough.json();
    let doc = json!({
        "meta": {
            "kind": "lesslands-features",
            "generator": "crates/worldgen/examples/feature_stats.rs",
            "seed": seed.to_string(),
            "crude": "same chunks with the top 4 stone blocks of each column turned into grass and dirt, or sand under water and below sea level, before decoration",
        },
        "stats": ours,
        "crude": rough,
    });
    if let Some(path) = out {
        std::fs::write(path, serde_json::to_string_pretty(&doc)?)?;
    }
    if let Some(path) = bds {
        let raw = std::fs::read_to_string(path)?;
        let theirs: Value = serde_json::from_str(&raw)?;
        compare(&doc["stats"], &theirs["stats"], &doc["crude"]);
    }
    Ok(())
}
