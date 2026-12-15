# World storage

Lesslands' own on-disk format (D17), in `crates/storage` (`lesslands-storage`). It keeps chunks and players across restarts. Bedrock LevelDB import and export come later in `leveldb` and do not use this format.

Every byte read from a world folder is hostile, like network input: bounded reads, typed errors, no panic, one fuzz target per decoder (`storage_region`, `storage_chunk`, `storage_player`).

## World folder

```
worlds/<level_name>/          [storage] path, or worlds/<[world] level_name> next to lesslands.toml
  level.lsw                   world metadata
  session.lock                held with an exclusive file lock while a server uses the folder
  region/r.<x>.<z>.lsr        32 × 32 chunks per file
  region/*.broken-<unix time> region files set aside because neither table was readable
  players/<xuid>.lsp          one file per player, named by the authenticated XUID, never the display name
  players/*.broken-<unix time> player files set aside because they did not decode
```

A second server on the same folder is refused at startup (`session.lock`).

## Metadata: `level.lsw`

Little endian, at most 64 KiB.

| Field | Type |
|---|---|
| Magic | `LSWORLD\0` |
| Format version | u16 = 1, then u16 reserved = 0 |
| Seed | i64 |
| Generator version | u32 |
| Spawn | i32 x, i32 y, i32 z |
| Generator id | u8 length + bytes, 1 to 64, `[a-z0-9_:.-/]` |
| Generator settings | u16 length + UTF-8, at most 4096, no control characters |
| CRC-32 | over everything before it |

The file is written to `level.lsw.tmp`, synced, renamed over `level.lsw`, then the folder is synced.

At startup the server compares the metadata with its configuration:

- A different **seed**, **generator** or **generator settings** refuses to start with a message that names the field and both values. A world is never regenerated under another seed or layer list by accident; move or delete the folder, or set `[storage] path`, to start another world.

| `[world] generator` | Generator id | Version | Settings |
|---|---|---|---|
| `flat` | `flat` | 1 | the normalised `flat_layers` string |
| `vanilla` | `vanilla` | 1 (Java 26.3 overworld, single precision) | empty |

The versions live in `server/src/persist.rs`. A change that alters the chunks a generator produces for a given seed and position bumps its version (D36).
- A different **generator version** is accepted (D36): saved chunks keep the version they were generated with, new chunks get the new one, and a warning says seams may appear. The metadata is updated to the new version.
- **Spawn** is chosen when the world is created and read from the metadata afterwards.

## Region files: `r.<x>.<z>.lsr`

A region file holds the chunks `x * 32 .. x * 32 + 31`, `z * 32 .. z * 32 + 31` (floor division). It is split in 512-byte sectors.

| Bytes | Content |
|---|---|
| 0 .. 12 800 | table slot A (25 sectors) |
| 12 800 .. 25 600 | table slot B (25 sectors) |
| 25 600 .. | chunk records, each starting on a sector |

A table slot (12 324 bytes used):

| Field | Type |
|---|---|
| Magic | `LSREGION` |
| Format version | u16 = 1, then u16 reserved = 0 |
| Region x, z | i32, i32 |
| Generation | u64 |
| Reserved | u32 = 0 |
| 1024 entries, index `(z & 31) * 32 + (x & 31)` | u32 first sector (0: absent), u32 record length in bytes, u32 generator version |
| CRC-32 | over everything before it |

On open, both slots are read; a slot is valid when its length, magic, version, reserved fields, region coordinates and CRC are right, every entry lies at or after sector 50 and below 2^23 sectors (4 GiB), and no two entries overlap. The valid slot with the highest generation is the table. If no slot is valid the file is renamed to `.broken-<unix time>` and the region starts empty (its chunks are generated again). Entries that point past the end of the file are dropped and logged.

## Chunk records

A record is a 32-byte header followed by the stored payload.

| Field | Type |
|---|---|
| Magic | `LSCK` |
| Record version | u16 = 1 |
| Compression | u8: 0 none, 1 raw deflate (`miniz_oxide`, level 1) |
| Reserved | u8 = 0 |
| Chunk x, z | i32, i32 (must match the requested chunk) |
| Generator version | u32 |
| Stored length | u32 (must match the record length) |
| Raw length | u32, at most 8 MiB |
| CRC-32 | over the first 28 header bytes and the stored payload |

