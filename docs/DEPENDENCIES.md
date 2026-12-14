# Dependencies

Every dependency is listed here before it is added. Status: candidate (not audited), audited (date, by whom), rejected.

| Crate | Purpose | License | `unsafe` | Status | Notes |
|---|---|---|---|---|---|
| `str0m` (git `c4459022b3982a115ac1b1049aa6dfb85f688f90`, `rust-crypto` only, no default features) | WebRTC peer (ICE, DTLS, SCTP, data channels), sans-I/O (`net`); client side of the `lesslands-flood` test tool | MIT OR Apache-2.0 | Forbidden in main crate; its tree is in `UNSAFE.md` | Audited 13/12/2026: in use in `net` since 13/12/2026, `DirectApi` only | 0.26.0 with `rust-crypto` still pulls aws-lc-sys; this revision does not (`cargo tree`: no `cc`, `cmake`, `bindgen`, aws-lc or openssl). ICE does not bound peer-reflexive candidates and pairs (high): `net` caps the STUN sources and mapped addresses it lets through. Its SDP API answers `passive` (we must be DTLS client): never used. No API to set the SCTP inbound stream limit: the fork enforces the negotiated count instead. Its `_internal_test_exports` feature seeds the DTLS RNG with a constant: never enable it. |
| `dimpl` (git `2123bfa6de582d7612471633aff530ffc1f17c51` via `[patch.crates-io]`; `rust-crypto`, `rcgen`) | DTLS for `str0m`, active role; self-signed P-256 DTLS certificate (`net`) | MIT OR Apache-2.0 | Forbidden | Audited 13/12/2026: in use in `net` since 13/12/2026 | 0.9.0 panics on certificates over 2000 bytes (fixed at this revision, unreleased). `rcgen` only encodes the certificate; the key comes from the RustCrypto provider, no aws-lc. |
| `sctp-proto` (fork `askanen/sctp-proto` at `19abbe490fa16c811e03bd258414b0d734bf8a9d` via `[patch.crates-io]`) | SCTP over DTLS, sans-I/O, through `str0m` | MIT OR Apache-2.0 | Forbidden | Audited 13/12/2026: temporary fork from adbdce9, fixes sent upstream; in use since 13/12/2026 | Panic in reassembly sort (fixed upstream at HEAD). Fixed in the fork: receive window bypass with unbounded memory, memory amplification, unbounded SACK gap blocks, negotiated inbound stream count enforced, bounded receive storage. Back to crates.io once upstream releases the fixes. |
| `raknet` (bedrock-crustaceans) | RakNet transport, sans-I/O core | Apache-2.0 | None found | Audited 13/12/2026 (static reading, commit 58da4e2): fork the sans-I/O core, drop `raknet-tokio` | Two critical and three high findings before handshake (unbounded `Vec::insert` on decreasing reliable indexes, panic on forged pong timestamp on Windows, 64 MiB buffer per pending session, cookies off by default, `NEW_INCOMING_CONNECTION` accepted without `ConnectionRequest`). Secondary transport (D27): only worked on if RakNet stays relevant. |
| `p384` 0.14.0 (`ecdsa`, `pem`, `getrandom`; no `std`, no `alloc`) | NetherNet server identity: ES384 signatures of the `a=identity` JWT and fingerprint JWS, PEM key file (`net`); client key (`cpk`) parsing and ES384 verification of client data and fingerprint JWS (`auth`, features `ecdsa` and `pkcs8` only) | Apache-2.0 OR MIT | None in the crate; RustCrypto dependencies listed in `UNSAFE.md` | Candidate, in use in `net` since 13/12/2026 | Same major line as the str0m/dimpl tree (`ecdsa` 0.17, `elliptic-curve` 0.14, `sha2` 0.11). Deterministic RFC 6979 signing, no RNG at sign time. Features `std` and `alloc` are off on purpose: they put `serde` and `syn` in the lock file. |
| `base64ct` 1.8.3 (`alloc`) | Base64 and base64url for JWT, JWS and `a=identity` (`net`); token, client data, `cpk`, skin images (`auth`) | Apache-2.0 OR MIT | `from_utf8_unchecked` on encoder output (`UNSAFE.md`) | Candidate, in use in `net` since 13/12/2026 | Constant-time; already pulled by `pem-rfc7468`. |
| `getrandom` 0.4.4 | OS random source: identity key generation and ICE credentials (`net`) | MIT OR Apache-2.0 | Yes (`UNSAFE.md`) | Candidate, in use in `net` since 13/12/2026 | Already in the tree through RustCrypto; declared directly so `net` does not reach it through a re-export. |
| `nbtx` | Little-endian and varint NBT | Apache-2.0 | Tests only | Candidate | Has fuzz targets. |
| `p384`, `sha2`, `aes`, `ctr` (RustCrypto) | ECDH, packet checksum, encryption (RakNet only, D27) | MIT OR Apache-2.0 | Internal | Candidate | AES-256-CTR, IV = key[0..12] + 00 00 00 02 (gophertunnel and acacia agree). |
| `miniz_oxide` 0.9.1 (`with-alloc` only), with `adler2` 2.0.1 | Raw deflate of game batches (`proto::compression`) and of world chunk records (`storage`) | MIT OR Zlib OR Apache-2.0 (`adler2`: 0BSD OR MIT OR Apache-2.0) | Forbidden in both | Candidate, in use in `proto` and `storage` since 14/12/2026 | Used directly instead of `flate2`: no C backend can be selected by a feature. Inflate goes through `decompress_to_vec_with_limit` with a hard output cap (decompression bombs). |
| `rsa` 0.10.0 (`pkcs1v15` only, no default features) | RS256 verification of the OIDC identity token against the JWKS (`auth`); signs test tokens in the `net` end-to-end test (dev-dependency) and in the `lesslands-flood` test tool | MIT OR Apache-2.0 | `forbid(unsafe_code)`; pulls `crypto-primes` 0.7.2 (`deny(unsafe_code)`, none found) and `crypto-bigint` (`UNSAFE.md`) | Candidate, in use in `auth` since 13/12/2026 | Public-key verification only. RUSTSEC-2023-0071 (Marvin timing attack) is fixed from 0.10.0 and concerns private-key operations, which `auth` never does. Its `crypto-bigint/alloc` feature puts `serdect`, `serde` and `syn` in the lock file without building them (`UNSAFE.md`). `jsonwebtoken` not used: JWS split and verify are a few lines on top of `rsa` and `p384`, and its other backend is aws-lc. JSON is parsed by a bounded parser in `auth` (depth, value count, duplicate keys), no `serde_json`. |
| `tokio` 1.54.2 (`net`, `rt`, `time`, `sync`, `io-util`, and `signal` in `server`; no default features, no `macros`) | Network I/O loop of `net::runtime` (UDP socket, signalling listener, bounded channels); SIGINT, SIGTERM and Windows console events in `server`; later disk I/O | MIT | Yes (`UNSAFE.md`, with `mio`, `socket2`, `signal-hook-registry` and `errno`) | Candidate, in use in `net` since 13/12/2026 | `macros` left out to keep proc macros out of the build; the loop uses one inbox channel instead of `select!`. |
| `serde_json` 1.0.157 (dev-dependency) | Differential tests only: JSON oracle against the `auth` parser and the `net` string escaper, reader of the committed oracle vectors (`net`, `auth`, `proto`, `sim`, `server`, `worldgen`) and of the synthetic data pack in the `worldgen` tests | MIT OR Apache-2.0 | Yes (`UNSAFE.md`, with `itoa` and `zmij`) | Candidate, dev-only since 14/12/2026 | Never linked into the server: the bounded parser in `auth` stays the only JSON parser on the input path. `worldgen` turns on `float_roundtrip`: without it a decimal is sometimes parsed one ulp off, which breaks bit-exact comparisons. |
| `httparse` 1.10.1 (dev-dependency) | Differential tests only: HTTP/1.1 request oracle against `net::nethernet::http` | MIT OR Apache-2.0 | Yes (`UNSAFE.md`) | Candidate, dev-only since 14/12/2026 | Oracle only; our request parser stays hand-written and bounded. |
| `zune-inflate` 0.2.54 (dev-dependency, no default features) | Differential tests only: second, independent raw inflater against `proto::compression` | MIT OR Apache-2.0 OR Zlib | None found in the crate; default features off so `simd-adler32` is not pulled | Candidate, dev-only since 14/12/2026 | Independent of `miniz_oxide`. |
| `proptest` 1.12.0 (`std` only: no `fork`, no `timeout`, no `bit-set`) | Property tests of every decoder (D31); dev-dependency of `proto`, `net`, `auth`, `world`, `sim`, `guard`, `storage`, declared once in `[workspace.dependencies]` | MIT OR Apache-2.0 | Yes, dev-only (`UNSAFE.md`, with `bitflags`, `core_detect`, `unarray`) | Candidate, in use since 14/12/2026 | `fork` and `timeout` left out: they pull `rusty-fork`, `tempfile` and `wait-timeout`. Failure persistence is switched off in every test config so no `proptest-regressions` files are written; failing cases are kept as plain regression tests. Never in a normal build. |
| `rayon-core` 1.13.0 (default features; no `web_spawn`) | Dedicated generation pool of `worldgen` (`ThreadPoolBuilder`, `ThreadPool::spawn`); later pathfinding | MIT OR Apache-2.0 | Yes, with `crossbeam-deque`, `crossbeam-epoch`, `crossbeam-utils` (`UNSAFE.md`) | Candidate, in use in `worldgen` since 14/12/2026 | `rayon-core` instead of `rayon`: only the pool is used, and the parallel iterators of `rayon` (plus `either`) are the bulk of the `unsafe` in the tree. Panics in a job are caught by `worldgen` (`catch_unwind`) and the pool has a panic handler, so a generator panic never aborts the process. Never the global pool. |
| `wasmtime` | Plugin runtime | Apache-2.0 WITH LLVM-exception | Yes | Candidate (phase 3) | Goes in `UNSAFE.md`. |

