#![forbid(unsafe_code)]

mod common;

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use common::*;
use lesslands_storage::region::{RegionPos, Write};
use lesslands_storage::{decode_record, encode_record};
use lesslands_types::ChunkPos;
use lesslands_world::{Chunk, StateId};

fn busy_chunk(
    pos: ChunkPos,
    palette: &[StateId],
    flat: &lesslands_world::FlatGenerator,
) -> AnyResult<Chunk> {
    let mut chunk = flat.generate(pos);
    let mut seed = 0x9E37_79B9_u32 ^ (pos.x as u32).wrapping_mul(31) ^ (pos.z as u32);
    for y in -64..64 {
        for x in 0..16u8 {
            for z in 0..16u8 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let pick = usize::try_from(seed >> 24)? % palette.len().max(1);
                if let Some(id) = palette.get(pick) {
                    chunk.set_block(x, y, z, *id)?;
                }
            }
        }
    }
    Ok(chunk)
}

fn ms(total: std::time::Duration, n: usize) -> f64 {
    total.as_secs_f64() * 1000.0 / n as f64
}

#[test]
#[ignore = "benchmark, run with --release -- --ignored --nocapture"]
fn chunk_save_and_load_cost() -> TestResult {
    let (states, blocks, flat) = vanilla()?;
    let palette: Vec<StateId> = [
        "minecraft:stone",
        "minecraft:dirt",
        "minecraft:granite",
        "minecraft:diorite",
        "minecraft:andesite",
        "minecraft:gravel",
        "minecraft:coal_ore",
        "minecraft:iron_ore",
        "minecraft:water",
        "minecraft:air",
        "minecraft:deepslate",
        "minecraft:tuff",
    ]
    .iter()
    .filter_map(|n| states.default_state(n))
    .collect();
    let n = 256usize;
    for (label, busy) in [("flat", false), ("noisy 128 layers", true)] {
        let chunks: Vec<Chunk> = (0..n)
            .map(|i| {
                let pos = ChunkPos::new(i as i32 % 16, i as i32 / 16);
                if busy {
                    busy_chunk(pos, &palette, &flat)
                } else {
                    Ok(flat.generate(pos))
                }
            })
            .collect::<AnyResult<_>>()?;

        let start = Instant::now();
        for c in &chunks {
            black_box(c.clone());
        }
        let clone = start.elapsed();

        let start = Instant::now();
        let records: Vec<Vec<u8>> = chunks
            .iter()
            .map(|c| encode_record(c, &blocks, 1, 1))
            .collect::<Result<_, _>>()?;
        let encode = start.elapsed();
        let bytes: usize = records.iter().map(Vec::len).sum();

        let dir = TempDir::new("bench");
        let lines = Arc::new(Lines::default());
        let mut store = open(dir.path(), &blocks, lines.log())?;
        let start = Instant::now();
        for (c, r) in chunks.iter().zip(&records) {
            store.commit(
                RegionPos::of(c.pos()),
                &[Write {
                    pos: c.pos(),
                    record: r,
                    version: 1,
                }],
            )?;
        }
        let commit_one = start.elapsed();
        let writes: Vec<Write<'_>> = chunks
            .iter()
            .zip(&records)
            .map(|(c, r)| Write {
                pos: c.pos(),
                record: r,
                version: 1,
            })
            .collect();
        let start = Instant::now();
        store.commit(RegionPos::new(0, 0), &writes)?;
        let commit_batch = start.elapsed();
        drop(store);

        let mut store = open(dir.path(), &blocks, lines.log())?;
        let start = Instant::now();
        for c in &chunks {
            black_box(store.load(c.pos())?);
        }
        let load = start.elapsed();

        let start = Instant::now();
        for (c, r) in chunks.iter().zip(&records) {
            black_box(decode_record(r, c.pos(), &blocks)?);
        }
        let decode = start.elapsed();

        println!(
            "{label}: record {:.0} B, clone {:.4} ms, encode {:.3} ms, decode {:.3} ms, \
             save alone (fsync x2) {:.3} ms, save in a batch of {n} {:.3} ms, load from disk {:.3} ms",
            bytes as f64 / n as f64,
            ms(clone, n),
            ms(encode, n),
            ms(decode, n),
            ms(commit_one, n),
            ms(commit_batch, n),
            ms(load, n),
        );
    }
    Ok(())
}
