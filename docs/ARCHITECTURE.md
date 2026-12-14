# Architecture

Read [DECISIONS.md](DECISIONS.md) first. This document says how the decisions are implemented.

## Crates

```
                    lesslands-server (bin: config, startup, wiring)
                           │
   ┌──────────┬────────────┼─────────────┬──────────────┬───────────┐
   │          │            │             │              │           │
  net ──────▶ auth        sim ◀──────── guard      plugin-host    panel
   │                       │                            │
   └──────▶ proto ◀────────┤                       plugin-api (MIT OR Apache-2.0)
                           ├──────▶ entity
                           │          │
                         world ◀──────┘
                           └──▶ leveldb
                           ▲
              storage ──▶ worldgen (both behind world::ChunkSource)
                 all ──▶ types
```

| Crate | Role | Phase |
|---|---|---|
| `types` | Shared types: ids, math, block and item ids, config structs, error kinds | 0 |
| `proto` | Internal packet model and the codec of the current protocol (`v2259`) | 0 |
| `net` | NetherNet (HTTP signaling, WebRTC data channels) and RakNet adapters behind one session interface, per-IP rate limits, strikes and blackhole, batching, compression, encryption | 0 |
| `auth` | Login verification: OIDC token, legacy chain, proxy mode | 0 |
| `world` | Chunks, sub-chunks, palettes, block states, embedded vanilla data (items, voxel shapes, data-driven blocks, actor identifiers, biomes) and its NBT reader, region ownership | 0 |
| `sim` | Region scheduler, tick, physics, entities, redstone | 0 (flat world, players only) |
| `entity` | Entity framework without AI (E0 of `docs/notes/mobs.md`): safe generational arena, server-wide runtime ids, chunk index and per-class counters, `EntityGate` with per-chunk soft and hard caps and the 3x3 neighbourhood cap, item entity state | 0 (items) |
| `guard` | Movement and combat validation, per-player budgets, latency tracking, rollback decisions | 0 |
| `server` | Binary: config, startup, shutdown, logs | 0 |
| `leveldb` | Safe reader and writer for Mojang's LevelDB world format | 2 |
| `storage` | Own world format (D17): region files, chunk records, world metadata, the storage I/O thread and the disk `ChunkSource` in front of generation (`docs/STORAGE.md`) | 2 (chunks done in phase 1) |
| `worldgen` | Chunk source behind `world::ChunkSource`: scheduler, per-player limits, dedicated generation pool, generators (flat; vanilla terrain shape and biomes from the Java 26.3 definitions, D36, D39); random sources, noises, density functions, biome search (`docs/WORLDGEN.md`) | 0 (flat), W1+ (terrain) |
| `plugin-api` | WIT interface and guest SDK (MIT OR Apache-2.0, D15) | 3 |
| `plugin-host` | wasmtime host, limits, event batching | 3 |
| `panel` | Built-in web panel | 4 |
| `translate` | Altay and PowerNukkitX plugin translator (separate binary) | 5 |

## Trust boundaries

| Boundary | Untrusted input | Validated by | Bounds |
|---|---|---|---|
| Signaling port (TCP) | HTTP requests, SDP offers, identity tokens | `net` | Request line and header sizes, body ≤ 1 MiB, SDP line and candidate counts, per-IP rate on `POST /v1/join`, cap on half-open peers |
| UDP socket | STUN, DTLS, SCTP (NetherNet); RakNet datagrams | `net` | Per-IP rate before login, DTLS and SCTP state per peer, NetherNet fragments ≤ 255, RakNet MTU 400–1492 and reassembly size, blackhole list |
| Game packet | Decrypted, decompressed batch | `net` then `proto` | Decompressed size cap, packets per batch, string and list lengths, NBT depth |
| Login | Tokens, client data | `auth` | Signature, issuer, audience, expiry; proxy IP and secret in proxy mode |
| Player actions | Inputs, item requests, block actions | `guard` then `sim` | Per-player budgets, reach, speed, rewind window; item stack requests applied to a copy of the inventory and kept only when every action checks out (stack ids, counts, slots, stack sizes), 16 handled per packet, item drops 20/s (burst 40), item entities capped per chunk (`[entities]`, D37) |
| Chunk requests | Positions a player's view asks to generate | `worldgen` admission | Per player 32 chunks/s, burst 64, 16 in flight; 4096 queued in total; 16,384 requesters; radius limit (1,875,000 chunks by default); bounded outbox per region. Over a limit the request is refused, never queued (D36) |
| World files | LevelDB, level.dat, NBT; Lesslands `level.lsw`, region files and player files | `leveldb`, `world`, `storage`, `server` | Same rules as network input. `storage`: CRC-32 on every table and record, record ≤ 8 MiB inflated under a hard cap, block table ≤ 65 536 keys, every palette index checked; a bad record is regenerated, a region file with no valid table is set aside. Player files ≤ 64 KiB with a CRC-32 and the owner's XUID; a bad one is set aside and the player starts fresh; `server` clamps every loaded value (position, vitals, item names, counts, damage) (`docs/STORAGE.md`) |
| Plugins | WASM calls into host functions | `plugin-host` | Memory limit, epoch deadline per call, host functions only |
| Panel | HTTP requests, uploads | `panel` | Auth on every route, upload size, path confinement to the server directory |

