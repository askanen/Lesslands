# Differential test oracles

Generators of test vectors from independent implementations. Their output is committed under `tests/data/differential/` and read by the `differential*.rs` tests of each crate. No code from these projects enters Lesslands (D3): only generated data. Provenance of every vector file: `tests/data/differential/SOURCES.md`.

| Generator | Produces | Oracle and version | Licence |
|---|---|---|---|
| `gophertunnel/` (Go module) | `packets/`: gophertunnel-encoded bodies of every v0 packet for random field values, plus the values and packet headers. `nbt/`: network little-endian varint NBT documents and mutations with gophertunnel's verdict. `chunks/`: Dragonfly sub-chunk and LevelChunk payloads for random paletted contents, and a digest of its block registry. `vanilla/`: the `VoxelShapes` and `BiomeDefinitionList` bodies Dragonfly sends, and the items, data-driven blocks and actor identifiers of `data/` as gophertunnel decodes them (canonical NBT); `vanilla/smelting.json` (`crafting.go`): Dragonfly's foods (points, saturation, always edible, eat time), fuels (burn ticks, residue) and smelting results with their experience. `packets/` also holds the `CraftingData` and `ContainerSetData` bodies, and the `BlockEvent` and `BlockActorData` bodies (`containers.go`; the NBT of `BlockActorData` is cut from the same encoded body, since gophertunnel writes map keys in random order). Also writes `data/biome_definitions.nbt` from Dragonfly's biome registry | gophertunnel v1.64.1 (protocol 2259, 1.26.70); Dragonfly v0.11.7-0.20261213220219-a17770d8eb50 | MIT |
| `bedsim/` (Go module) | `movement/`: per-tick inputs, position, velocity and on-ground for scripted and seeded random traces (walk, sprint, jump, sneak at an edge, step-up, fall, swimming, flowing and falling water, lava, ladders and vines), with the world they run in | bedsim commit 9c12b344afde (pulls Dragonfly 3e3556bddb5f and gophertunnel 1706d533aa80); observed against BDS up to 1.26.52 | MIT |
| `login_vectors.py` | `login/`: connection requests (OIDC RS256 token, ES384 client data, JWKS, fixed time) with the verdict expected from RFC 7515/7519 and the protocol notes | Python 3.14.10, `cryptography` 51.0.1 | Apache-2.0 OR BSD-3-Clause |
| `zlib_vectors.py` | `deflate/`: raw deflate streams (wbits=-15) at several levels and strategies, malformed and mutated streams with zlib's verdict | Python 3.14.10, zlib 1.3.1.zlib-ng | Zlib |
| `deepslate/` (Node project) | world generation vectors, see below: `rng`, `noise`, `climate`, `router`, `biomes`, `height`; `compare.mjs` checks deepslate against cubiomes | deepslate 0.24.0 (npm, Java 1.21 format) and 0.27.3 (npm, Java 26.3 format), both pinned | MIT; dependencies gl-matrix MIT, md5 BSD-3-Clause, pako MIT AND Zlib, charenc and crypt BSD-3-Clause, is-buffer MIT |
| `cubiomes/` (C) | `build.sh` fetches and builds cubiomes; `dump.c` writes biome ids per quart, climate noise, RNG and noise samples as JSON | cubiomes commit e61f90580cbdd883214a8054670dacae655e59c0 (2024-11-10, up to Java 1.21 "WD") | MIT |
| `bds-golden/` (Go module, Node script) | Bedrock terrain and biome summaries from a locally run BDS, and `compare.mjs` against deepslate or another BDS run, see below | BDS 1.26.70.3 (never redistributed); reads LevelDB with df-mc/goleveldb v1.1.9, NBT with gophertunnel v1.64.1, biome ids from Dragonfly v0.11.7-0.20261213220219-a17770d8eb50 | tool: AGPL-3.0-or-later; libraries BSD-3-Clause and MIT |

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

