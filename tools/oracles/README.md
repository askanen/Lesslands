# Differential test oracles

Generators of test vectors from independent implementations. Their output is committed under `tests/data/differential/` and read by the `differential*.rs` tests of each crate. No code from these projects enters Lesslands (D3): only generated data. Provenance of every vector file: `tests/data/differential/SOURCES.md`.

| Generator | Produces | Oracle and version | Licence |
|---|---|---|---|
| `gophertunnel/` (Go module) | `packets/`: gophertunnel-encoded bodies of every v0 packet for random field values, plus the values and packet headers. `nbt/`: network little-endian varint NBT documents and mutations with gophertunnel's verdict. `chunks/`: Dragonfly sub-chunk and LevelChunk payloads for random paletted contents, and a digest of its block registry. `vanilla/`: the `VoxelShapes` and `BiomeDefinitionList` bodies Dragonfly sends, and the items, data-driven blocks and actor identifiers of `data/` as gophertunnel decodes them (canonical NBT). Also writes `data/biome_definitions.nbt` from Dragonfly's biome registry | gophertunnel v1.64.1 (protocol 2259, 1.26.70); Dragonfly v0.11.7-0.20261213220219-a17770d8eb50 | MIT |
| `bedsim/` (Go module) | `movement/`: per-tick inputs, position, velocity and on-ground for scripted and seeded random traces (walk, sprint, jump, sneak at an edge, step-up, fall), with the world they run in | bedsim commit 9c12b344afde (pulls Dragonfly 3e3556bddb5f and gophertunnel 1706d533aa80); observed against BDS up to 1.26.52 | MIT |
| `login_vectors.py` | `login/`: connection requests (OIDC RS256 token, ES384 client data, JWKS, fixed time) with the verdict expected from RFC 7515/7519 and the protocol notes | Python 3.14.10, `cryptography` 51.0.1 | Apache-2.0 OR BSD-3-Clause |
| `zlib_vectors.py` | `deflate/`: raw deflate streams (wbits=-15) at several levels and strategies, malformed and mutated streams with zlib's verdict | Python 3.14.10, zlib 1.3.1.zlib-ng | Zlib |
| `deepslate/` (Node project) | world generation vectors, see below: `rng`, `noise`, `climate`, `router`, `biomes`, `height`; `compare.mjs` checks deepslate against cubiomes | deepslate 0.24.0 (npm) | MIT; dependencies gl-matrix MIT, md5 BSD-3-Clause, pako MIT AND Zlib, charenc and crypt BSD-3-Clause, is-buffer MIT |
| `cubiomes/` (C) | `build.sh` fetches and builds cubiomes; `dump.c` writes biome ids per quart, climate noise, RNG and noise samples as JSON | cubiomes commit e61f90580cbdd883214a8054670dacae655e59c0 (2024-11-10, up to Java 1.21 "WD") | MIT |

All generators are deterministic (fixed seeds). Regenerate from the repository root:

```sh
(cd tools/oracles/gophertunnel && go run . ../../../tests/data/differential ../../../data)
(cd tools/oracles/bedsim && go run . ../../../tests/data/differential/movement)
python3 -I tools/oracles/login_vectors.py tests/data/differential/login
python3 -I tools/oracles/zlib_vectors.py tests/data/differential/deflate/zlib.json
```

The Go modules pin exact versions in `go.mod` and `go.sum`. Only run them with `go run` from their own directory; nothing else from the downloaded modules is executed. Keep the vectors under about 5 MB in total.

Movement traces are compared with a 1e-5 block tolerance: bedsim multiplies sin(yaw) × impulse × force in another order and uses Go's `math32` sin/cos, which gives one ulp of velocity on some ticks. The worst drift seen is 1.4e-6 block (sprint_jumps), about one ulp of a coordinate near 12; 1e-5 keeps margin for coordinates up to 64.

## World generation oracles