## Game data

Block states, item tables and hashes are data, not code; they ship with the server. Provenance, commits and SHA-256 of every file: `data/README.md`.

| Source | License | State on 13/12/2026 | Status |
|---|---|---|---|
| CloudburstMC/Data (commit `1e0c2ffd`) | Apache-2.0 | 1.26.70 | In use: `data/entity_identifiers.nbt` (gunzipped), licence in `data/LICENSE-cloudburst-data`. Block palette, item list and biome list used to cross-check, not embedded |
| Dragonfly data files (commit `9e625a7c`) | MIT | 1.26.70 | In use: `data/block_states.nbt`, `vanilla_items.nbt`, `voxel_shapes.nbt`, `data_driven_blocks.nbt` copied unchanged; `data/biome_definitions.nbt` generated from its biome registry by `tools/oracles/gophertunnel` |
| pmmp/BedrockData | CC0 | Stale (1.26.30) | Fallback |
| Mojang bedrock-samples, bedrock-protocol-docs | Minecraft EULA | Current | Read only, never embedded |

## Rejected

| Crate | Reason |
|---|---|
| `bedrock-rs` | `unsafe` in its network layer, not on crates.io. Kept as a reference for packet layouts. |
| `mojang-leveldb` | Binding to Mojang's C++ LevelDB, about 43 `unsafe` blocks. |
| `rusty-leveldb` | `unsafe` in its skiplist. Lesslands writes its own safe reader and writer (`leveldb` crate); world files are untrusted input. |
| `rust-raknet`, `raknet-rs` (MemoriesOfTime) | Several `unsafe` blocks; the first has no public repository anymore. |
| `aws-lc-rs`, `openssl` | C crypto libraries (D27). Banned in `deny.toml`. |
| `snap` (Snappy) | Snappy is optional in the protocol and crashes some clients without AVX2. Deflate only. |