Dev-only, nothing here is compiled into the server. Full outputs go to `tools/oracles/deepslate/out/`, `tools/oracles/cubiomes/out/` and `tools/oracles/bds-golden/out/` (git-ignored); samples under 200 KB per oracle are committed in `tests/data/worldgen/` (provenance: `tests/data/worldgen/SOURCES.md`). Every JSON file carries a `meta` block with the oracle, its version, its licence and the data used.

### deepslate

```sh
cd tools/oracles/deepslate
npm ci --ignore-scripts
node generate.mjs --out out/synthetic
node generate.mjs --out ../../../tests/data/worldgen/deepslate-synthetic --sample
node compare.mjs --report out/agreement.json
```

`npm ci --ignore-scripts` installs the exact tree of `package-lock.json` and runs no install script. Node 22 or later (tested with 26.15). Two deepslate versions are pinned in `package.json`: 0.24.0 under the alias `deepslate-0.24` (Java 1.21 format: the synthetic pack and the 1.21.11 data) and 0.27.3 as `deepslate` (Java 26.3 format; MIT, published 2026-11-16, npm integrity `sha512-t2EhHT81xEDVG5qLAOvayU7A8HQCfdjmHyEE0TNRnCv3OH+EA4qSQ9Qs2kTETebZRp9jyv0/R+Vf5hOvxdr1eg==`, same dependencies). `DEEPSLATE=0.24` (default) or `DEEPSLATE=0.27` picks the one `router`, `biomes` and `height` use; `rng`, `noise`, `climate` and `compare.mjs` always use 0.24.0, whose vectors are committed.

- `rng.json`: xoroshiro128++ for 8 seeds (including 0, -1 and the i64 limits): upgraded state, `nextLong`/`nextInt`/`nextFloat`/`nextDouble`, `fork`, `forkPositional`, `fromHashOf(name)` with the MD5 digest from `node:crypto`. Legacy section: `java.util.Random` values from the Java SE specification (reimplemented in `lib/random.mjs`) with a per-method verdict on deepslate.
- `noise.json`: ImprovedNoise, PerlinNoise and NormalNoise for explicit xoroshiro states and for seed-derived named noises, and BlendedNoise (`old_blended_noise`). Octave parameters are test values chosen for coverage, not game data.
- `climate.json`: the six climate noises of the 1.18+ overworld seeded from the world seed by name (`minecraft:temperature`...). Their first octaves and amplitudes come from cubiomes `biomenoise.c` (MIT), not from Mojang files.
- `terrain.json` (`--sections terrain`, `DEEPSLATE=0.27` and a 26.3 pack only, not in the default list): the five aquifer functions of the noise settings (`barrier`, `fluid_level_floodedness`, `fluid_level_spread`, `lava`, `exclusion`) and the four ore vein functions (`copper_density`, `iron_density`, `richness`, `gap`) at block points with y in -64..64, plus 48 points where each vein density is positive (searched among 40,000 candidates for the first seed); `surface_level` = `aquifers.surface_level` (`find_top_surface`) at quart-aligned columns. Read by `crates/worldgen/tests/vectors_terrain.rs`.
- `router.json`, `biomes.json`, `height.json`: noise router fields at block points, biome per quart (levels and surface) and the top solid block per column (highest y with `final_density > 0`, no aquifer, carver, surface rule or feature). They need a data pack and a biome list, see below; by default they run on the synthetic pack.

Chunk positions: `--grid N --step S` (N x N chunks, S chunks apart, centred on the origin; default 20 and 16 = the 400 chunks of the W0 probe) or `--chunk-list FILE` (JSON array of `[cx, cz]`). Seeds: `--seeds`. `--height-stride 1` gives every column (slow with a real pack). `--help` lists the rest. Output is deterministic and independent of chunk order.