The payload is stored uncompressed when deflate would not make it smaller. Inflate runs with a hard output cap equal to the raw length, and the inflated size must equal it.

The raw payload is a u16 section count (at most 64) followed by sections `{u16 tag, u32 length, body}`. Unknown tags are skipped, so later lots can add sections without a format change; a known tag twice, a missing required section, or trailing bytes inside a known section are errors.

| Tag | Section | Required |
|---|---|---|
| 1 | Block table: u32 count (at most 65 536), then one block key per entry | yes |
| 2 | Sub-chunks: u8 count (at most 24), then per sub-chunk an i8 index (-4 to 19), a u8 layer count (1 blocks, 2 blocks and liquid), then the storages | yes |
| 3 | Biomes: u8 count = 24, then 24 storages of u16 biome ids | yes |
| 4 | Block entities: u32 count (at most 4,096), then per entity i32 x, y, z (inside the chunk, y −64 to 319), the kind (u16 length + name, at most 128 bytes, e.g. `minecraft:furnace` or `minecraft:chest`), u8 item count (at most 64) and per item u8 slot, u16 length + item name, u8 count (≥ 1), u16 damage, then u8 value count (at most 32) and per value u16 length + key and an i64. Slots and keys are unique. Written only when the chunk holds one | no |
| 5 | Entities | reserved |
| 6 | Pending ticks | reserved |

A storage is `u8 bits per entry` (0, 1, 2, 3, 4, 5, 6, 8 or 16), `u16 palette length`, the palette as u16 values (block table indexes, or biome ids), then the packed u32 words, exactly as many as the bit width needs. Every palette length and every index is checked against the storage's capacity. Sub-chunks equal to the empty sub-chunk (all air, no liquid layer) are not written and come back as such.

### Block keys

Block states are stored by identity, not by runtime id, so a world survives a change of block palette between Bedrock versions. A key is the state name (u16 length + bytes, 1 to 256) and its properties sorted by name bytes (u8 count, at most 32; each u16 length + name, u8 tag 1 byte, 2 short, 3 int or 8 string, then the value). The state version is not part of the key.

On load a key resolves to the exact state; else to the default state of the same name; else to `minecraft:unknown`; else to air. Every substitution is counted and logged with the chunk position.

## Player data: `players/<xuid>.lsp`

One file per player, keyed by the XUID of the verified login (D32). Little endian, at most 64 KiB.

| Field | Type |
|---|---|
| Magic | `LSPLAYER` |
| Format version | u16 = 1, then u16 reserved = 0 |
| XUID | u64 (must match the file name) |
| Saved at | u64 unix seconds, informational |
| Section count | u16, at most 32 |
| Sections | `{u16 tag, u32 length, body}`, unknown tags skipped, a known tag twice or missing is an error |
| CRC-32 | over everything before it |

| Tag | Section | Body |
|---|---|---|
| 1 | Body | u8 dimension (0 overworld), f32 feet x, y, z, f32 pitch, yaw, head yaw (25 bytes) |
| 2 | Vitals | f32 health, f32 absorption, u8 food, f32 saturation, f32 exhaustion, u8 life (0 dead, 1 alive) (18 bytes) |
| 3 | Game mode | u8, Bedrock numbering (0 survival, 1 creative) |
| 4 | Inventory | u8 held hotbar slot (< 9), u8 stack count (≤ 42), then per stack: u8 slot, u16 length + item name (1 to 256 bytes, `[a-z0-9_:.-/]`), u8 count (≥ 1), u16 damage |
| 5, 6 | Spawn point, experience | reserved |

Slots: 0 to 35 main inventory (0 to 8 hotbar), 36 to 39 armour (head, chest, legs, feet), 40 offhand, 41 cursor. Slots are strictly increasing, so a given state has one encoding. Items are stored by name, like block keys, so a change of item ids between Bedrock versions does not move them.

The format only checks structure. The server checks the values when the player logs in (`server/src/game/players.rs`) and clamps or drops what is wrong, with a warning naming the player:

- position: overworld only, finite, |x| and |z| ≤ 30 000 000, |y| ≤ 20 000 000; otherwise the world spawn;
- rotation: non-finite angles become 0, pitch is clamped to ±90°, yaw wrapped to −180..180;
- vitals: health in (0, 20] (non-finite: 20), absorption in [0, 16], food ≤ 20, saturation in [0, food], exhaustion in [0, 4) else 0;
- dead (life 0 or health ≤ 0, NaN included): the player comes back alive at the world spawn with fresh vitals, as after pressing respawn, and keeps the saved inventory (empty after a death unless `keep_inventory`);
- items: unknown names are dropped; counts above the item's stack size are cut to it; damage above a tool's durability is set to durability − 1, damage on anything else to 0; a stack in a slot that refuses it (armour of the wrong kind, a non-offhand item in the offhand) is moved to the main inventory, and dropped if there is no room; the cursor stack is moved back into the inventory;
- the held slot is saved but not restored: the protocol model has no PlayerHotbar packet yet, so the player starts on slot 0, as the client does;
- the game mode is saved but `[server] game_mode` wins: there is no per-player game mode yet.

A file that fails to decode (wrong magic, version, XUID, CRC, length, section, slot order, name) is renamed to `<xuid>.lsp.broken-<unix time>` and the player starts with default data; the warning names both files. If it cannot be renamed, or cannot be read at all (I/O error), the login is refused with "Server error" so that a file the server could not keep is never overwritten.

## Crash safety

A commit writes a batch of records for one region:

1. Each record goes into sectors that the active table does not use (first fit, the file grows only when no hole is large enough).
2. `fdatasync`.
3. The new table, generation + 1, is written into the inactive slot.
4. `fdatasync`.
5. The new slot becomes the active one in memory.

A crash before step 4 completes leaves the previous table, which only points at sectors that were not touched. A torn table write fails its CRC and the other slot is used. Records that a commit replaced become free space only after the commit's table is durable, so a good record is never overwritten while a table still points at it. Files never shrink.

New region files are created as `.tmp`, given two empty tables, synced, renamed, and the folder is synced. `level.lsw` is replaced atomically the same way.

Fsync policy: two `fdatasync` per region per commit. Commits are batched (below), so the cost is paid every few seconds, not per chunk. A power loss loses at most the chunks of the commits that had not reached step 4, which are regenerated or show their previous saved state; it never yields a chunk that was not saved as a whole.

A record that fails any check (CRC, header, position, size, payload) is logged as an error, counted, and the chunk is generated again; the next save of that chunk replaces the bad record and stamps it with the current generator version.

## Runtime

