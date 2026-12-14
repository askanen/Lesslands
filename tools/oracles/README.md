# Differential test oracles

Generators of test vectors from independent implementations. Their output is committed under `tests/data/differential/` and read by the `differential*.rs` tests of each crate. No code from these projects enters Lesslands (D3): only generated data. Provenance of every vector file: `tests/data/differential/SOURCES.md`.

| Generator | Produces | Oracle and version | Licence |
|---|---|---|---|
| `gophertunnel/` (Go module) | `packets/`: gophertunnel-encoded bodies of every v0 packet for random field values, plus the values and packet headers. `nbt/`: network little-endian varint NBT documents and mutations with gophertunnel's verdict. `chunks/`: Dragonfly sub-chunk and LevelChunk payloads for random paletted contents, and a digest of its block registry. `vanilla/`: the `VoxelShapes` and `BiomeDefinitionList` bodies Dragonfly sends, and the items, data-driven blocks and actor identifiers of `data/` as gophertunnel decodes them (canonical NBT). Also writes `data/biome_definitions.nbt` from Dragonfly's biome registry | gophertunnel v1.64.1 (protocol 2259, 1.26.70); Dragonfly v0.11.7-0.20261213220219-a17770d8eb50 | MIT |
| `bedsim/` (Go module) | `movement/`: per-tick inputs, position, velocity and on-ground for scripted and seeded random traces (walk, sprint, jump, sneak at an edge, step-up, fall), with the world they run in | bedsim commit 9c12b344afde (pulls Dragonfly 3e3556bddb5f and gophertunnel 1706d533aa80); observed against BDS up to 1.26.52 | MIT |
| `login_vectors.py` | `login/`: connection requests (OIDC RS256 token, ES384 client data, JWKS, fixed time) with the verdict expected from RFC 7515/7519 and the protocol notes | Python 3.14.10, `cryptography` 51.0.1 | Apache-2.0 OR BSD-3-Clause |
| `zlib_vectors.py` | `deflate/`: raw deflate streams (wbits=-15) at several levels and strategies, malformed and mutated streams with zlib's verdict | Python 3.14.10, zlib 1.3.1.zlib-ng | Zlib |

All generators are deterministic (fixed seeds). Regenerate from the repository root:

```sh
(cd tools/oracles/gophertunnel && go run . ../../../tests/data/differential ../../../data)
(cd tools/oracles/bedsim && go run . ../../../tests/data/differential/movement)
python3 -I tools/oracles/login_vectors.py tests/data/differential/login
python3 -I tools/oracles/zlib_vectors.py tests/data/differential/deflate/zlib.json
```

The Go modules pin exact versions in `go.mod` and `go.sum`. Only run them with `go run` from their own directory; nothing else from the downloaded modules is executed. Keep the vectors under about 5 MB in total.

Movement traces are compared with a 1e-5 block tolerance: bedsim multiplies sin(yaw) × impulse × force in another order and uses Go's `math32` sin/cos, which gives one ulp of velocity on some ticks. The worst drift seen is 1.4e-6 block (sprint_jumps), about one ulp of a coordinate near 12; 1e-5 keeps margin for coordinates up to 64.