What deepslate needs and Lesslands does not ship. deepslate contains no game data. For the overworld it needs: `worldgen/noise/*.json` (noise parameters), `worldgen/density_function/**/*.json` (the router graph: continents, erosion, ridges, depth, factor, jaggedness, sloped cheese, caves, veins), `worldgen/noise_settings/overworld.json`, and an explicit multi-noise biome parameter list `{"biomes": [{"biome", "parameters": {temperature, humidity, continentalness, erosion, depth, weirdness, offset}}]}` (Mojang builds this list in code; the server data generator exports it as `reports/biome_parameters/minecraft/overworld.json`, verified with 1.21.11 and 26.3). All of these are Mojang files: none was downloaded. A developer who owns the game can unpack them and point the tool at them, never committing them:

```sh
node generate.mjs --out out/vanilla --pack /path/to/pack-root --biome-list /path/to/biomes.json --noise-settings minecraft:overworld --sections router,biomes,height
```

`--pack` is the directory that holds `data/<namespace>/worldgen/`. Without game data the harness runs on `fixtures/synthetic-pack/` (namespace `lesslands_test`, written for Lesslands, 67 synthetic biomes): its density graph uses every function type of the 1.21 format (splines, `weird_scaled_sampler`, `old_blended_noise`, `range_choice`, `interpolated`, the cache wrappers, `y_clamped_gradient`, `shifted_noise`...) with invented numbers, so it exercises a Rust evaluator but says nothing about vanilla terrain.

Version: deepslate 0.24.0 (2025-07-06) reads the Java 1.21.x data format (router with `initial_density_without_jaggedness`; `preliminary_surface_level` arrives in 0.25.0, 2026-01-02). deepslate 0.27.3 reads the 26.3 format: fBm noise definitions (`base_amplitude`, `base_octave`, `octave_count`, `amplitude_modifiers`), `cache`, `interpolated` with its own cell sizes, `gradient`, `lerp`, `interval_select`, `sub`, `div`, `negate`, a router of 8 fields with aquifers and veins moved to the noise settings. It evaluates in float64 like 0.24, except splines and the two `floatLerp`s (the `lerp` function and the end of `old_blended_noise`); Java 26.3 evaluates in single precision, so 0.27.3 is an oracle for the f64 mode of Lesslands, and the f32 mode is checked against it within a bound (`docs/WORLDGEN.md`). It reads `preliminary_surface_level`, which 26.3 renamed `chunk_surface_level` (a `find_top_surface`): that field is not compared. The package does not name a Minecraft version; this is inferred from its fields.

Java 26.3 vectors (the committed sample in `tests/data/worldgen/deepslate-26.3/`, about 95 KB, and the full run):

```sh
J=~/.cache/lesslands/java-data/26.3/gen
DEEPSLATE=0.27 node generate.mjs --out ../../../tests/data/worldgen/deepslate-26.3 --sample --grid 6 --step 37 --qy 15,-8,40 --router-points 24 \
  --pack $J --noise-settings minecraft:overworld --biome-list $J/reports/biome_parameters/minecraft/overworld.json --sections router,biomes,height
DEEPSLATE=0.27 node generate.mjs --out out/vanilla-26.3 --pack $J --noise-settings minecraft:overworld \
  --biome-list $J/reports/biome_parameters/minecraft/overworld.json --sections router,biomes,height
LESSLANDS_DEEPSLATE_26_3=$PWD/out/vanilla-26.3 cargo test --release -p lesslands-worldgen --test vectors_vanilla
```

The full run takes about 2 minutes 15 seconds (biomes and heights about 65 s each). With 0.27.3, the 26.3 heights equal the 1.21.11 heights of 0.24.0 in all 19,200 columns; 332 of 57,600 biome quarts change, from the new biome list.

Known deepslate deviations (found while writing the vectors; the first is confirmed against the Java specification and cubiomes, the others come from its output and its published code):

