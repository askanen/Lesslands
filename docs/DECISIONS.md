# Decisions

Binding for humans and agents. A decision is amended by a new entry, never rewritten. Status: proposed, approved on DD/MM/YYYY, amended by Dn, replaced by Dn.

## Purpose and scope (D1) — approved on 13/12/2026
- **Decision**: Lesslands is an open-source Minecraft Bedrock server engine written from scratch in Rust. It targets full vanilla survival and minigame servers alike.
- **Why**: existing Bedrock servers are PHP (PocketMine, Altay), Java (PowerNukkitX, Allay), Go (Dragonfly) or the closed BDS. None gives memory safety and real multi-threading together.
- **Consequences**: everything is reimplemented (protocol, world, generation, entities, redstone). No wrapping of BDS, no Java Edition support.

## Priorities (D2) — approved on 13/12/2026
- **Decision**: security, then performance, then vanilla fidelity.
- **Consequences**: a vanilla mechanic that can be abused to crash or lag the server is bounded or changed. A faster path that weakens a check is refused.

## License (D3) — approved on 13/12/2026
- **Decision**: the server is licensed AGPL-3.0-or-later. Plugins are separate works under their authors' license.
- **Why**: AGPL keeps hosted forks open. Altay and PowerNukkitX are LGPLv3, compatible with AGPLv3, and reimplementing an API without copying code does not create a derivative work (CJEU, SAS Institute, C-406/10).
- **Consequences**: no code is copied from Altay, PocketMine, PowerNukkitX, Nukkit or BDS. See D15 for how plugins stay outside the AGPL.

## No unsafe code (D4) — approved on 13/12/2026
- **Decision**: every crate of the workspace has `#![forbid(unsafe_code)]`. Dependencies that use `unsafe` are listed in `UNSAFE.md` with the reason and an exit criterion.
- **Consequences**: no FFI of our own, no `transmute`, no manual SIMD. `tools/verify.sh` fails on a missing `forbid` or an unlisted unsafe dependency.

## Language (D5) — approved on 13/12/2026
- **Decision**: English for code, docs, commits and issues.

## Platforms (D6) — approved on 13/12/2026
- **Decision**: Linux and Windows, x86_64. Linux aarch64 is built in CI but not a release blocker until 1.0.

## Protocol versions (D7) — approved on 13/12/2026, amended by D26
- **Decision**: one server accepts the latest Bedrock release and the previous one at the same time. Older versions are dropped when a new release ships. On 13/12/2026: 1.26.70 (protocol 2259) and 1.26.66 (protocol 2225).
- **Consequences**: packet codecs are versioned behind one internal model. Version-specific differences live in the codec layer only.

## Authentication (D8) — approved on 13/12/2026, amended by D29
- **Decision**: Xbox Live authentication is mandatory by default. Offline mode exists only as proxy mode: connections are accepted only from configured proxy IPs, and the proxy proves itself with a shared secret.
- **Consequences**: no setting turns off authentication on a public listener.

## Server authority (D9) — approved on 13/12/2026
- **Decision**: the server is authoritative over movement, combat, inventory, block placement and breaking. Client packets are requests.
- **Consequences**: server-authoritative movement with rewind is required at login. Item data from the client is never trusted (counts, NBT, enchantments, durability are recomputed or rejected).

## Malformed packets (D10) — approved on 13/12/2026
- **Decision**: a malformed packet is dropped silently and adds a strike to the source IP. Past a threshold, the IP is ignored for several minutes: no reply at all, the client times out on its own. RakNet traffic is rate-limited per IP before login.
- **Consequences**: decoders return errors, never panic. Thresholds and durations are configurable with safe defaults.

## Resource abuse (D11) — approved on 13/12/2026 — amended by D32
- **Decision**: each player has budgets (packets per second, chunk requests, actions per tick). Over budget, the excess is dropped and the player is rolled back to the last valid state. A player who keeps forcing is kicked and the connection dropped.

## High latency (D12) — approved on 13/12/2026 — amended by D32, D33
- **Decision**: latency spikes above 500 ms are counted. 5 to 10 spikes in a sliding window (configurable) kick the player and drop the connection. Repeated kicks lead to a temporary IP block, as in D10.

## Base anti-cheat (D13) — approved on 13/12/2026
- **Decision**: the built-in checks cover reach, anti-knockback, movement speed and flight, item tampering, and crash payloads. Anti-lag limits cover redstone updates per tick and entity counts per chunk, scaled to the chunk's load.

## Plugins (D14) — approved on 13/12/2026
- **Decision**: plugins are WebAssembly components run by wasmtime. Each plugin has its own store, a memory limit and a CPU deadline per call (epoch interruption). No file or network access except through host functions that the server controls.