## Flow of a client packet

1. `net` receives a datagram, checks the IP against the blackhole and rate limit, and hands it to the peer's transport state machine (WebRTC or RakNet).
2. A complete game message is reassembled, decrypted if the transport is RakNet, decompressed under a size cap, and split into packets.
3. `proto` decodes each packet with the codec of the session's protocol version into the internal model. A decode error drops the packet and adds a strike to the IP (D10).
4. The packet goes to the queue of the region that owns the player. `guard` checks budgets and validity during that region's tick; `sim` applies the accepted result.
5. Outgoing packets go the other way: internal model, codec, batch, compress, encrypt, send.

## Threading (D18)

- **Tokio runtime**: sockets, RakNet, login, disk I/O, panel.
- **Region threads**: a fixed pool of OS threads ticks regions, earliest deadline first. A region owns its chunks and entities; nothing else mutates them.
- **Generation pool**: `worldgen` owns a dedicated `rayon-core` pool (`[worldgen] threads`, default a quarter of the cores, at least 1) and one scheduler thread that owns deduplication, priorities and cancellation. At most 2 × threads generation tasks run at once. Never the global rayon pool, never a region thread. The tick only drains finished chunks (`drain_ready`, 256 per tick at most).
- **Storage thread**: `storage` owns one OS thread for every world file read and write (blocking calls, as Tokio's `spawn_blocking` would run them). Region threads only copy dirty chunks and hand them over; encoding, compression and fsync happen there or on the generation pool.
- **Rayon pool** (later): lighting, pathfinding batches. Never shares threads with region ticks.
- **Global region**: time, weather, console commands, world border.
- Cross-region effects (entity crossing, teleport, explosion at a border) are messages handled at the start of the next tick of the target region.

## Frozen contracts

Changed only by the integrator, on a written request (what, why, consumers affected), in one merge with all consumers updated.

| Contract | Location | Consumers |
|---|---|---|
| Bounded reader and writer, errors | `proto/src/io.rs` | every decoder |
| `Packet` trait, header, batch split | `proto/src/packet.rs`, `proto/src/batch.rs` | net, sim, guard, server |
| Packet structs and the client/server packet enums | `proto/src/packets/` | net, sim, guard, server |
| Session events and commands | `net/src/session.rs` | server |
| Shared ids and config | `types` | all |
| Region and chunk ownership API | `world/src/region.rs` | sim, worldgen, leveldb, server |
| Chunk source: `ChunkSource`, `ChunkRequest`, `ChunkReady`, `Ticket`, `SourceBusy`, `RefuseReason`, `RequesterId` | `world/src/source.rs` | worldgen, server |
| Guard verdicts | `guard/src/verdict.rs` | sim, net |
| Plugin interface | `plugin-api/wit/` | plugin-host, plugin authors, translate |

## Dependency rules

- `types` depends on no other workspace crate.
- `proto` depends only on `types`. It knows nothing about sockets or the world.
- `world` does not depend on `net`, `proto` or `sim`.
- `worldgen` depends only on `types`, `world` and `rayon-core`. `world` and `sim` never depend on `worldgen`: generation is reached only through `world::ChunkSource`, and a chunk enters a region only through `Region::adopt`.
- `entity` depends only on `types` and `world`; it never depends on `proto`, `net` or `sim`, so entity state stays testable without packets. `sim` depends on `entity` (physics, merge, pickup, network sync of entities).
- `storage` depends only on `types`, `world` and `miniz_oxide`. It reaches generation only through the `world::ChunkSource` it wraps; `server` wires it in front of `worldgen`.
- Only `server` depends on everything.
- `plugin-api` has no dependency on the AGPL crates.

Checked by `tools/check-deps.py` in `tools/verify.sh`.

## Invariants

| Rule | Guarded by |
|---|---|
| `#![forbid(unsafe_code)]` in every crate root | `tools/check-unsafe.sh` |
| Every unsafe dependency is listed in `UNSAFE.md` | `tools/check-unsafe.sh` |
| No panic on untrusted input | Fuzz targets per decoder; clippy `unwrap_used`, `expect_used`, `indexing_slicing` denied in `proto`, `net`, `auth`, `leveldb`, `storage` |
| Every list, string and nesting level read from input has a bound | Code review and fuzzing |
| Only the owning region mutates a chunk or entity | Ownership API in `world/src/region.rs` |

## Budgets

| Measure | Budget | Tool |
|---|---|---|
| Region tick | p99 ≤ 35 ms (tick is 50 ms) | Built-in tick profiler, `docs/BASELINE.md` |
| Decode of one packet | No allocation above the bounds of its type | Fuzzing with memory limit |
| Idle memory, empty flat world | To be measured at v0 | `/proc` and the panel |

Player counts per core are estimates until the v0 benchmark exists.