- `LegacyRandom.nextDouble` does not follow `java.util.Random` (`next(30)` scaled by 2^-30 instead of `next(26)`, `next(27)`): its legacy values are wrong from the 8th digit. Every other legacy method matches the specification and cubiomes. Anything built on it (SimplexNoise offsets, legacy noises) is suspect.
- `PositionalRandom.at(x, y, z)` does not wrap the position seed to 64 bits (`lo` exceeds 2^64 for most positions) and multiplies in float64. The vectors keep a few examples under `at_defect` and no expected values. Aquifers and ore veins use it, so deepslate is not an oracle for them.
- Climate parameters are searched unquantized in float64; the game quantizes targets to 1/10000.
- Cubic splines are evaluated in float32 (`Math.fround`), the rest in float64; `interpolated` is deepslate's own cell interpolation, pointwise, not a full NoiseChunk.
- The climate search keeps the last leaf found for the whole run (`RTree.last_leaf`), so where parameter boxes overlap (the 26.3 cave biomes) the answer depends on the previous queries. The Rust test replays deepslate's query order to compare exactly.

### cubiomes

```sh
tools/oracles/cubiomes/build.sh
tools/oracles/cubiomes/vectors.sh tools/oracles/cubiomes/out
tools/oracles/cubiomes/build/cubiomes-dump biomes --seed 12345 --grid 20 --step 16 --qy 15,-8,40 --surface
```

`build.sh` clones `github.com/Cubitect/cubiomes` into `tools/oracles/cubiomes/build/` (git-ignored; override with `CUBIOMES_BUILD_DIR`), checks out the pinned commit and builds `libcubiomes.a` and `cubiomes-dump` with plain `-O2`/`-O3 -fwrapv` (no `-ffast-math`, no `-march=native`). `vectors.sh OUT [GRID STEP QY MC SEEDS]` writes one `biomes_<seed>.json` per seed (default: the same 3 seeds, 400 chunks and levels as deepslate). `cubiomes-dump` modes: `biomes` (per chunk, 4x4 quarts per level; `--surface` adds the biome at the surface height that cubiomes estimates from the climate, which is an approximation), `points` (biome at explicit `qx:qy:qz` quarts; `--scale 1` takes block coordinates and applies cubiomes' voronoi zoom), `climate` (raw climate noises and quantized climate at points), `rng`, `noise`. Versions: `--mc "1.21 WD"` (default, newest tables), `1.21.3`, `1.21.1`, `1.20`... Cubiomes stops at 1.21 "WD"; it has no real heights.

### Agreement (deepslate 0.24.0 vs cubiomes e61f905, 14/12/2026)

`node compare.mjs` runs the checks that need no game data; the numbers are in `tests/data/worldgen/oracle_agreement.json`.

- xoroshiro128++ (seed upgrade, nextLong, nextInt, nextFloat, nextDouble): 100%, bit-exact.
- `java.util.Random`: the specification and cubiomes agree 100%; deepslate agrees except `nextDouble` (0%).
- Perlin, octave and double Perlin noise from explicit states: 100% within 2.3e-16.
- The six named climate noises (MD5 name hashing, seed expansion, octave parameters), 3 seeds x 200 points: 100% within 2.3e-16.
- Biome ids, 3 seeds x 400 chunks at surface level quarts: not measurable here, it needs the data above. `node compare.mjs --biomes out/vanilla/biomes.json` does it once a vanilla `biomes.json` exists (it queries cubiomes at the very quarts deepslate used and lists the most frequent disagreements); `--selftest` checks that code on cubiomes data with a known 10% perturbation.
- Measured on 14/12/2026 with the Java 1.21.11 worldgen data and biome parameter list exported locally by the official server.jar data generator (`java -DbundlerMainClass=net.minecraft.data.Main -jar server.jar --server --reports`, kept outside the repository): 76,748 of 76,800 quarts agree (99.93 %). 32 of the 52 disagreements are `pale_garden` (deepslate) vs `dark_forest` (cubiomes): cubiomes "1.21 WD" predates the pale garden.

Both oracles are derived from Mojang's game by other people (the research note's section 2.3): treat their agreement as evidence about the algorithm, not about Bedrock.

### bds-golden: Bedrock against Java (W0 probe)

