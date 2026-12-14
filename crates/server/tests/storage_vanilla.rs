#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lesslands_server::config::Config;
use lesslands_server::persist::{self, Persisting, VANILLA_GENERATOR, VANILLA_VERSION};
use lesslands_storage::{
    Blocks, Opened, Options, Settings, Stats, Storage, StoreError, WorldStore,
};
use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::{
    BlockStates, Chunk, ChunkReady, ChunkRequest, ChunkSource, Region, RegionId, RequesterId,
};
use lesslands_worldgen::vanilla::VanillaGenerator;
use lesslands_worldgen::{Generator, Service};

type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;
type TestResult = AnyResult<()>;

const SEED: i64 = 4242;
const WAIT: Duration = Duration::from_secs(120);

struct TempWorld(PathBuf);

impl Drop for TempWorld {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn parse(text: &str) -> AnyResult<Config> {
    Config::parse(text.as_bytes()).map_err(|e| e.to_string().into())
}

fn vanilla_config() -> AnyResult<Config> {
    parse(&format!(
        "[world]\ngenerator = \"vanilla\"\nseed = {SEED}\n"
    ))
}

fn open(
    dir: &Path,
    config: &Config,
    states: &BlockStates,
) -> Result<(WorldStore, Opened), StoreError> {
    WorldStore::open(
        dir,
        &persist::identity(config),
        BlockPos::new(8, 64, 8),
        Arc::new(Blocks::new(states)),
        Options::default(),
        Arc::new(|_, _| {}),
    )
}

struct Server {
    storage: Storage,
    source: lesslands_storage::DiskSource,
}

fn start(store: WorldStore, generator: &Arc<VanillaGenerator>) -> AnyResult<Server> {
    let storage = Storage::start(store, Settings::default(), Arc::new(|_, _| {}))?;
    let generation = Service::start(
        lesslands_worldgen::Settings {
            threads: 2,
            ..lesslands_worldgen::Settings::default()
        },
        Arc::new(Persisting::new(Arc::clone(generator), storage.saver())),
    )?;
    let source = storage.source(Arc::new(generation));
    Ok(Server { storage, source })
}

fn fetch(source: &dyn ChunkSource, positions: &[ChunkPos]) -> AnyResult<Vec<ChunkReady>> {
    for pos in positions {
        source
            .request(ChunkRequest {
                pos: *pos,
                requester: RequesterId(1),
                region: RegionId(0),
            })
            .map_err(|e| format!("{e:?}"))?;
    }
    let mut out = Vec::new();
    let give_up = Instant::now() + WAIT;
    while out.len() < positions.len() {
        if Instant::now() > give_up {
            return Err(format!("{} of {} chunks", out.len(), positions.len()).into());
        }
        source.drain_ready(RegionId(0), positions.len(), &mut out);
        std::thread::sleep(Duration::from_millis(2));
    }
    out.sort_by_key(|r| (r.pos().x, r.pos().z));
    Ok(out)
}

fn chunk(ready: ChunkReady) -> AnyResult<(bool, Chunk)> {
    match ready {
        ChunkReady::Loaded(c) => Ok((true, c)),
        ChunkReady::Generated(c) => Ok((false, c)),
        ChunkReady::Refused(pos, why) => Err(format!("{pos:?} refused: {why}").into()),
    }
}

#[test]
fn a_vanilla_world_keeps_its_edits_and_its_terrain_across_a_restart() -> TestResult {
    let dir = TempWorld(
        std::env::temp_dir().join(format!("lesslands-vanilla-world-{}", std::process::id())),
    );
    let _ = std::fs::remove_dir_all(&dir.0);
    let states = BlockStates::vanilla()?;
    let air = states.air();
    let generator = Arc::new(VanillaGenerator::new(&states, SEED)?);
    let config = vanilla_config()?;
    let identity = persist::identity(&config);
    assert_eq!(
        (
            identity.generator.as_str(),
            identity.generator_version,
            identity.seed
        ),
        (VANILLA_GENERATOR, VANILLA_VERSION, SEED)
    );
    let edited = ChunkPos::new(0, 0);
    let untouched = ChunkPos::new(1, 0);
    let generated = [generator.generate(edited)?, generator.generate(untouched)?];

    let (store, opened) = open(&dir.0, &config, &states)?;
    assert_eq!(opened, Opened::Created);
    let server = start(store, &generator)?;
    let first: Vec<(bool, Chunk)> = fetch(&server.source, &[edited, untouched])?
        .into_iter()
        .map(chunk)
        .collect::<AnyResult<_>>()?;
    assert!(first.iter().all(|(loaded, _)| !loaded));
    assert_eq!(
        first.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>(),
        generated
    );

    let mut region = Region::whole_world(16);
    for (_, c) in first {
        region.adopt(c)?;
    }
    let top = generated[0].highest_block(5, 9).ok_or("no block")?;
    let broken = BlockPos::new(5, top, 9);
    assert_ne!(region.block(broken), Some(air));
    region.set_block(broken, air)?;
    let saver = server.storage.saver();
    for pos in region.dirty_chunks() {
        let copy = region.clean(pos).cloned().ok_or("not dirty")?;
        assert!(saver.save(copy));
    }
    saver.flush();
    drop(server.source);
    let stats: Stats = server.storage.close();
    assert_eq!(stats.failed, 0);
    assert!(stats.saved >= 2, "{stats:?}");

    for (other, field) in [
        (
            parse(&format!(
                "[world]\ngenerator = \"vanilla\"\nseed = {}\n",
                SEED + 1
            ))?,
            "seed",
        ),
        (
            parse(&format!("[world]\ngenerator = \"flat\"\nseed = {SEED}\n"))?,
            "generator",
        ),
    ] {
        match open(&dir.0, &other, &states) {
            Err(StoreError::Mismatch { field: f, .. }) => assert_eq!(f, field),
            other => return Err(format!("{field}: {other:?}").into()),
        }
    }

    let (store, opened) = open(&dir.0, &config, &states)?;
    assert_eq!(
        opened,
        Opened::Existing {
            previous_version: VANILLA_VERSION
        }
    );
    assert_eq!(store.meta().seed, SEED);
    assert_eq!(store.meta().generator, VANILLA_GENERATOR);
    let server = start(store, &generator)?;
    let again: Vec<(bool, Chunk)> = fetch(&server.source, &[edited, untouched])?
        .into_iter()
        .map(chunk)
        .collect::<AnyResult<_>>()?;
    assert!(again.iter().all(|(loaded, _)| *loaded), "not from disk");
    let [(_, edited_back), (_, untouched_back)] =
        <[(bool, Chunk); 2]>::try_from(again).map_err(|_| "two chunks")?;
    assert_eq!(edited_back.block(5, top, 9), Some(air));
    assert_eq!(untouched_back, generated[1]);
    let mut expected = generated[0].clone();
    expected.set_block(5, top, 9, air)?;
    assert_eq!(edited_back, expected);
    let stats = server.storage.stats();
    assert_eq!(stats.generated, 0, "{stats:?}");
    drop(server.source);
    server.storage.close();
    Ok(())
}
