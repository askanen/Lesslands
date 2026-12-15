# Roadmap

A phase is closed when its exit criteria are met, `tools/verify.sh full` is green, and the end-of-phase audit has no open critical or high finding.

## Phase 0 — v0: walk in a flat world
- NetherNet transport with HTTP(S) signaling (D27): signaling endpoints, SDP, ICE, DTLS, SCTP data channels, framing.
- Login (OIDC), compression for protocol 2259 (1.26.70).
- RakNet with Bedrock encryption only if a 1.26.70 client still accepts it.
- Flat world sent to the client, server-authoritative movement with rewind.
- Per-IP strikes and blackhole, per-player budgets, latency kick.
- **Exit**: a vanilla 1.26.70 client joins over NetherNet and walks; each decoder has property tests and a fuzz target run until its coverage stops growing, with no crash (D31); phase 0 code review with no open Critical or High finding; a malformed-packet flood leaves the tick under budget.

## Phase 1 — playable creative and minigames
- Blocks, items, server-authoritative inventory and block breaking, chat, commands, forms.
- Combat with reach and anti-knockback checks; entity framework without AI.
- Region scheduler with a single region per world, profiled.
- **Exit**: a minigame (for example a PvP arena) runs with 50 players under the tick budget.

### Block breaking today (early phase 1)
- Breaking is server-authoritative (StartGame sets `server_authoritative_block_breaking`). The client reports start, continue, abort, stop and predicted-destroy actions inside PlayerAuthInput; the server times the break itself and drives the crack animation with LevelEvent 3600/3601/3602.
- Break time follows vanilla for a bare hand: hardness × 30 ticks (× 100 when the hand cannot harvest the block), five times slower off the ground or with the head in water. Only a short hardness table exists (`world/src/breaking.rs`); any other block, bedrock included, is unbreakable in survival. One tick of slack is allowed.
- A break is refused, and the real block resent to the breaker, when the block is out of reach (8 blocks from the eyes to the block centre, 14 in creative, `[guard.blocks]`), finished too fast, unbreakable, changed meanwhile, or sent in an input that the guard dropped or that exceeded the action budget.
- `[server] game_mode = "creative"` breaks blocks at once.
- **Not done yet**: no drops, items, tools, enchantments, haste or mining fatigue, inventory or block placing. Breaking only turns the block into air.
- **Edits are saved** in the world folder (`docs/STORAGE.md`): autosave every `[storage] autosave_seconds`, on unload, on `save-all`, and on stop, Ctrl-C or SIGTERM. Generated chunks are saved too. Up to 16 384 chunks may be edited while loaded at once; entities and block entities are not saved yet. Players are saved by XUID (position, rotation, vitals, inventory) when they leave, on autosave, `save-all` and stop.

## Phase 2 — survival
- Bedrock world import and export (`leveldb`). Own storage format: chunks and player data done (`docs/STORAGE.md`); entities and block entities to come.
- Vanilla generation (terrain and biomes first), lighting, mobs and AI, redstone with update budgets, per-chunk entity limits.
- Regions split and merge (D18).
- **Exit**: a survival server with 100 dispersed players holds p99 tick ≤ 35 ms on 8 cores.

## Phase 3 — plugins
- WIT interface, Rust SDK, wasmtime host with memory and epoch limits, event batching.
- **Exit**: three sample plugins (commands, events, forms) run; a plugin in an infinite loop or allocating without bound is stopped without hurting the tick.

## Phase 4 — operations
- Built-in web panel (D20), official Pelican and Pterodactyl egg (D21), release binaries for Linux and Windows.

## Phase 5 — plugin translator
- PowerNukkitX first, then Altay. A report lists what each plugin uses that cannot be translated.