## Ported code

Algorithms translated to Rust, not linked. Each upstream licence is kept unchanged next to the port.

| Source | License | Ported into | Notice |
|---|---|---|---|
| deepslate 0.24.0 and 0.27.3 (misode/deepslate, npm) | MIT | `worldgen`: xoroshiro128++ and its seeding, positional and hashed forks, improved, octave, normal and blended noise, the density function semantics (bounds, splines, caches, interpolation); from 0.27.3 the fBm noise, the layered blended noise, `gradient`, `lerp` and `interval_select`, and the climate R-tree (`climate.rs`); from 0.27.3 also the aquifer (`terrain/aquifer.rs`, with the corrections listed in `docs/WORLDGEN.md`) and the order in which the surface system walks a column (`terrain/surface.rs`, `terrain/mod.rs`) | `crates/worldgen/LICENSE-deepslate` |
| cubiomes, commit e61f90580cbdd883214a8054670dacae655e59c0 | MIT | `worldgen`: single precision spline rounding, MD5 constants of the octave names used as test values | `crates/worldgen/LICENSE-cubiomes` |

`java.util.Random` follows the Java SE API specification. MD5 follows RFC 1321. Where deepslate, cubiomes and the specification disagree: `docs/WORLDGEN.md`.

## Reference implementations (read, never copied)

gophertunnel and Dragonfly (Go, MIT) for protocol layouts and login. Folia documentation for region rules. Alternate Current for redstone update order.
