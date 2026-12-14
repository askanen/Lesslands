#![forbid(unsafe_code)]

mod common;

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use common::*;
use lesslands_storage::region::{RegionPos, Write};
use lesslands_storage::store::REGION_DIR;
use lesslands_storage::{DiskError, Settings, Severity, Storage, encode_record};
use lesslands_types::ChunkPos;
use lesslands_world::{Chunk, ChunkReady, ChunkSource, StateId};

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

fn copy_dir(from: &Path, to: &Path) -> TestResult {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn world(dir: &Path, rewrite: bool) -> AnyResult<HashMap<ChunkPos, Vec<Chunk>>> {
    let (states, blocks, flat) = vanilla()?;
    let lines = Arc::new(Lines::default());
    let mut store = open(dir, &blocks, lines.log())?;
    let ids: Vec<StateId> = [
        "minecraft:stone",
        "minecraft:gold_block",
        "minecraft:glass",
        "minecraft:sand",
    ]
    .iter()
    .filter_map(|n| states.default_state(n))
    .collect();
    let mut versions: HashMap<ChunkPos, Vec<Chunk>> = HashMap::new();
    let positions: Vec<ChunkPos> = (0..24)
        .map(|n| ChunkPos::new(n % 6 * 9 - 20, n / 6 * 11 - 15))
        .collect();
    let rounds = if rewrite { 3 } else { 1 };
    for round in 0..rounds {
        for batch in positions.chunks(5) {
            let mut by_region: HashMap<RegionPos, Vec<(ChunkPos, Vec<u8>)>> = HashMap::new();
            for &pos in batch {
                let mut chunk = flat.generate(pos);
                for (k, id) in ids.iter().enumerate() {
                    let y = -50 + i32::try_from(k)? * 7 + round * 2;
                    chunk.set_block(u8::try_from((pos.x & 15) as usize)?, y, (k as u8) * 3, *id)?;
                }
                let record = encode_record(&chunk, &blocks, 1, 1)?;
                by_region
                    .entry(RegionPos::of(pos))
                    .or_default()
                    .push((pos, record));
                versions.entry(pos).or_default().push(chunk);
            }
            for (region, records) in by_region {
                let writes: Vec<Write<'_>> = records
                    .iter()
                    .map(|(pos, record)| Write {
                        pos: *pos,
                        record,
                        version: 1,
                    })
                    .collect();
                store.commit(region, &writes)?;
            }
        }
    }
    Ok(versions)
}

fn damage(dir: &Path, rng: &mut Lcg) -> AnyResult<String> {
    let mut files: Vec<_> = fs::read_dir(dir.join(REGION_DIR))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    files.sort();
    let path = files
        .get(usize::try_from(rng.below(files.len() as u64))?)
        .ok_or("no region file")?
        .clone();
    let mut bytes = fs::read(&path)?;
    let len = bytes.len() as u64;
    let what = match rng.below(4) {
        0 => {
            let cut = usize::try_from(rng.below(len))?;
            bytes.truncate(cut);
            format!("truncate at {cut}")
        }
        1 => {
            let n = 1 + rng.below(8);
            for _ in 0..n {
                let at = usize::try_from(rng.below(len))?;
                if let Some(b) = bytes.get_mut(at) {
                    *b ^= 1 << rng.below(8);
                }
            }
            format!("{n} bit flips")
        }
        2 => {
            let at = usize::try_from(rng.below(len))?;
            let n = usize::try_from(1 + rng.below(4096))?;
            for b in bytes.iter_mut().skip(at).take(n) {
                *b = 0;
            }
            format!("{n} zero bytes at {at}")
        }
        _ => {
            let at = usize::try_from(rng.below(len))?;
            let n = usize::try_from(1 + rng.below(600))?;
            for b in bytes.iter_mut().skip(at).take(n) {
                *b = rng.next() as u8;
            }
            format!("{n} random bytes at {at}")
        }
    };
    fs::write(&path, bytes)?;
    Ok(format!("{}: {what}", path.display()))
}

fn check(
    dir: &Path,
    versions: &HashMap<ChunkPos, Vec<Chunk>>,
    what: &str,
) -> AnyResult<(usize, usize)> {
    let (_, blocks, _) = vanilla()?;
    let lines = Arc::new(Lines::default());
    let mut store = open(dir, &blocks, lines.log())?;
    let (mut good, mut refused) = (0, 0);
    for (pos, history) in versions {
        match store.load(*pos) {
            Ok(Some(decoded)) => {
                assert!(
                    history.contains(&decoded.chunk),
                    "{what}: chunk {pos:?} came back with content it never had"
                );
                assert_eq!(decoded.chunk.pos(), *pos);
                good += 1;
            }
            Ok(None) | Err(DiskError::Corrupt(_)) => refused += 1,
            Err(DiskError::Io(e)) => return Err(format!("{what}: {e}").into()),
        }
    }
    Ok((good, refused))
}

fn campaign(rewrite: bool, cases: u64, seed: u64) -> TestResult {
    let base = TempDir::new(if rewrite {
        "crash-rewrite"
    } else {
        "crash-once"
    });
    let versions = world(base.path(), rewrite)?;
    let (good, refused) = check(base.path(), &versions, "intact")?;
    assert_eq!((good, refused), (versions.len(), 0));
    let mut rng = Lcg(seed);
    let mut damaged_cases = 0;
    for case in 0..cases {
        let copy = TempDir::new("crash-case");
        copy_dir(base.path(), copy.path())?;
        let _ = fs::remove_file(copy.path().join("session.lock"));
        let what = damage(copy.path(), &mut rng)?;
        let (_, refused) = check(copy.path(), &versions, &format!("case {case}, {what}"))?;
        if refused > 0 {
            damaged_cases += 1;
        }
    }
    assert!(damaged_cases > 0);
    Ok(())
}

#[test]
fn damaged_region_files_never_yield_a_wrong_chunk() -> TestResult {
    campaign(false, 300, 0x5EED)
}

#[test]
fn damaged_region_files_with_rewrites_yield_only_saved_versions() -> TestResult {
    campaign(true, 200, 0xC0FFEE)
}

#[test]
fn a_damaged_record_is_generated_again_and_later_overwritten() -> TestResult {
    let dir = TempDir::new("regenerate");
    let versions = world(dir.path(), false)?;
    let (pos, history) = versions.iter().next().ok_or("no chunk")?;
    let region = dir
        .path()
        .join(REGION_DIR)
        .join(RegionPos::of(*pos).file_name());
    let mut bytes = fs::read(&region)?;
    let (_, blocks, flat) = vanilla()?;
    let lines = Arc::new(Lines::default());
    {
        let mut store = open(dir.path(), &blocks, lines.log())?;
        assert!(store.load(*pos)?.is_some());
    }
    let record = encode_record(history.last().ok_or("empty")?, &blocks, 1, 1)?;
    let at = bytes
        .windows(32)
        .position(|w| Some(w) == record.get(..32))
        .ok_or("record not found")?;
    if let Some(b) = bytes.get_mut(at + 40) {
        *b ^= 0xFF;
    }
    fs::write(&region, bytes)?;

    let storage = Storage::start(
        open(dir.path(), &blocks, lines.log())?,
        Settings::default(),
        lines.log(),
    )?;
    let inner = Inner::new(flat.clone());
    let source = storage.source(inner.clone());
    source.request(req(pos.x, pos.z, 1))?;
    assert_eq!(
        collect(&source, 1)?,
        vec![ChunkReady::Generated(flat.generate(*pos))]
    );
    assert_eq!(lines.count(Severity::Error), 1);
    assert_eq!(storage.stats().corrupt, 1);
    let saver = storage.saver();
    saver.save(flat.generate(*pos));
    saver.flush();
    wait_for(|| saver.backlog() == 0)?;
    drop(source);
    storage.close();
    let mut store = open(dir.path(), &blocks, lines.log())?;
    assert_eq!(
        store.load(*pos)?.map(|d| d.chunk),
        Some(flat.generate(*pos))
    );
    Ok(())
}