## Plugin license boundary (D15) — approved on 13/12/2026
- **Decision**: the plugin interface (WIT files) and the plugin SDK crates are licensed MIT OR Apache-2.0. The server's license adds an AGPL section 7 exception for plugins that only talk to the server through that interface.
- **Why**: makes D3's "plugins keep their authors' license" hold legally, as Pumpkin does with its plugin API.
- **Consequences**: the exception text is written with the first version of the plugin interface (phase 3), since it has to name that interface.

## Plugin translation (D16) — approved on 13/12/2026
- **Decision**: a separate tool translates Altay (PHP, PocketMine 5 API) and PowerNukkitX (Java) plugins into Lesslands WASM plugins. Proposed approach: static analysis that maps the source API onto Lesslands' plugin API through shims, and reports what it cannot translate (reflection, threads, raw file and network access, native extensions). PowerNukkitX first, since Java is statically typed.
- **Consequences**: built last (phase 5), but designed all along: every addition to the plugin API records its Altay and PowerNukkitX counterparts in `docs/TRANSLATOR.md`. Some plugins will never translate; the tool says so instead of producing broken output.

## Worlds (D17) — approved on 13/12/2026
- **Decision**: Lesslands reads and writes Bedrock worlds (Mojang's LevelDB format) and has its own storage format tuned for its threading model.

## Threading model (D18) — approved on 13/12/2026 — amended by D40
- **Decision**: worlds are split into regions that tick in parallel (Folia's model: a region owns its chunks and entities, regions never touch, interactions cross through message queues). A minigame instance is one region. Network and disk I/O run on Tokio; chunk generation and pathfinding run on a separate Rayon pool; region ticks run on dedicated OS threads.
- **Why**: shared-state locking does not scale and Folia proves the region approach on 300+ players. Designing for regions from day one costs less than retrofitting it.
- **Consequences**: no global mutable world state. Teleports and cross-region effects are asynchronous.

## Dependencies (D19) — approved on 13/12/2026
- **Decision**: existing crates are allowed after an audit, either independent or done here (agent reading plus partial fuzzing). Each one is listed in `docs/DEPENDENCIES.md`.

## Web panel (D20) — approved on 13/12/2026
- **Decision**: a simple built-in web panel: resource usage, live console, file explorer, drag-and-drop plugin install. Disabled by default. When enabled it listens on 127.0.0.1, requires a password (argon2), and is exposed through a TLS reverse proxy if needed.

## Pterodactyl and Pelican egg (D21) — approved on 13/12/2026
- **Decision**: Lesslands maintains an official egg, in Pelican (PLCN_v3) and Pterodactyl (PTDL_v2) formats, using stock Pelican yolk images, and submits it to `pelican-eggs/minecraft`.
- **Consequences**: releases ship a static Linux binary on GitHub Releases. The server prints a fixed startup-done line that the egg matches.

## First milestone (D22) — approved on 13/12/2026
- **Decision**: v0 is reached when a player logs in, walks in a flat world, and malformed packets are rejected under fuzzing.

## Versioning (D23) — approved on 13/12/2026
- **Decision**: SemVer, starting at 0.1.0. Breaking changes are allowed in 0.x and listed in the changelog.

## AI-generated contributions (D24) — approved on 13/12/2026
- **Decision**: AI-assisted contributions are accepted; fully AI-generated ones are not. Issues and pull requests must say whether and how AI was used. No AI-written content at all in Discussions or the wiki.
- **Why**: fully generated issues and patches cost reviewers more than they bring, and nobody can answer for them.
- **Consequences**: issue and pull request templates carry a disclosure field. Policy text lives in CONTRIBUTING.md.

## Transports (D25) — approved on 13/12/2026, amended by D27
- **Decision**: Lesslands accepts both RakNet and NetherNet (Mojang's WebRTC transport, used for LAN, Realms and friend joins). RakNet comes first (phase 0); NetherNet follows once its signaling path for third-party servers is understood.
- **Consequences**: `net` exposes one session interface above both transports; nothing above it knows which one a player uses. NetherNet brings DTLS, SCTP and ICE: their crates go through D19 and `UNSAFE.md` like any other dependency.

## Latest protocol only (D26) — approved on 13/12/2026, amends D7
- **Decision**: one server accepts only the latest Bedrock release. On 13/12/2026: 1.26.70 (protocol 2259).
- **Why**: one codec to secure, fuzz and keep up to date. Bedrock clients update automatically, so older versions disappear quickly.
- **Consequences**: the codec stays behind the internal packet model so a new release only replaces the codec. A new Bedrock release is a priority update.

## NetherNet first (D27) — approved on 13/12/2026, amends D25
- **Decision**: NetherNet with HTTP(S) signaling is the transport of v0. RakNet becomes secondary (proxies, clients that still use it), after a test with a real 1.26.70 client. LAN discovery comes later. Xbox and Franchise signaling (Realms, friend joins) are out of scope.
- **Why**: Dragonfly made NetherNet its only built-in transport for 1.26.70, BDS defaults to it since 1.26.50, and Geyser reports that 1.26.60+ clients no longer join over RakNet. Mojang documents HTTP signaling for third-party servers (`GET /v1/join`, `POST /v1/join/{networkId}` with full SDP offer and answer).
- **Consequences**: the pre-authentication surface grows: HTTP request parsing, SDP, STUN, DTLS, SCTP and the identity token are all reachable by anyone. Each gets bounds, a fuzz target, and per-IP limits on `POST /v1/join` and on half-open connections. WebRTC comes from sans-I/O crates in safe Rust (str0m, dimpl with its pure-Rust crypto backend, sctp-proto), subject to D19. Bedrock encryption does not apply over NetherNet; DTLS replaces it. C crypto backends (aws-lc, OpenSSL) are banned.

## No TLS in the binary (D28) — approved on 13/12/2026
- **Decision**: the NetherNet signaling endpoint speaks plain HTTP only. HTTPS is provided by a reverse proxy in front of it (Caddy, nginx). The web panel (D20) follows the same rule.
- **Why**: no pure-Rust TLS crypto provider is mature in December 2026; the alternatives bring C or assembly. A reverse proxy keeps TLS out of our attack surface and our `UNSAFE.md`.
- **Consequences**: documentation and the egg describe the reverse proxy setup. Plain HTTP works without it, with the client's trust-on-first-use prompt.

## Proxy mode after v0 (D29) — approved on 13/12/2026, amends D8
- **Decision**: proxy mode is designed after v0. Planned shape: connections accepted only from configured proxy IPs, each proxied login signed with a shared HMAC secret by a small Lesslands plugin for the proxy (MIT licensed), and strikes (D10) counted per player session instead of per IP for proxied connections.
- **Why**: stock WaterdogPE sends a self-signed token and no secret, and it is unknown whether it follows Bedrock to NetherNet. Per-IP strikes would cut off a whole proxy.

## Mojang keys fetched outside the server (D30) — approved on 14/12/2026
- **Decision**: the server never opens a TLS connection. A separate helper (a `curl` loop, a cron job, or the egg's startup script) follows Mojang's OIDC discovery document to its JWKS and writes it to a file. The server reads that file at startup and every 30 minutes.
- **Why**: keeps D28 intact for outbound traffic too; the JWKS changes rarely.
- **Consequences**: the JWKS file is untrusted input like any other (bounded parser). A bad or missing reload keeps the last valid set. With no valid set at all, online logins are refused and the server logs why. The egg starts the helper loop next to the server. A sample helper script ships in `tools/`.

## Short fuzzing, property tests and review (D31) — approved on 14/12/2026
- **Decision**: a decoder is covered by property tests (arbitrary input never panics and stays within its bounds; encode then decode returns the same value), a fuzz target run briefly (a few minutes, until coverage stops growing) and a code review. Hour-long fuzz campaigns are no longer an exit criterion.
- **Why**: on the first campaign, five of six targets reached their final coverage within 6 minutes; the remaining time repeated the same paths. Only the WebRTC peer target kept growing.
- **Consequences**: `tools/fuzz-campaign.sh` stays for occasional deep runs (the WebRTC peer, a rewritten decoder). Property tests run in `tools/verify.sh` with every other test.

## Who gets blocked (D32) — approved on 14/12/2026
- **Decision**: misbehaviour after login (movement kicks, budget kicks, recidivism) blocks the Xbox account (XUID). Abuse before login (UDP, signaling, malformed handshake or login packets) blocks the address: the IPv4 address or the IPv6 /64, for a short time. Amends D11 and D12 where they say "IP".
- **Why**: an IP block after login also hits every player behind the same CGNAT, 4G box or /64, and a cheater changes address in seconds; the account is what the cheater cannot change cheaply.
- **Consequences**: `guard` keeps two block lists (XUID, address). The address list only sees pre-login events. Behind a reverse proxy, the address is the client address the proxy reports, never the proxy's own (phase 0 audit WSG-01).

## Latency spikes are relative (D33) — approved on 14/12/2026
- **Decision**: a latency spike is a round trip more than 500 ms above the player's own recent median. A separate absolute ceiling (default 1,500 ms, configurable) still counts as a spike. Kick rule of D12 unchanged (5–10 spikes in the window). Amends D12.
- **Why**: a stable 600 ms player (satellite, another continent) was kicked about 12 s after every join (audit WSG-08).

## Movement checks log before they kick (D34) — approved on 14/12/2026
- **Decision**: `[guard] movement = "log" | "enforce"`, default `"log"` until a real-client capture and the differential tests validate the physics. In `"log"` mode, position corrections stay active; only movement kicks and their strikes are replaced by a log line.
- **Why**: the physics has never met a real client; a small systematic gap would kick every player within seconds (audit WSG-04).

## Flight follows the client (D35) — approved on 14/12/2026
- **Decision**: a player allowed to fly (creative, operator) is not checked: the server follows the client position.
- **Why**: maintainer's choice; server-side flight simulation comes later.
- **Consequences**: granting flight is granting free movement, teleport included. Only grant it to trusted players.

## World generation (D36) — approved on 14/12/2026
- **Decision**: vanilla-like terrain (relief, multi-noise biomes, caves, aquifers) built on a parity-ready base (Java-compatible RNG, seeding, noise router and climate). Terrain and biome parity with Bedrock is decided after a measurement against BDS (phase W0); feature and structure parity is never promised.
- **Details** (maintainer accepted the study's recommendations): crate `worldgen`; reference Java semantics chosen by W0, else 26.3+ single precision; definitions written as Rust from public facts and MIT tables (cubiomes, deepslate) with provenance in `data/README.md`, never Mojang files; decoration from frozen snapshots with a canonical merge (result independent of request order and thread count); seed sent to clients is 0; client-side generation off; per-player generation limits (32 chunks/s, burst 64, 16 in flight) and global caps, tuned by flood tests; no proto-chunk persistence; imported Bedrock chunks are treated as finished; BDS reference data kept as summaries only; autovectorization only (D4); `ChunkSource` designed so a WASM plugin generator fits later; lighting done lazily; generator updates leave seams, chunks stamped with `generator_version`.
- **Why**: Mojang publishes no modern Bedrock generator; exact parity is not reachable from public information, but a parity-ready base keeps the option open.

## Entities and mobs (D37) — approved on 14/12/2026
- **Decision**: per-chunk mob limits are proportional to the chunk's measured work, in deterministic work units, under fixed hard caps. Past a cap: refuse every new creation, then freeze AI, then delete only items, XP, ground projectiles and non-persistent mobs. Named, tamed and persistent mobs are never deleted; over-full chunks loaded from disk are quarantined.
- **Details** (maintainer accepted the study's recommendations): no ECS crate, a safe per-region arena with struct-of-arrays hot data and closed enums for kinds and goals; global runtime ids (fallback to per-viewer if a capture refuses it); own mob definitions written from facts, tested against a developer-supplied vanilla pack, never Mojang files committed; default caps from the study's table, configurable per world; Bedrock cap model (world 200, 9×9 area, density) shared across regions; distance-based AI throttling only under pressure; simulation distance 4 by default, 8 at most until benchmarks; pathfinding on the region thread with a budget; update rate by distance after a capture confirms the client honours `Ticks`; `[guard] combat = "log"` first, as D34; pushes bounded, no Java cramming damage; entity reach measured against BDS before enforcing; plugins go through the same creation gate, caps come from config only.
- **Why**: the maintainer asked for limits that stop lag machines; measured work catches what a plain count misses.

## Order of the next work (D38) — approved on 14/12/2026
- **Decision**: world generation before mobs. Mobs need real terrain for spawning and navigation.

## Vanilla terrain definitions written from generated data (D39) — approved on 14/12/2026
- **Decision**: the vanilla density graph, noise parameters, noise settings and biome parameter lists are written as Rust code by reading the worldgen data that the official Java server.jar data generator exports on a developer's machine. The generated files are never committed or redistributed; each Rust definition records the Java version it was read from. Decompiled code stays forbidden. Amends D36 ("never Mojang files" now means never Mojang files in the repository).
- **Why**: Mojang publishes the overworld terrain only as this data; the MIT tables we already use (cubiomes) are numbers from the same source. Reading it keeps the parity option of D36 open.

## Disk I/O on a dedicated thread (D40) — approved on 14/12/2026
- **Decision**: world storage reads and writes run on a dedicated OS thread, not on Tokio. Amends D18 for disk I/O; network I/O stays on Tokio.
- **Why**: blocking file calls and fsync do not belong on the async runtime, and one owner of the region files keeps the commit order simple (docs/STORAGE.md).

## Block updates and fluids (D41) — approved on 15/12/2026
- **Decision**: block updates, scheduled ticks, falling blocks and fluids run in one server engine owned by the world simulation. Vanilla rules are kept, including infinite water sources, but the engine is our own: per-chunk tick queues with deduplication, a per-tick cost budget that defers work to later ticks instead of stretching the tick, bounded flow searches, and block changes batched per sub-chunk before they are sent. Results are deterministic and do not depend on thread count or update order inside a tick. Pending ticks are saved with the chunk.
- **Why**: vanilla fluid and gravity updates are a known source of lag and lag machines; a budget that degrades speed of flow under load keeps the tick within D-budgets (security > performance > vanilla fidelity).
