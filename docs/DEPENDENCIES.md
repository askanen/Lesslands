# Dependencies

Every dependency is listed here before it is added. Status: candidate (not audited), audited (date, by whom), rejected.

| Crate | Purpose | License | `unsafe` | Status | Notes |
|---|---|---|---|---|---|
| `raknet` (bedrock-crustaceans) | RakNet transport, sans-I/O core with Tokio adapter | Apache-2.0 | None found | Candidate | Has fuzz targets and `deny.toml`. Audit and fuzz before phase 0 ends. |
| `nbtx` | Little-endian and varint NBT | Apache-2.0 | Tests only | Candidate | Has fuzz targets. |
| `p384`, `sha2`, `aes`, `cfb8` (RustCrypto) | ECDH, packet checksum, encryption | MIT OR Apache-2.0 | Internal | Candidate | Encryption mode to confirm against 1.26.70. |
| `flate2` with `miniz_oxide` backend | Raw deflate for batches and world chunks | MIT OR Apache-2.0 | `miniz_oxide` forbids it | Candidate | Pure Rust backend only, never the zlib C backend. |
| `jsonwebtoken` or RustCrypto `ecdsa` + `rsa` | OIDC token and legacy chain verification | MIT | To check | Candidate | Must support ES384 and RS256. |
| `tokio` | Network and disk I/O | MIT | Yes | Candidate | Goes in `UNSAFE.md`. |
| `rayon` | Generation and pathfinding pool | MIT OR Apache-2.0 | Yes | Candidate | Goes in `UNSAFE.md`. |
| `wasmtime` | Plugin runtime | Apache-2.0 WITH LLVM-exception | Yes | Candidate (phase 3) | Goes in `UNSAFE.md`. |

## Rejected

| Crate | Reason |
|---|---|
| `bedrock-rs` | `unsafe` in its network layer, not on crates.io. Kept as a reference for packet layouts. |
| `mojang-leveldb` | Binding to Mojang's C++ LevelDB, about 43 `unsafe` blocks. |
| `rusty-leveldb` | `unsafe` in its skiplist. Lesslands writes its own safe reader and writer (`leveldb` crate); world files are untrusted input. |
| `rust-raknet`, `raknet-rs` (MemoriesOfTime) | Several `unsafe` blocks; the first has no public repository anymore. |
| `snap` (Snappy) | Snappy is optional in the protocol and crashes some clients without AVX2. Deflate only. |

## Reference implementations (read, never copied)

gophertunnel and Dragonfly (Go, MIT) for protocol layouts and login. Folia documentation for region rules. Alternate Current for redstone update order.