Dev-only, nothing here is compiled into the server. Full outputs go to `tools/oracles/deepslate/out/` and `tools/oracles/cubiomes/out/` (git-ignored); a sample under 200 KB is committed in `tests/data/worldgen/` (provenance: `tests/data/worldgen/SOURCES.md`). Every JSON file carries a `meta` block with the oracle, its version, its licence and the data used.

### deepslate

```sh
cd tools/oracles/deepslate
npm ci --ignore-scripts
node generate.mjs --out out/synthetic
node generate.mjs --out ../../../tests/data/worldgen/deepslate-synthetic --sample
node compare.mjs --report out/agreement.json
```

`npm ci --ignore-scripts` installs the exact tree of `package-lock.json` (deepslate 0.24.0 pinned in `package.json` too) and runs no install script. Node 22 or later (tested with 26.15).

- `rng.json`: xoroshiro128++ for 8 seeds (including 0, -1 and the i64 limits): upgraded state, `nextLong`/`nextInt`/`nextFloat`/`nextDouble`, `fork`, `forkPositional`, `fromHashOf(name)` with the MD5 digest from `node:crypto`. Legacy section: `java.util.Random` values from the Java SE specification (reimplemented in `lib/random.mjs`) with a per-method verdict on deepslate.
- `noise.json`: ImprovedNoise, PerlinNoise and NormalNoise for explicit xoroshiro states and for seed-derived named noises, and BlendedNoise (`old_blended_noise`). Octave parameters are test values chosen for coverage, not game data.
- `climate.json`: the six climate noises of the 1.18+ overworld seeded from the world seed by name (`minecraft:temperature`...). Their first octaves and amplitudes come from cubiomes `biomenoise.c` (MIT), not from Mojang files.
- `router.json`, `biomes.json`, `height.json`: noise router fields at block points, biome per quart (levels and surface) and the top solid block per column (highest y with `final_density > 0`, no aquifer, carver, surface rule or feature). They need a data pack and a biome list, see below; by default they run on the synthetic pack.

Chunk positions: `--grid N --step S` (N x N chunks, S chunks apart, centred on the origin; default 20 and 16 = the 400 chunks of the W0 probe) or `--chunk-list FILE` (JSON array of `[cx, cz]`). Seeds: `--seeds`. `--height-stride 1` gives every column (slow with a real pack). `--help` lists the rest. Output is deterministic and independent of chunk order.

What deepslate needs and Lesslands does not ship. deepslate contains no game data. For the overworld it needs: `worldgen/noise/*.json` (noise parameters), `worldgen/density_function/**/*.json` (the router graph: continents, erosion, ridges, depth, factor, jaggedness, sloped cheese, caves, veins), `worldgen/noise_settings/overworld.json`, and an explicit multi-noise biome parameter list `{"biomes": [{"biome", "parameters": {temperature, humidity, continentalness, erosion, depth, weirdness, offset}}]}` (Mojang builds this list in code; the server data generator exports it as `reports/biome_parameters/minecraft/overworld.json`, verified with 1.21.11 and 26.3). All of these are Mojang files: none was downloaded. A developer who owns the game can unpack them and point the tool at them, never committing them:

```sh
node generate.mjs --out out/vanilla --pack /path/to/pack-root --biome-list /path/to/biomes.json --noise-settings minecraft:overworld --sections router,biomes,height
```

`--pack` is the directory that holds `data/<namespace>/worldgen/`. Without game data the harness runs on `fixtures/synthetic-pack/` (namespace `lesslands_test`, written for Lesslands, 67 synthetic biomes): its density graph uses every function type of the 1.21 format (splines, `weird_scaled_sampler`, `old_blended_noise`, `range_choice`, `interpolated`, the cache wrappers, `y_clamped_gradient`, `shifted_noise`...) with invented numbers, so it exercises a Rust evaluator but says nothing about vanilla terrain.

Version: deepslate 0.24.0 (2025-07-06) reads the Java 1.21.x data format (router with `initial_density_without_jaggedness`; `preliminary_surface_level` arrives in 0.25.0, 2026-01-02, and the 26.3 single-precision format with `material_rule` in 0.27.x). The package does not name a Minecraft version; this is inferred from its fields. Newer formats need a deepslate bump and new fixtures.