`lesslands_storage::Storage` owns one dedicated OS thread, `storage`, that does all file I/O (blocking `std::fs` calls, the same thing Tokio's `spawn_blocking` would do, D18). Region ticks never touch a file.

### Loading

`Storage::source(generation)` returns a `DiskSource`, the `ChunkSource` the game uses. A request:

1. is admitted with the same per-player in-flight cap and global queue as `[worldgen]` (`per_player_in_flight`, `queue`) and the same 16 384 requesters cap;
2. goes to the storage thread, which answers from the chunks waiting to be written first, then from disk;
3. a hit is delivered as `ChunkReady::Loaded`;
4. a miss or a bad record is forwarded to the generation service; if that service is busy (rate, in-flight, queue) the request waits on the storage thread and is retried every 10 ms;
5. a read error is delivered as `ChunkReady::Refused(pos, Failed)`.

Disk loads count toward a player's in-flight chunks and the global queue, but not toward the generation rate (32 chunks/s, burst 64): reading a saved chunk costs about a tenth of a millisecond, and only generation needs a rate limit. A player walking through explored terrain is limited by in-flight chunks and by the tick's 256 inserts. One delivery answers every request for the same chunk, as the generation service does.

### Saving

- **Generated chunks** are encoded on the generation pool thread right after generation and sent to the storage thread, so explored terrain stays as it was even if the generator changes. When more than 256 MiB of generated chunks wait to be written, new ones are not saved (they can be generated again) and counted as dropped.
- **Edited chunks**: `Region::set_block` marks the chunk dirty.
  - Every `[storage] autosave_seconds` (default 60, 0 disables) the game snapshots dirty chunks, at most 64 per tick and 2 ms per tick, and sends the copies to the storage thread, which encodes and writes them.
  - A dirty chunk that leaves every view is saved when it is unloaded (it is kept loaded while more than 4096 edited chunks wait to be written).
  - `save-all` on the console starts the same round at once and logs when it is on disk.
  - `stop`, Ctrl-C and SIGTERM end the sessions, snapshot every dirty chunk, then wait for the storage thread to write everything before the process exits.
- The storage thread commits when 256 chunks or 32 MiB wait, 2 s after the first unsaved chunk, on `save-all`, and at stop. A failed commit is retried after 5 s; at stop it is retried three times and the chunks that could not be written are logged.
- The latest copy of a chunk wins. A re-saved chunk keeps the generator version of its saved record.

### Players

- **Load**: after the login is verified (and after the session it replaces, if any, has been saved), the game asks the storage thread for `players/<xuid>.lsp`. StartGame waits for the answer; the client stays on the resource pack screen meanwhile, within the 30 s pack timeout. The storage thread answers from the saves still waiting to be written first, then from disk.
- **Save**: the game copies the player (position, rotation, vitals, life, game mode, inventory) on the region thread and sends the copy; the storage thread encodes and writes it. This happens when the player leaves (disconnect, kick, timeout, another login of the same account), on every autosave, on `save-all`, and on `stop`, Ctrl-C or SIGTERM before the storage thread stops.
- Player files are written with the chunk commits (2 s after the first unsaved change, at 256 waiting players, on `save-all`, at stop): each file goes to `<xuid>.lsp.tmp`, is synced and renamed over `<xuid>.lsp`, then the folder is synced once. A failed write keeps the copy in memory and is retried after 5 s, three times at stop.
- **Two logins of one account**: the old session is ended and its save queued before the new session's load is queued. Both go through the storage thread's single queue in that order, and a load is answered from the waiting saves first, so the new session always gets the old session's last state, whether or not it has reached the disk. The old session is gone before the new one has an inventory, so items are never in two places.

Copying a chunk on the region thread costs about 2.5 µs and encoding it about 75 µs (measurements below), so the tick only copies and the storage thread encodes edited chunks.

### Limits

| Limit | Value |
|---|---|
| Chunks per region file | 1024 |
| Region file size | 4 GiB (2^23 sectors) |
| Record | 32 bytes + 8 MiB payload |
| Sections per record | 64 |
| Block table | 65 536 keys |
| Block key | name 256 bytes, 32 properties |
| `level.lsw` | 64 KiB |
| Open region files | `[storage] max_region_files_open`, default 64, 1 to 4096, least recently used closed first |
| Generated chunks waiting | 256 MiB |
| Edited chunks waiting | 4096 before unloads wait and autosave pauses |
| Player file | 64 KiB, 32 sections, 42 stacks, item names of 256 bytes |

## Measurements

`cargo test --release -p lesslands-storage --test bench -- --ignored --nocapture`, 256 chunks, on a btrfs SSD (14/12/2026):

| Chunk | Record | Copy | Encode | Decode | Save one chunk alone (2 fsync) | Save in a batch of 256 | Load from disk |
|---|---|---|---|---|---|---|---|
| Flat (4 layers) | 153 B | 0.001 ms | 0.006 ms | 0.008 ms | 1.93 ms | 0.007 ms | 0.008 ms |
| 128 noisy layers, 12 states | 15.7 KB | 0.002 ms | 0.073 ms | 0.093 ms | 1.91 ms | 0.026 ms | 0.095 ms |

"Load from disk" reads a record through the page cache and decodes it. On tmpfs a lone save costs 0.02 ms: the fsync dominates, which is why commits are batched.

## Not stored yet

Entities, block entities other than furnaces, blast furnaces, smokers, chests, trapped chests and barrels, pending ticks and lighting; for players, spawn points, experience, effects and the ender chest. Chunk sections 5 and 6 and player sections 5 and 6 are reserved for them. A furnace record holds slots 0 (input), 1 (fuel) and 2 (output) and the values `burn`, `burn_max`, `cook` and `xp` (thousandths of a point); values out of range are clamped on load, unknown items dropped (`docs/CRAFTING.md`). A chest, trapped chest or barrel record holds slots 0 to 26 and, for a chest half that is paired, the values `pair_x` and `pair_z` of the other half; on load unknown items are dropped, counts and tool damage clamped, and a partner that is not adjacent is ignored. An empty, unpaired chest has no record. Bedrock LevelDB import and export are separate (`leveldb`, phase 2).
