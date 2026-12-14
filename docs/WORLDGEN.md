# World generation engine

The deterministic base of terrain generation (D36, phase W1): random sources, noises and density functions in `crates/worldgen`, the Java 26.3 overworld definitions written as Rust on top of them (D39), the multi-noise biome search and a first `VanillaGenerator`. Phase W2 adds the terrain blocks: aquifers, ore veins, the surface rules, the deepslate and bedrock layers, carvers, and the cases where BDS differs from Java (section Terrain).

## Layout

- `rng`: xoroshiro128++ with the Java seed upgrade, `fork`, `fork_positional`, `at` and `from_hash_of` (MD5 of the name, RFC 1321, written in safe Rust); `java.util.Random` from the Java SE API specification. All integer arithmetic wraps.
- `math`: lerps, clamped lerp and map, smoothstep, Java `Math.min`/`max` (NaN and signed zero), saturating floors, the 2^25 coordinate wrap, exact powers of two. No transcendental function: `clippy.toml` bans them in the crate because their results differ across platforms.
- `noise`: improved (Perlin) noise, octave noise (positional and legacy construction), normal (double) noise, `old_blended_noise`; for the 26.3 format, `FbmNoise` (`base_amplitude`, `base_octave`, `octave_count`, `amplitude_modifiers`, `normalize` enabled, disabled or legacy) and `LayeredBlendedNoise` (the 26.3 `old_blended_noise`). Parameters are validated: 1 to 64 octaves, first octave in -256..=256, finite amplitudes.
- `climate`: the R-tree of multi-noise parameter points (a port of deepslate's `Climate.RTree`, MIT), generic over quantized `i64` points (the game: `(long)(value × 10000f)` in float) and unquantized `f64` points (deepslate), with the warm start of the last leaf.
- `vanilla`: the overworld as typed Rust, read from the Java 26.3 data generator output (each module carries `SOURCE`, `JAVA_VERSION` is 26.3): `noises` (the 27 noises the router uses), `router` (22 named density functions in dependency order and the `ROUTER` outputs), `settings` (min y -64, height 384, sea level 63, cells 4 × 8), `biomes` (the 7,594 parameter points as 3,795 surface rows at depth 0 and 1 plus 4 cave rows, 56 biomes with their Bedrock name and id from Dragonfly's registry). `dsl` holds the constructors the definitions are written with and lowers them to a `Graph`. The files were written by a script that reads the locally exported data; neither the data nor the script is in the repository.
- `vanilla::VanillaGenerator` (behind the lot 19 `Generator` trait): biomes come from the climate at every quart (4 × 96 × 4 per chunk, warm start reset per chunk, quarts visited in a fixed order) and fill the 4 × 4 × 4 blocks of the quart; blocks come from `terrain` (below). Every block the generator writes is resolved to a Bedrock state when the generator is built (`terrain::Palette`); a missing one is `VanillaError::MissingBlock`. `terrain(pos, stage)` returns the terrain blocks and the carve mask before packing (for the feature stage and the tools). No feature yet. `spawn` is the first chunk centre whose top solid block (`final_density`) is at or above sea level, ring by ring from chunk 0,0 up to 32 chunks away, else 0, 64, 0.
- `terrain`: the blocks of a chunk from `final_density` and the biomes, in four stages (`Stage`): noise (aquifer), Bedrock extensions, surface rules, carvers. `vanilla::aquifer`, `vanilla::surface_rules`, `vanilla::surface_noises` and `vanilla::carvers` are written from the 26.3 data like the router (noise settings `aquifers`, material rule `minecraft:overworld`, its density functions and noises, the three configured carvers); `vanilla::surface_bedrock` holds the Bedrock patches.
- `density`: the 1.21 density function vocabulary (`end_islands` left out) and the 26.3 additions (`sub`, `div`, `negate`, `lerp`, `gradient` on any axis with `clamp_to_edge`, `repeat` and `mirrored_repeat`, `interval_select`, `interpolated` with its own cell sizes) as a `Graph` of nodes that only refer to earlier nodes. `Program::compile` turns a graph and its outputs into passes of flat instruction tapes with registers allocated by liveness; `Instance` seeds the noises; `Evaluator` runs a `Grid` in batches of 128 lanes with buffers kept between calls, so a chunk allocates nothing once warm.

Caching markers become passes over derived grids: `interpolated` evaluates its argument on the cell corners and interpolates (one corner pass per cell size); `flat_cache` on the quart corners at y = 0; `cache_2d` once per column at y = 0. 26.3 has no explicit 2D cache, so the compiler hoists every maximal subgraph that does not depend on y (noises with `y_scale` 0, shifts, splines of such inputs, x and z gradients) into a per-column pass; the values are the same, the work drops by the column height. `cache_once`, `cache_all_in_cell` and `blend_density` are the identity; `blend_alpha` is 1, `blend_offset` and `beardifier` are 0 until blending and structures exist. A single point is a 1×1×1 grid and gives the same bits as the same point inside a batch.

Limits (hostile or careless definitions fail to compile, they never panic): 16,384 nodes, 1,024 noises, 4,096 splines of at most 64 points and depth 16, 64 outputs, 32 passes, 2,048 live registers per pass, cell sizes 1 to 64. Grids: |x|, |z| ≤ 2^25, |y| ≤ 2^16, step 1 to 4,096, at most 2^21 lanes.

## Precision

`Options::precision` chooses between two evaluations of the same graph:

- `Precision::Double`: f64 with Java 1.21 semantics. Cubic splines are single precision; `SplineRounding::Single` rounds the coordinate and constant values to f32 before use, as an all-f32 spline does (cubiomes); `SplineRounding::Deepslate` keeps them in f64 until they are combined, as deepslate 0.24.0 and 0.27.3 do, and exists to compare with their vectors. The two differ on 177 of the 2,310 synthetic router values, by at most 1.6e-6. The `lerp` function and the final lerp of the 26.3 `old_blended_noise` are f32 (`floatLerp`), as in deepslate 0.27.3.
- `Precision::Single`: Java 26.3 evaluates density functions and noises in single precision (W-D2, W0 probe). Constants, clamp bounds, `range_choice` and `interval_select` thresholds and gradient values are rounded to f32 at compile time, and the output of every instruction is rounded to f32, which is exact f32 arithmetic for add, sub, mul and div. Noises are computed in f64 and their result rounded; interpolation is done in f64 from f32 corners and rounded. How 26.3 rounds inside a noise is not known from allowed sources. Splines use `SplineRounding::Single`. The `min`/`max` shortcuts that skip an argument from its bounds are off in this mode.

The overworld generator uses `Precision::Single`; `Double` with `SplineRounding::Deepslate` reproduces deepslate 0.27.3 bit for bit. On the 26.3 vectors the two differ by at most 2.4e-7 (`final_density`) and give the same heights in all 19,200 sampled columns; against BDS the two give identical numbers (see Tests).

## Terrain (W2)

`Terrain::build` (`crates/worldgen/src/terrain/mod.rs`), per chunk:

1. Noise and aquifer (`terrain/aquifer.rs`, a port of deepslate 0.27.3's `Aquifer`, MIT): solid where `final_density > 0`; elsewhere the aquifer picks water, lava or air. Cells of 16 × 12 × 16 with a centre per cell (`minecraft:aquifer` positional random), the three nearest centres, barriers from `aquifer_barrier`, levels from `aquifer_fluid_level_floodedness` and `_spread` around the preliminary surface level (`find_top_surface`, evaluated once per chunk on the quarts the 13 surface samples reach), lava where the level is at most -10 and `aquifer_lava` exceeds 0.3, the global level (lava up to -54, water up to 62) above the exclusion region. The aquifer is evaluated where the density is not positive; its noises are read at points (a noise-only function is sampled directly, anything else through a one-point program).
2. Bedrock extensions (`terrain/extension.rs`), before the surface rules so they get their material: icebergs in frozen oceans (packed ice from `iceberg_surface`, `iceberg_pillar` and `iceberg_pillar_roof`) and hoodoos in eroded badlands (stone from the three `badlands_*` noises, banded by the surface rules). Shapes calibrated on BDS (below).
3. Surface rules (`terrain/surface.rs`): the rule tree is compiled to a flat arena; each column is walked top-down as deepslate 0.27.3 does (stone depth above and below, water height, next ceiling), only stone (the default block) is replaced. Surface depth `floor(surface × 2.75 + 3 + random × 0.25)`; `steep` compares the terrain heights two blocks apart north–south and east–west (difference of at least 4); `above_preliminary_surface` uses the chunk surface level interpolated from the four chunk corners. Ore veins evaluate their density and richness programs over y -60..49 only (the `range_choice` on y of the density functions), the gap noise at the blocks where a vein can place; ore randoms come from `minecraft:ore`. The 192 terracotta bands are drawn from `minecraft:clay_bands` and shifted by `clay_bands_offset` × 4 per column.
4. Carvers (`terrain/carver.rs`): the cave, cave_extra_underground and canyon carvers with the probabilities, heights and shape providers of the 26.3 data, every source chunk within 8 chunks; the carved blocks get the aquifer's substance at density 0 (a barrier is not carved), bedrock and fluids are kept, and a carved grass, mycelium or podzol top moves onto the dirt below. The carve mask records every carved block. The worm shape is Lesslands' own: a random walk of spheres (tunnels thick in the middle, flat floors from `floor_level`, one room in four, two branches half way), canyons as stretched ellipsoids with a per-y width profile. sin and cos come from a 65,536-entry table built with a Taylor series (no platform maths).

Bedrock differs from Java in places; each case below was measured on BDS 1.26.70.3 worlds (bds-golden summaries, never BDS files) and patched to match:

| Case | BDS observation | Lesslands |
|---|---|---|
| Bedrock floor | y -64 and -63 always bedrock, then 75 %, 50 %, 25 %, none from -59 (1,200 chunks) | `bedrock_floor` gradient from 1 to 5 blocks above the bottom (Java: 0 to 5); measured 1, 1, 0.751, 0.501, 0.251 |
| Frozen ocean floor | bare stone under water (stone 48 %, ores and stone blobs, gravel 5 %) | stone on the under-water floor of frozen and deep frozen oceans (`surface_bedrock.rs`) |
| Icebergs | packed ice tops on 30 % of frozen ocean columns, heights 0 to 27 above sea level, the same places as Java's iceberg noises | threshold 1.7, height e² × 1.1 - 2 capped by the roof noise; 31 % of the columns, histogram within a column or two per 4-block bin; 85 of 173 shared iceberg columns exact, 80 within 2 |
| Hoodoos | 94 of 781 eroded badlands columns rise above the noise terrain, up to 40 blocks | e² × 2.5 capped at 24 + roof × 50: 96 columns, same histogram; eroded badlands heights now 96.7 % exact (90.9 % before) |
| Carver volume | carvers add about 450 open blocks per chunk (BDS open space minus Lesslands' noise caves, 1,200 chunks) | tunnel and room radii × 0.5 (`RADIUS_SCALE`); open blocks below the terrain: air 2.20 M against 2.24 M, water 0.67 M against 0.65 M, lava 36 k against 42 k, and the same profile per 16-block band within 0.3 % of the volume |
| Ocean floors | carvers almost never breach a sea floor (deep ocean top: gravel 98 %, stone 2 %) | a block under a fluid that was not carved is not carved (column-local, so chunk seams stay continuous); deep ocean gravel 100 % |
| `ice_caves` | a Bedrock-only cave biome under cold surfaces (seed 12345: packed ice and calcite replace most stone and deepslate from y -59 to about 28; 1.5 % of the volume of y -48..0 is packed ice) | not done: the biome itself is missing from the biome source (lot 24 follow-up), so its material is not generated |

Not Bedrock differences, though they show in the statistics: shallow river and ocean floors (dirt then sand, gravel, clay patches in BDS: the `disk_*` features), granite, diorite, andesite, tuff and ore blobs, podzol under giant spruces and bamboo, packed ice of ice spikes and iceberg features, snow layers and ice on frozen water: all features (lot 32). Small biomes look different (grove powder snow 29 % against 9 %, frozen peaks packed ice 5 % against 26 %, windswept hills stone 6 % against 30 %) because Bedrock lays these surface noises out differently (the BDS patches do not follow the Java noise values at their positions), while the Java windows cover similar shares of the whole map (powder snow 10.7 %, packed ice 23.7 %, windswept stone 35 %); they are left as in Java.

deepslate 0.27.3 implements the aquifer and the surface system but not ore veins, `bandlands`, `steep`, `hole` or carvers. Its aquifer was ported with four corrections: positional randoms wrap at 64 bits (deepslate's `at` loses precision), the randomized level cell is x / 16, y / 40, z / 16 (deepslate divides z by 40), surface samples move x by the x offset (deepslate uses the z offset), and centres move y by `nextInt(9)` (deepslate 0.24 and the wiki; 0.27.3 uses 10). Its surface system reads `water` and `y_above` with the wrong key for `add_stone_depth`, walks one column only, and does not floor the surface depth; Lesslands follows the 26.3 data and the wiki there.

## Where the sources disagree

The vectors in `tests/data/worldgen` come from deepslate 0.24.0 and the Java SE specification (`tests/data/worldgen/SOURCES.md`). Lesslands follows the specification or cubiomes where deepslate is known to be wrong:

| Point | deepslate 0.24.0 | Lesslands |
|---|---|---|
| `PositionalRandom.at` | Position seed computed in float64 and not wrapped to 64 bits | Same formula with Java `int` and `long` overflow; agrees with deepslate on the low 48 bits where nothing overflows |
| `LegacyRandom.nextDouble` | Deviates from `java.util.Random` | `((next(26) << 27) + next(27)) × 2^-53`, as the specification |
| `XoroshiroRandom.consume` | `seedHi << 21` not masked to 64 bits | `consume(n)` is n calls to `next` |
| Legacy positional `fromHashOf` | MD5 of the name | Not implemented: the Java behaviour cannot be checked from allowed sources. Worlds with `legacy_random_source` are not supported yet |
| `NormalNoise` value factor | `(1/6) / (0.1 × (1 + 1/(span + 1)))` | Same; cubiomes uses a rounded constant that can differ by one ulp |
| `cache_2d` | Memoises the last (x, z) across calls, so a y-dependent argument depends on call order | Evaluated once per column at y = 0 |
| Interpolation order | x, then y, then z (`lazyLerp3`) | Same; the order Java uses is not known from allowed sources |
| `mul` | Skips the second argument when the first is 0 | Same (0 × NaN gives 0) |
| `range_choice` | Evaluates only the chosen branch | Evaluates both, then selects: same values, more work |
| `interval_select` | Evaluates only the chosen function | Evaluates all, then selects: same values |
| Multi-noise search | Unquantized f64 targets and points | Quantized like the game (`(long)(v × 10000f)` from float, as cubiomes); the f64 variant exists for the vectors. 29 of 76,800 quarts differ, all at range borders |
| Search warm start | Last leaf kept for the whole run, so ties depend on query history | Reset per chunk, quarts in a fixed order: a chunk's biomes depend only on the seed and its position. Ties only happen where parameter boxes overlap (the cave biomes) |
| R-tree sort keys | Float midpoints `(min + max) / 2` | Integer midpoints (truncated) in the quantized tree; only the tie order can change |

## Tests

Java 26.3 overworld (`crates/worldgen/tests/vectors_vanilla.rs`, `tests/data/worldgen/deepslate-26.3`, deepslate 0.27.3 on the locally exported 26.3 data; `LESSLANDS_DEEPSLATE_26_3=DIR` runs them on a full local output):

- Bit-exact in `Double`: the 7 router outputs (temperature, vegetation, continents, erosion, depth, ridges, final_density) at 89 points for 2 seeds (1,246 values; 2,709 values for 3 seeds in the full run), noise-only heights of 1,152 columns (19,200 in the full run: 3 seeds × 400 chunks), and biomes of 4,608 quarts (76,800 in the full run) with the f64 search in deepslate's query order.
- `Single` against the same vectors: largest difference 3.8e-8 on the climate fields, 1.5e-7 on depth, 2.4e-7 on final_density (bounds asserted: 1e-5 and 1e-3); every height equal.
- Quantized search against deepslate's unquantized one: 76,771 of 76,800 quarts agree (99.96 %; asserted ≥ 99.5 %).
- Against BDS 1.26.70.3 (`tools/oracles/README.md`, bds-golden), 1,200 chunks: the generator's own output (`examples/vanilla_vectors.rs`) agrees on 95.51 % of the biome quarts and 96.21 % of the heights exactly, the same as deepslate 0.27.3 on the 26.3 data (95.50 %, 96.21 %); `Single` and `Double` give the same numbers. Reported, not asserted.
- Bedrock ids: each of the 56 biomes has the name and id of `bds-1.26.70/biome_ids.json` and a definition in `data/biome_definitions.nbt`.
- Properties (`properties_vanilla.rs`): same seed, same chunk (any seed, any chunk within 30,000,000 blocks); a chunk generated from one thread equals the same chunk generated from several threads sharing a generator; `final_density` of a 2 × 2 chunk area evaluated at once equals the four chunks evaluated alone, bit for bit, in both precisions; bedrock floor, sea water and biomes in an ocean chunk; spawn above sea level. `nodes_26_3.rs`: the new nodes against hand-computed values.
- Fuzz target `worldgen_chunk`: arbitrary seed, chunk within 30,000,000 blocks and precision; generates the chunk from a reseeded template and checks the floor and biomes. Run of 15/12/2026 (address sanitizer, inputs up to 24 bytes): 2,778 chunks in 301 s, no failure, edge coverage 2,911 after 466 cases and flat at 2,915 from about 2,000. Each case costs a whole chunk, hence the low rate. Again with the W2 terrain, 15/12/2026, inputs up to 24 bytes from the start (`-len_control=0`): 1,416 chunks in 301 s, no failure; edge coverage 4,618 after 401 cases, 4,640 after 1,160, 4,644 at the end.

Terrain (W2):

- Bit-exact in `Double` against deepslate 0.27.3 (`vectors_terrain.rs`, `deepslate-26.3/terrain.json`): the five aquifer functions and the four ore vein functions at 224 points for 2 seeds (4,032 values, 96 of them inside a vein), and `find_top_surface` (the preliminary surface level) at 224 quart columns per seed. deepslate has no ore vein placement, carver, `bandlands`, `steep` or `hole`, and its aquifer and surface walk carry the bugs listed above, so whole chunks are not compared with it.
- Against BDS 1.26.70.3 (`tools/oracles/README.md`, W2 section; `bds-1.26.70/report-w2*.json`), 1,200 chunks: heights exact 96.49 % (96.20 % before W2), top block equal 86.75 % (3.53 %), top block distribution per surface biome 90.5 % overlap (3.5 %); open blocks below the terrain: air 2.20 M (BDS 2.24 M), water 0.67 M (0.65 M), lava 36 k (42 k); bedrock floor equal per y. Badlands probe (256 chunks): distribution overlap 93.3 %. Reported, not asserted.
- Properties (`properties_terrain.rs`): every block the generator can write resolves to its own Bedrock state; every state of a generated chunk (any seed, any chunk within 30,000,000 blocks) is one of them; terrain chunks are equal from a new generator, a reseeded one and a second call, and from one thread or several; bedrock on the two lowest layers and never from y -59 up, no deepslate from y 8 up, (almost) no stone below y 0, no lava from y -9 up. Carvers (`terrain/carver.rs`): a window that is not aligned on chunks carves exactly the blocks an aligned window carves where they overlap (4 seeds, every carver, every source within range), so seams stay continuous; providers stay in their ranges. `trig.rs`: the sine table against known values.

Engine (synthetic pack, deepslate 0.24.0):

- Bit-exact against deepslate: 376 xoroshiro values and 384 `java.util.Random` values, 20 improved, 640 octave and normal, 60 blended and 120 climate noise samples, the 15 fields of the synthetic router at 77 points for 2 seeds (2,310 values), and 288 column heights of `height.json`.
- Properties (D31): any seed and any position within 30,000,000 blocks gives finite, repeatable router values; batches equal points for random grids in both rounding modes; noise stays within its maximum; bounded draws stay in range. In-crate, random graphs decoded from bytes must compile or be refused, run twice to the same bits, and give the same bits in a batch and point by point.
- Fuzz target `worldgen_density`: the same graph decoder and checks as the property test. First run, 14/12/2026: 691,679 cases in 301 s, no failure, edge coverage flat at 2,288 from about 510,000 cases.

## Measurements

`cargo test --release -p lesslands-worldgen --test bench_density -- --ignored --nocapture`, one thread, Ryzen 9 9900X, synthetic pack, 16 × 384 × 16 blocks per chunk, single precision splines, 14/12/2026:

| Output | ns per block | ms per chunk |
|---|---|---|
| `final_density` (interpolated cells of 4 × 8 × 4) | 25 to 27 | 2.5 to 2.7 |
| `initial_density_without_jaggedness` (flat caches and splines at every block) | 15.5 to 16; 9.1 since columns are hoisted (15/12/2026) | 1.5 to 1.6; 0.9 |
| All 15 router fields at every block | 1,040 to 1,070 | 102 to 105 |

The last line is an upper bound: it samples the aquifer and vein noises at every block, which a chunk generator does on coarser grids. Known costs left: noise loops are per lane rather than per octave, splines are evaluated lane by lane, `range_choice` and `interval_select` compute every branch.

`cargo test --release -p lesslands-worldgen --test bench_vanilla -- --ignored --nocapture`, one thread, same machine, Java 26.3 overworld, 15/12/2026:

| Step | Double | Single |
|---|---|---|
| `final_density`, 16 × 384 × 16 blocks (caves included) | 7.7 to 7.8 ms | 7.9 to 8.8 ms |
| Biomes, 4 × 96 × 4 quarts (climate and search) | 0.7 ms | 0.7 to 0.8 ms |
| Whole chunk (blocks and biomes packed) | 8.8 to 9.3 ms | 9.2 to 9.3 ms |

Building the generator (graph, two programs, biome tree) takes 7 to 10 ms, `reseeded` 0.3 to 0.7 ms; the spawn search took 140 ms for seed 1.

With the W2 terrain (same benchmark, 15/12/2026, measured while other builds, fuzzers and a BDS ran on the machine, load average 10 to 17; `final_density` alone read 8.3 to 8.6 ms instead of 7.7 to 8.8, so the numbers below are high by up to a tenth):

| Step | Double | Single |
|---|---|---|
| Terrain to `Stage::Noise` (density, biomes, surface levels, aquifer) | 11.4 ms | 11.3 to 11.6 ms |
| Terrain to `Stage::Surface` (extensions, ore veins, surface rules) | 14.3 ms | 13.6 to 14.7 ms |
| Terrain to `Stage::Carvers` | 14.8 ms | 14.0 to 15.5 ms |
| Whole chunk (blocks and biomes packed) | 14.5 ms | 14.7 to 15.0 ms |

Split of the W2 work in `Single` (one run): preliminary surface levels 1.1 ms (`find_top_surface` on the 28 × 20 quart columns the aquifer can sample; neighbouring chunks recompute them), aquifer 0.8 ms, ore veins 1.5 ms (the vein density functions on 16 × 110 × 16 blocks; `range_choice` computes both branches, so the `ore_vein_a` and `ore_vein_b` noises run at every block of the window), surface rules 1.2 ms, carvers 0.4 to 0.8 ms. Building the generator takes 9.3 ms, `reseeded` 0.9 ms, the spawn search 150 ms.
