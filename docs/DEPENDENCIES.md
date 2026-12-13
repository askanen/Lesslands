# Dependencies

Every dependency is listed here before it is added. Status: candidate (not audited), audited (date, by whom), rejected.

| Crate | Purpose | License | `unsafe` | Status | Notes |
|---|---|---|---|---|---|
| `str0m` | WebRTC peer (ICE, data channels), sans-I/O | MIT OR Apache-2.0 | Forbidden in main crate; 46 crates with `unsafe` in its tree at HEAD | Audited 13/12/2026: adopt at a pinned git revision, `DirectApi` only | 0.26.0 with `rust-crypto` still pulls aws-lc-sys; HEAD does not. ICE does not bound peer-reflexive candidates and pairs (high). Its SDP API answers `passive` (we must be DTLS client): never use it. |
| `dimpl` | DTLS 1.2/1.3, sans-I/O | MIT OR Apache-2.0 | Forbidden | Audited 13/12/2026: adopt at 2123bfa or later, DTLS 1.2, active role | 0.9.0 panics on certificates over 2000 bytes (fixed at HEAD, unreleased). `rust-crypto` only. |
| `sctp-proto` | SCTP over DTLS, sans-I/O | MIT OR Apache-2.0 | Forbidden | Audited 13/12/2026: temporary fork from adbdce9, fixes sent upstream | Panic in reassembly sort (fixed at HEAD). Still at HEAD: receive window bypass with unbounded memory, about ×1000 memory amplification, unbounded SACK gap blocks and stream count. |
| `raknet` (bedrock-crustaceans) | RakNet transport, sans-I/O core | Apache-2.0 | None found | Audited 13/12/2026 (static reading, commit 58da4e2): fork the sans-I/O core, drop `raknet-tokio` | Two critical and three high findings before handshake (unbounded `Vec::insert` on decreasing reliable indexes, panic on forged pong timestamp on Windows, 64 MiB buffer per pending session, cookies off by default, `NEW_INCOMING_CONNECTION` accepted without `ConnectionRequest`). Secondary transport (D27): only worked on if RakNet stays relevant. |
| `p384` 0.14.0 (`ecdsa`, `pem`, `getrandom`; no `std`, no `alloc`) | NetherNet server identity: ES384 signatures of the `a=identity` JWT and fingerprint JWS, PEM key file (`net`); client key (`cpk`) parsing and ES384 verification of client data and fingerprint JWS (`auth`, features `ecdsa` and `pkcs8` only) | Apache-2.0 OR MIT | None in the crate; RustCrypto dependencies listed in `UNSAFE.md` | Candidate, in use in `net` since 13/12/2026 | Same major line as the str0m/dimpl tree (`ecdsa` 0.17, `elliptic-curve` 0.14, `sha2` 0.11). Deterministic RFC 6979 signing, no RNG at sign time. Features `std` and `alloc` are off on purpose: they put `serde` and `syn` in the lock file. |
| `base64ct` 1.8.3 (`alloc`) | Base64 and base64url for JWT, JWS and `a=identity` (`net`); token, client data, `cpk`, skin images (`auth`) | Apache-2.0 OR MIT | `from_utf8_unchecked` on encoder output (`UNSAFE.md`) | Candidate, in use in `net` since 13/12/2026 | Constant-time; already pulled by `pem-rfc7468`. |
| `getrandom` 0.4.4 | OS random source: identity key generation and ICE credentials (`net`) | MIT OR Apache-2.0 | Yes (`UNSAFE.md`) | Candidate, in use in `net` since 13/12/2026 | Already in the tree through RustCrypto; declared directly so `net` does not reach it through a re-export. |
| `nbtx` | Little-endian and varint NBT | Apache-2.0 | Tests only | Candidate | Has fuzz targets. |
| `p384`, `sha2`, `aes`, `ctr` (RustCrypto) | ECDH, packet checksum, encryption (RakNet only, D27) | MIT OR Apache-2.0 | Internal | Candidate | AES-256-CTR, IV = key[0..12] + 00 00 00 02 (gophertunnel and acacia agree). |
| `flate2` with `miniz_oxide` backend | Raw deflate for batches and world chunks | MIT OR Apache-2.0 | `miniz_oxide` forbids it | Candidate | Pure Rust backend only, never the zlib C backend. |
| `rsa` 0.10.0 (`pkcs1v15` only, no default features) | RS256 verification of the OIDC identity token against the JWKS (`auth`) | MIT OR Apache-2.0 | `forbid(unsafe_code)`; pulls `crypto-primes` 0.7.2 (`deny(unsafe_code)`, none found) and `crypto-bigint` (`UNSAFE.md`) | Candidate, in use in `auth` since 13/12/2026 | Public-key verification only. RUSTSEC-2023-0071 (Marvin timing attack) is fixed from 0.10.0 and concerns private-key operations, which `auth` never does. Its `crypto-bigint/alloc` feature puts `serdect`, `serde` and `syn` in the lock file without building them (`UNSAFE.md`). `jsonwebtoken` not used: JWS split and verify are a few lines on top of `rsa` and `p384`, and its other backend is aws-lc. JSON is parsed by a bounded parser in `auth` (depth, value count, duplicate keys), no `serde_json`. |
| `tokio` | Network and disk I/O | MIT | Yes | Candidate | Goes in `UNSAFE.md`. |
| `rayon` | Generation and pathfinding pool | MIT OR Apache-2.0 | Yes | Candidate | Goes in `UNSAFE.md`. |
| `wasmtime` | Plugin runtime | Apache-2.0 WITH LLVM-exception | Yes | Candidate (phase 3) | Goes in `UNSAFE.md`. |

## Game data

Block states, item tables and hashes are data, not code; they ship with the server.

| Source | License | State on 13/12/2026 | Status |
|---|---|---|---|
| CloudburstMC/Data | Apache-2.0 | 1.26.70 | Candidate; block palette used to cross-check ids, not embedded |
| Dragonfly data files | MIT | 1.26.70 | In use: `data/block_states.nbt` (provenance in `data/README.md`) |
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

## Reference implementations (read, never copied)

gophertunnel and Dragonfly (Go, MIT) for protocol layouts and login. Folia documentation for region rules. Alternate Current for redstone update order.