```sh
J=~/.cache/lesslands/java-data
(cd tools/oracles/deepslate && node generate.mjs --out out/vanilla-1.21.11 --sections biomes,height --noise-settings minecraft:overworld \
  --pack $J/1.21.11/gen --biome-list $J/1.21.11/gen/reports/biome_parameters/minecraft/overworld.json)
(cd tools/oracles/deepslate && node generate.mjs --out out/router-1.21.11-list-26.3 --sections biomes --noise-settings minecraft:overworld \
  --pack $J/1.21.11/gen --biome-list $J/26.3/gen/reports/biome_parameters/minecraft/overworld.json)
cd tools/oracles/bds-golden
go run . -out out/run1 -runs
go run . -out out/run2 -runs -seeds 12345 -sample ../../../tests/data/worldgen/bds-1.26.70
R=../../../tests/data/worldgen/bds-1.26.70
node compare.mjs --bds out/run1 --deepslate ../deepslate/out/vanilla-1.21.11 --label "..." --report $R/report-1.21.11.json
node compare.mjs --bds out/run1 --deepslate ../deepslate/out/router-1.21.11-list-26.3 --label "..." --report $R/report-list-26.3.json
node compare.mjs --bds out/run2 --bds-b out/run1 --label "..." --report $R/report-self.json
```

