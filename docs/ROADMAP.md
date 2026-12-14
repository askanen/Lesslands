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

## Phase 2 — survival
- Bedrock world import and export (`leveldb`), own storage format.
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