Known deepslate deviations (found while writing the vectors; the first is confirmed against the Java specification and cubiomes, the others come from its output and its published code):

- `LegacyRandom.nextDouble` does not follow `java.util.Random` (`next(30)` scaled by 2^-30 instead of `next(26)`, `next(27)`): its legacy values are wrong from the 8th digit. Every other legacy method matches the specification and cubiomes. Anything built on it (SimplexNoise offsets, legacy noises) is suspect.
- `PositionalRandom.at(x, y, z)` does not wrap the position seed to 64 bits (`lo` exceeds 2^64 for most positions) and multiplies in float64. The vectors keep a few examples under `at_defect` and no expected values. Aquifers and ore veins use it, so deepslate is not an oracle for them.
- Climate parameters are searched unquantized in float64; the game quantizes targets to 1/10000.
- Cubic splines are evaluated in float32 (`Math.fround`), the rest in float64; `interpolated` is deepslate's own cell interpolation, pointwise, not a full NoiseChunk.

### cubiomes

```sh
tools/oracles/cubiomes/build.sh
tools/oracles/cubiomes/vectors.sh tools/oracles/cubiomes/out
tools/oracles/cubiomes/build/cubiomes-dump biomes --seed 12345 --grid 20 --step 16 --qy 15,-8,40 --surface
```

`build.sh` clones `github.com/Cubitect/cubiomes` into `tools/oracles/cubiomes/build/` (git-ignored; override with `CUBIOMES_BUILD_DIR`), checks out the pinned commit and builds `libcubiomes.a` and `cubiomes-dump` with plain `-O2`/`-O3 -fwrapv` (no `-ffast-math`, no `-march=native`). `vectors.sh OUT [GRID STEP QY MC SEEDS]` writes one `biomes_<seed>.json` per seed (default: the same 3 seeds, 400 chunks and levels as deepslate). `cubiomes-dump` modes: `biomes` (per chunk, 4x4 quarts per level; `--surface` adds the biome at the surface height that cubiomes estimates from the climate, which is an approximation), `points` (biome at explicit `qx:qy:qz` quarts), `climate` (raw climate noises and quantized climate at points), `rng`, `noise`. Versions: `--mc "1.21 WD"` (default, newest tables), `1.21.3`, `1.21.1`, `1.20`... Cubiomes stops at 1.21 "WD"; it has no real heights.

### Agreement (deepslate 0.24.0 vs cubiomes e61f905, 14/12/2026)

`node compare.mjs` runs the checks that need no game data; the numbers are in `tests/data/worldgen/oracle_agreement.json`.

- xoroshiro128++ (seed upgrade, nextLong, nextInt, nextFloat, nextDouble): 100%, bit-exact.
- `java.util.Random`: the specification and cubiomes agree 100%; deepslate agrees except `nextDouble` (0%).
- Perlin, octave and double Perlin noise from explicit states: 100% within 2.3e-16.
- The six named climate noises (MD5 name hashing, seed expansion, octave parameters), 3 seeds x 200 points: 100% within 2.3e-16.
- Biome ids, 3 seeds x 400 chunks at surface level quarts: not measurable here, it needs the data above. `node compare.mjs --biomes out/vanilla/biomes.json` does it once a vanilla `biomes.json` exists (it queries cubiomes at the very quarts deepslate used and lists the most frequent disagreements); `--selftest` checks that code on cubiomes data with a known 10% perturbation.
- Measured on 14/12/2026 with the Java 1.21.11 worldgen data and biome parameter list exported locally by the official server.jar data generator (`java -DbundlerMainClass=net.minecraft.data.Main -jar server.jar --server --reports`, kept outside the repository): 76,748 of 76,800 quarts agree (99.93 %). 32 of the 52 disagreements are `pale_garden` (deepslate) vs `dark_forest` (cubiomes): cubiomes "1.21 WD" predates the pale garden.

Both oracles are derived from Mojang's game by other people (the research note's section 2.3): treat their agreement as evidence about the algorithm, not about Bedrock.