`compare.mjs` (plain Node, no dependency) matches chunks by seed and position and reports biome agreement per level, at the surface (each side at its own height, and BDS at deepslate's height when `-runs` was used), the most frequent confusions, and the height difference (BDS minus reference) as percentiles, a histogram and subsets: dry, under water, dry with the same surface biome, outside frozen oceans; differences over 8 blocks are listed by BDS top block. Rules (research note on world generation, section 9): the BDS files are run, never read as a source of facts; only the worlds it writes are read; no BDS file, world or Mojang file is committed.

What the tool does, per seed (`-seeds`, default the 3 deepslate seeds; `-grid 20 -step 16`, the same 400 chunks; `-chunk-list` also works):

1. Copies the pristine BDS (`-bds`, default `~/.cache/lesslands/bds-1.26.70.3/server/`) into a fresh directory under `-work` and edits only the copy's `server.properties`: ports `-port`/`-portv6` (default 19150/19151; 19132 and 19133 are refused, the live test server uses them, and the tool checks the ports are free), `level-seed`, `level-name=probe_<seed>`, default world type, `online-mode=true`, LAN visibility off, `persistent-ticking-area-max-count` raised to the batch size.
2. Starts `bedrock_server` with its console on a pipe (and a parent-death signal), sets `randomtickspeed 0`, `domobspawning false`, `doweathercycle false`, `dofiretick false`, clear weather, so the chunks change as little as possible after generation.
3. Per batch of 50 chunks (`-batch`): one single-chunk ticking area per chunk; `testforblock x 100 z air` is polled until every chunk answers with a block (an unloaded chunk answers "Cannot test for block outside of the world"); then `setblock` bedrock and air again at y = 319 of each chunk; `save hold`, `save query` until "Data saved", `save resume`; `tickingarea remove_all`.
4. `stop`, then reads `worlds/probe_<seed>` (level.dat must hold the seed) and writes `bds_<seed>.json`; the scratch copy is deleted unless `-keep`. `-world DIR -seeds S` summarizes an existing world without running BDS.

Found while writing it (BDS 1.26.70.3, Linux):

- BDS does not save a chunk that nothing modified: without the setblock pair, fewer than half of the loaded probe chunks reached the database, even 30 s after loading. With it, all 1200 were saved with `FinalizedState` 2.
- 400 ticking areas at once stall: after 5 minutes the chunks tested were still not loaded. 10 at a time loads in under 10 s, 50 in about 30 s. Raising `persistent-ticking-area-max-count` is accepted.
- `testforblock` and `setblock` work from the console with `allow-cheats=false`.

Summary format (`meta` in each file repeats it): per chunk, for the columns at `-height-stride 4` (the deepslate layout): `height` = highest y whose layer-0 block is a natural terrain material (stone and its variants, deepslate, tuff, calcite, dirt variants, grass, podzol, mycelium, mud, clay, sand, sandstone, gravel, snow block, powder snow, packed ice, terracotta, ores...), skipping air, liquids, ice, plants, logs, leaves and snow layers; `top` = that block; `cover` = the highest non-air block; `wet` = water, lava or ice above the terrain top. That is the closest observable to deepslate's `final_density > 0` (no aquifer, carver, surface rule or feature), but BDS output includes all of them, so: surface rules change the material, not the height; features above the terrain (trees, plants) are skipped; features made of terrain material (icebergs, boulders of stone) and carvers that open the surface show up as outliers. Biomes: the stored biome at the quart's corner block `(4 qx, 4 qy, 4 qz)` for the levels `-qy` (default 15, -8, 40) and at the surface (quart y = BDS height >> 2), names mapped from Bedrock ids with Dragonfly's biome registry (`biome_ids.json`: id from `EncodeBiome`, Java name from the Go type name in snake case, except End, JungleEdge and WoodedBadlandsPlateau, renamed the_end, sparse_jungle and wooded_badlands as in Java 1.18). `-runs` adds the biome at every quart y of each quart column (run-length encoded) so `compare.mjs` can also read BDS at deepslate's surface height. `-bands` adds, per chunk, the block counts of each 16-block section (layer 0, all 256 columns; air, water and lava below the column's terrain height are named with an `@under` suffix: cave air and cave fluids) and `floor`, the bedrock count per y from -64 to -57. `-sample DIR` writes a copy without `runs`, `cover`, `bands` and `floor`. `-biome-offset dx,dy,dz` reads another block of the quart instead of the corner.

### Full 26.3 comparison (15/12/2026)

Same 1200 chunks (BDS run again, `out/run1`), against deepslate 0.27.3 on the Java 26.3 data, and against Lesslands itself (`crates/worldgen/examples/vanilla_vectors.rs` writes the generator's heights and biomes in the deepslate format):

```sh
(cd tools/oracles/deepslate && DEEPSLATE=0.27 node generate.mjs --out out/vanilla-26.3 --pack $J/26.3/gen --noise-settings minecraft:overworld \
  --biome-list $J/26.3/gen/reports/biome_parameters/minecraft/overworld.json --sections router,biomes,height)
cargo run --release -p lesslands-worldgen --example vanilla_vectors -- --out tools/oracles/deepslate/out/lesslands-single --precision single
cd tools/oracles/bds-golden
node compare.mjs --bds out/run1 --deepslate ../deepslate/out/vanilla-26.3 --label "..." --report $R/report-26.3.json
node compare.mjs --bds out/run1 --deepslate ../deepslate/out/lesslands-single --label "..." --report $R/report-lesslands-26.3.json
```

| BDS 1.26.70.3 against | deepslate 0.27.3, 26.3 data | Lesslands `VanillaGenerator` (Single; Double gives the same) |
|---|---|---|
| biomes, 3 levels | 95.50 % (qy 15: 95.69 %, qy 40: 96.47 %, qy -8: 94.33 %) | 95.51 % (95.69 %, 96.50 %, 94.34 %) |
| biomes, surface (own heights) | 96.26 % | 96.27 % |
| heights, exact | 96.21 % (dry 95.79 %, under water 96.67 %) | 96.21 % (same) |
| heights, within ±1 / ±4 / ±8 | 97.21 % / 98.02 % / 98.44 % | same |
| heights outside frozen oceans, exact / within ±4 | 97.31 % / 99.09 % | same |

The full 26.3 router changes no height against the 1.21.11 router, so the height residue of the W0 probe stays: it is not the router version. The remaining biome confusions are `ice_caves` (Bedrock only) and borders (`plains`/`river`, `forest`/`river`, `deep_lukewarm_ocean`/`lukewarm_ocean`). Single and double precision agree on every sampled height, so BDS cannot tell them apart here; the generator follows 26.3 (single).

### W2 terrain against BDS (15/12/2026)

```sh
J=~/.cache/lesslands/java-data
(cd tools/oracles/deepslate && DEEPSLATE=0.27 node generate.mjs --out out/terrain-26.3 --pack $J/26.3/gen --noise-settings minecraft:overworld \
  --sections terrain --router-points 96 --seeds 12345,-4172144997902289642)
cd tools/oracles/bds-golden
go run . -out out/w2 -runs -bands -keep -work out/work -port 19230 -portv6 19231
go run . -seeds 6 -chunk-list badlands.json -out out/badlands -runs -bands -port 19230 -portv6 19231
cargo run --release -p lesslands-worldgen --example terrain_summary -- --out out/l-w2
cargo run --release -p lesslands-worldgen --example terrain_summary -- --out out/l-before --stage before
R=../../../tests/data/worldgen/bds-1.26.70
node stats.mjs --bds out/w2 --lesslands out/l-before --label "..." --min-columns 10 --report $R/report-w2-before.json
node stats.mjs --bds out/w2 --lesslands out/l-w2 --label "..." --min-columns 10 --report $R/report-w2.json
```

`badlands.json` holds the 256 chunks 82..97 × 38..53 (seed 6 has badlands and eroded badlands there; the default grid of the three seeds has 32 badlands columns). `examples/terrain_summary.rs` writes the generator's terrain in the bds-golden format (same `height`, `top`, `cover`, `wet`, `surface`, `bands`, `floor` definitions, Bedrock names); `--stage before` reproduces the generator before W2 (stone, water below sea level, one bedrock layer), `noise`, `surface` and `carvers` stop after that stage. `stats.mjs` (plain Node) pairs the columns and reports height agreement, top block agreement, the top block distribution per BDS surface biome (overlap = sum of the smaller shares), the open blocks below the terrain (air, water, lava) and the composition per 16-block section, and the bedrock floor per y. BDS output includes features, Lesslands' does not yet: ore and stone blobs, disks, trees and snow layers count against the agreement.

| 3 seeds × 400 chunks | before W2 | W2 |
|---|---|---|
| heights exact / within 1 | 96.20 % / 97.20 % | 96.49 % / 97.91 % |
| top block equal | 3.53 % | 86.75 % (88.21 % where heights are equal) |
| top block distribution overlap per biome | 3.5 % | 90.5 % |
| air below the terrain (BDS 2,235,583) | 58,894 | 2,198,913 |
| water below the terrain (BDS 654,008) | 2,399,570 | 669,218 |
| lava below the terrain (BDS 41,753) | 0 | 35,653 |
| bedrock at y -63, -62, -61, -60 (BDS 1, 0.751, 0.5, 0.25) | 0, 0, 0, 0 | 1, 0.751, 0.501, 0.251 |

Badlands probe (seed 6, 256 chunks): heights exact 92.50 % before, 93.99 % with W2 (eroded badlands 96.7 %); top block equal 0.85 % → 71.83 %, distribution overlap 0.9 % → 93.3 % (badlands 95 %, eroded badlands 92 %; the band colours are random in both, so the same column rarely has the same colour). Per-biome tables and the Bedrock cases: `report-w2*.json` and `docs/WORLDGEN.md`, section Terrain.

### Decoration statistics (15/12/2026)

`-features` also writes `features_<seed>.json`: ore blocks per band of 16 y, logs, leaves and selected plants, log blocks standing on terrain ("trunks") per chunk biome, the highest non-air and the highest terrain block of every column, and the distinct states of leaves. `crates/worldgen/examples/feature_stats.rs` computes the same numbers for Lesslands on the same chunks and prints them side by side:

```sh
(cd tools/oracles/bds-golden && go run . -out out/lot32 -seeds 12345 -features -port 19160 -portv6 19161)
cargo run --release -p lesslands-worldgen --example feature_stats -- --seed 12345 --bds tools/oracles/bds-golden/out/lot32/features_12345.json
```

400 chunks load in 258 s. Results: `docs/WORLDGEN.md`, Decoration.

### Probe result (14/12/2026)

3 seeds x 400 chunks = 1200 chunks, 57,600 quarts on 3 levels, 19,200 surface quarts, 19,200 columns. BDS 1.26.70.3 against deepslate 0.24.0 with the Java 1.21.11 data (`tests/data/worldgen/bds-1.26.70/report-1.21.11.json`):

| | agreement |
|---|---|
| biomes, 3 levels | 94.99 % (qy 15: 95.60 %, qy 40: 96.41 %, qy -8: 92.96 %) |
| biomes, surface | 96.18 % |
| biomes with the 26.3 parameter list on the 1.21.11 router (hybrid, see below) | 95.50 % (qy -8: 94.33 %), surface 96.26 % |
| heights, exact | 96.21 % (dry 95.79 %, under water 96.67 %) |
| heights, within ±1 / ±4 / ±8 | 97.21 % / 98.02 % / 98.44 % |
| heights outside frozen oceans, exact / within ±4 | 97.31 % / 99.09 % |

Height difference (BDS - deepslate) over the 19,200 columns: 0: 18,472; +1..+8: 164; -1..-8: 265; +9..+32: 190; beyond +32: 44; -9..-32: 58; beyond -32: 7. The large positive differences are icebergs (packed ice and snow blocks: 199 of the 234 columns more than 8 blocks too high); most large negative ones are under water or ice (57 of 65), likely carvers.

Biome disagreements: Bedrock-only or newer biomes (`ice_caves`, 319 quarts, 304 of them at qy -8, mostly under frozen and cold oceans; `sulfur_caves` and `dappled_forest`, which Java adds in 26.3), and borders: `plains`/`river`, `forest`/`river`, `deep_lukewarm_ocean`/`lukewarm_ocean`. At the surface levels, 78 % of the disagreeing quarts hold a biome that deepslate puts in a neighbouring quart.

BDS against itself (seed 12345 generated five times; `report-self.json` holds the second run against the first): biomes and heights identical in every run; the only difference is the highest block of one column (vine against jungle leaves) in two runs. BDS generation is deterministic for these summaries.

Reading of the numbers:

- Terrain shape: Bedrock 1.26.70 follows the Java 1.21 density router. 97.3 % of the columns are exact away from frozen oceans and 99.1 % within 4 blocks; the large differences are features and carvers deepslate does not model. The small residue (about 2 % of columns off by 1 to 8 blocks) is not explained yet: features, Bedrock surface builders or float precision. Terrain parity looks reachable with a Java-equivalent router; bit-exactness still has to be shown column by column (W5).
- Biomes: same climate and largely the same table, but Bedrock stores biomes per block, not per quart: in a BDS chunk only 88 to 90 % of the 4x4x4 quarts hold one biome, within 1.5 points whatever the alignment of the 4x4x4 grid (0 to 3 blocks of offset), and 96 % of the 2x2x2 cells. Reading the quart's corner block matches deepslate best (on 16 chunks: 94.5 %; other offsets in the quart 89 to 94 %); Java's voronoi zoom, computed by cubiomes at block scale, matches BDS 1 to 3 points worse than cubiomes per quart, so Bedrock does not use it. How Bedrock picks the biome of each block is not known; it is the main gap to biome parity, and Bedrock-only biomes (`ice_caves`) need their own rule.
- The 26.3 data matters for biomes: the 26.3 list turns 92 `plains` boxes into `dappled_forest` and adds one `sulfur_caves` box; with it, the `sulfur_caves` and `dappled_forest` disagreements disappear (94.99 % to 95.50 %; 96.03 % if the Bedrock-only `ice_caves` quarts are left out). deepslate 0.24 cannot read the 26.3 density functions, so the hybrid keeps the 1.21.11 router; a full 26.3 comparison needs deepslate 0.27.x.

Time per seed: about 1 s to copy and boot, 250 s to generate 400 chunks in batches of 50 (24 hardware threads), under a second to stop and summarize: about 4 min 15 s per seed, 12 min 40 s for the probe. BDS used up to 7 GB of memory with 400 areas queued, about 1.6 GB with batches of 50.
