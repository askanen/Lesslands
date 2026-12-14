# World generation engine

The deterministic base of terrain generation (D36, phase W1): random sources, noises and density functions in `crates/worldgen`, the Java 26.3 overworld definitions written as Rust on top of them (D39), the multi-noise biome search and a first `VanillaGenerator`.

## Layout

- `rng`: xoroshiro128++ with the Java seed upgrade, `fork`, `fork_positional`, `at` and `from_hash_of` (MD5 of the name, RFC 1321, written in safe Rust); `java.util.Random` from the Java SE API specification. All integer arithmetic wraps.
- `math`: lerps, clamped lerp and map, smoothstep, Java `Math.min`/`max` (NaN and signed zero), saturating floors, the 2^25 coordinate wrap, exact powers of two. No transcendental function: `clippy.toml` bans them in the crate because their results differ across platforms.
- `noise`: improved (Perlin) noise, octave noise (positional and legacy construction), normal (double) noise, `old_blended_noise`; for the 26.3 format, `FbmNoise` (`base_amplitude`, `base_octave`, `octave_count`, `amplitude_modifiers`, `normalize` enabled, disabled or legacy) and `LayeredBlendedNoise` (the 26.3 `old_blended_noise`). Parameters are validated: 1 to 64 octaves, first octave in -256..=256, finite amplitudes.
- `climate`: the R-tree of multi-noise parameter points (a port of deepslate's `Climate.RTree`, MIT), generic over quantized `i64` points (the game: `(long)(value × 10000f)` in float) and unquantized `f64` points (deepslate), with the warm start of the last leaf.
- `vanilla`: the overworld as typed Rust, read from the Java 26.3 data generator output (each module carries `SOURCE`, `JAVA_VERSION` is 26.3): `noises` (the 27 noises the router uses), `router` (22 named density functions in dependency order and the `ROUTER` outputs), `settings` (min y -64, height 384, sea level 63, cells 4 × 8), `biomes` (the 7,594 parameter points as 3,795 surface rows at depth 0 and 1 plus 4 cave rows, 56 biomes with their Bedrock name and id from Dragonfly's registry). `dsl` holds the constructors the definitions are written with and lowers them to a `Graph`. The files were written by a script that reads the locally exported data; neither the data nor the script is in the repository.
- `vanilla::VanillaGenerator` (behind the lot 19 `Generator` trait): `final_density` on the 16 × 384 × 16 blocks gives stone where it is positive, water below sea level (y < 63) elsewhere, air above, and bedrock at y = -64; biomes come from the climate at every quart (4 × 96 × 4 per chunk, warm start reset per chunk, quarts visited in a fixed order) and fill the 4 × 4 × 4 blocks of the quart. No surface rule, carver, aquifer or ore vein yet; features are placed by the decoration stage below. `terrain_chunk` gives the undecorated chunk. `spawn` is the first chunk centre whose top solid block is at or above sea level, ring by ring from chunk 0,0 up to 32 chunks away (one column of `final_density` per chunk), else 0, 64, 0.
- `density`: the 1.21 density function vocabulary (`end_islands` left out) and the 26.3 additions (`sub`, `div`, `negate`, `lerp`, `gradient` on any axis with `clamp_to_edge`, `repeat` and `mirrored_repeat`, `interval_select`, `interpolated` with its own cell sizes) as a `Graph` of nodes that only refer to earlier nodes. `Program::compile` turns a graph and its outputs into passes of flat instruction tapes with registers allocated by liveness; `Instance` seeds the noises; `Evaluator` runs a `Grid` in batches of 128 lanes with buffers kept between calls, so a chunk allocates nothing once warm.

Caching markers become passes over derived grids: `interpolated` evaluates its argument on the cell corners and interpolates (one corner pass per cell size); `flat_cache` on the quart corners at y = 0; `cache_2d` once per column at y = 0. 26.3 has no explicit 2D cache, so the compiler hoists every maximal subgraph that does not depend on y (noises with `y_scale` 0, shifts, splines of such inputs, x and z gradients) into a per-column pass; the values are the same, the work drops by the column height. `cache_once`, `cache_all_in_cell` and `blend_density` are the identity; `blend_alpha` is 1, `blend_offset` and `beardifier` are 0 until blending and structures exist. A single point is a 1×1×1 grid and gives the same bits as the same point inside a batch.

Limits (hostile or careless definitions fail to compile, they never panic): 16,384 nodes, 1,024 noises, 4,096 splines of at most 64 points and depth 16, 64 outputs, 32 passes, 2,048 live registers per pass, cell sizes 1 to 64. Grids: |x|, |z| ≤ 2^25, |y| ≤ 2^16, step 1 to 4,096, at most 2^21 lanes.

## Decoration

Phase W3 in part (research note on world generation, sections 5.3 and 5.4): what a survival player needs first.

Stages (`pipeline`, `decorate`). `terrain(X)` gives a frozen `Snapshot`. `decorate(N)` reads the nine snapshots of the 3 × 3 chunks around N through a `View` (48 × 48 blocks, all heights) and writes a `WriteLog`: one bucket per target chunk of the window, each write with its step, position, state and a rule (`Always`, `Exact(previous state)` or `Class(trait)`). `finish(C)` takes the terrain of C and the nine logs around C, orders their writes by (step, source chunk x, source chunk z, sequence in the bucket), applies each one whose rule holds on the chunk being merged and never replaces a state of `features_cannot_replace`; then it applies the freeze top layer. A chunk is therefore a function of the seed, the settings and its position, whatever the request order, the thread count or the cache. A feature sees the terrain and its own chunk's earlier writes, not the writes of its neighbours (vanilla sees them): two trees that overlap are resolved by the merge (a later log or leaf only lands where the tree rule still holds). Writes outside the window are refused; more than 1,048,576 writes in one decoration fail the chunk. `pipeline::alone` builds one chunk without the scheduler (25 terrains, 9 decorations).

Scheduler. With a staged generator, `Scheduler` keeps a graph of jobs: Finish(C) needs Decorate of the 3 × 3 around C, Decorate(N) needs Terrain of the 3 × 3 around N. Dependencies are expanded lazily when the root is pumped, take the root's priority (the best root wins) and are attributed to the root's region, so a full outbox holds its own dependencies back. Finished stages stay pinned while a job needs them and go to a byte LRU (`StageCache`, three quarters of `cache_bytes`; finished chunks keep the other quarter) when none does. New terrain work waits while the pinned outputs exceed the stage cache size (at least 32 MiB) and half the slots are busy, so a burst of requests cannot pin an unbounded number of snapshots. Cancelling a chunk releases its whole subgraph; a failed stage fails every chunk that needs it (`Refused(Failed)`). `max_running`, the outbox, the per-player limits and the radius limit are unchanged.

Seeds and order (as in Java): the population seed comes from a xoroshiro seeded by the world seed (`a = nextLong | 1`, `b = nextLong | 1`, `(x × a + z × b) ^ seed` with the chunk's block coordinates); each placed feature uses `population + index + 10000 × step`. Steps and the order of features in a step follow the global order of the 26.3 biome lists; only the placed features of the biomes present in the decorated chunk run, and the `biome` modifier checks the biome at the final position.

Data (`vanilla::features::data`, written by a script from the local 26.3 data, like the biomes): 236 placed features, 124 blocks with their Bedrock state, 42 block tags, the biome lists in step order. Placement (`vanilla::placement`): `count`, `rarity_filter`, `in_square`, `biome`, `heightmap` (WORLD_SURFACE_WG, OCEAN_FLOOR_WG, MOTION_BLOCKING, MOTION_BLOCKING_NO_LEAVES), `height_range` (uniform, trapezoid, very biased to bottom, constant; anchors absolute, above bottom, below top), `surface_water_depth_filter`, `block_predicate_filter`, `random_offset`, `noise_threshold_count`, `noise_based_count`; int providers constant, uniform, biased to bottom, trapezoid, weighted list, clamped and clamped normal; block predicates true, matching blocks and tags with offsets, would survive, solid, replaceable, inside world, all, any, not. Features: `ore` (every overworld ore and its deepslate variant, granite, diorite, andesite, tuff, gravel, dirt, clay, infested stone; `discard_chance_on_air_exposure`), trees (oak, fancy oak, birch and super birch, spruce, pine, mega spruce and mega pine, jungle tree, jungle bush and mega jungle, acacia, dark oak, pale oak, swamp oak: trunk placers straight, forking, dark oak, fancy, giant, mega jungle; foliage placers blob, bush, fancy, spruce, pine, acacia, dark oak, mega pine, jungle; podzol ground decorator), `random_patch` of `simple_block` (grass, ferns, flowers, double plants, sweet berries, pumpkins, mushrooms, lily pads, dead bushes, cactus), `block_column` (sugar cane, cactus), `disk` (sand, gravel, clay), `random_selector`, `simple_random_selector`, `random_boolean_selector` and `freeze_top_layer`. Leaves are written with `persistent_bit` 0 and `update_bit` 0; Bedrock leaves have no distance state.

Not done yet (the placed feature is skipped, listed by `Features::unsupported`): lakes, springs, monster rooms, geodes, fossils, desert wells, icebergs, ice spikes, blue ice, forest rocks, huge mushrooms, bamboo, kelp, seagrass, sea pickles, coral, vines, glow lichen, cave vines, lush cave and dripstone features, sculk, spore blossoms, fallen trees, mangrove and azalea trees, the cherry tree, the snow-scanning spruce and pine of groves, the dappled forest and the 26.3 sulfur features; tree decorators (beehives, leaf litter, vines, cocoa); saplings; structures; ore veins.

Approximations, no parity promised (D36): the freeze top layer runs in `finish` on the merged chunk (vanilla runs it as the last feature of the chunk); its temperature uses the biome's base temperature, the frozen-ocean modifier as a 0.2 threshold and the altitude drop above y 80 with a noise of the same shape, all in f64 with no Java noise vectors to compare; the clamped normal provider draws an Irwin–Hall sum of four uniforms; `sin` and `cos` are Taylor polynomials (the crate bans the platform ones); light is not computed, so a mushroom survives on `overrides_mushroom_light_requirement` blocks or on a solid block with a solid block or three leaves above it; the pine foliage radius and a few tree height checks follow the data, not a reference implementation.

## Precision

`Options::precision` chooses between two evaluations of the same graph:

- `Precision::Double`: f64 with Java 1.21 semantics. Cubic splines are single precision; `SplineRounding::Single` rounds the coordinate and constant values to f32 before use, as an all-f32 spline does (cubiomes); `SplineRounding::Deepslate` keeps them in f64 until they are combined, as deepslate 0.24.0 and 0.27.3 do, and exists to compare with their vectors. The two differ on 177 of the 2,310 synthetic router values, by at most 1.6e-6. The `lerp` function and the final lerp of the 26.3 `old_blended_noise` are f32 (`floatLerp`), as in deepslate 0.27.3.
- `Precision::Single`: Java 26.3 evaluates density functions and noises in single precision (W-D2, W0 probe). Constants, clamp bounds, `range_choice` and `interval_select` thresholds and gradient values are rounded to f32 at compile time, and the output of every instruction is rounded to f32, which is exact f32 arithmetic for add, sub, mul and div. Noises are computed in f64 and their result rounded; interpolation is done in f64 from f32 corners and rounded. How 26.3 rounds inside a noise is not known from allowed sources. Splines use `SplineRounding::Single`. The `min`/`max` shortcuts that skip an argument from its bounds are off in this mode.

The overworld generator uses `Precision::Single`; `Double` with `SplineRounding::Deepslate` reproduces deepslate 0.27.3 bit for bit. On the 26.3 vectors the two differ by at most 2.4e-7 (`final_density`) and give the same heights in all 19,200 sampled columns; against BDS the two give identical numbers (see Tests).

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
- Fuzz target `worldgen_chunk`: arbitrary seed, chunk within 30,000,000 blocks and precision; generates the chunk from a reseeded template and checks the floor and biomes. Run of 15/12/2026 (address sanitizer, inputs up to 24 bytes): 2,778 chunks in 301 s, no failure, edge coverage 2,911 after 466 cases and flat at 2,915 from about 2,000. Each case costs a whole chunk, hence the low rate.
- Decoration (`decorate/tests.rs`, `vanilla/features/tests.rs`, `pipeline/tests.rs`, `schedule/tests.rs`, `properties.rs`, `tests/features_vanilla.rs`): window indices, writes refused outside the 3 × 3 window, rules checked in the view and in the merge, heightmaps follow the writes, merge order independent of log positions; every feature block resolves to a Bedrock state; biome lists follow the global step order; a decorated chunk is the same from one thread in order and from 2 to 7 threads in shuffled order, with or without cache, and equals `pipeline::alone` (synthetic staged generator and synthetic hills with the vanilla features); the scheduler graph waits for its window, reuses cached stages, releases every node on cancel and refuses the chunks behind a failed stage; the long random scheduler model also runs with stages. On the real generator, the spawn chunk keeps its terrain under the features, only stone, air and water are replaced, by known blocks, and it holds coal and iron.
- Fuzz targets: `worldgen_chunk` now builds the decorated chunk (`generate` is the whole pipeline: 25 terrains, 9 decorations) and checks that every palette state is valid; a second mode decorates synthetic hills (any seed, position and biome) so the feature code is reached at a useful rate. `worldgen_scheduler` drives the staged graph with a synthetic staged generator on odd first bytes. Runs of 15/12/2026 (address sanitizer): `worldgen_chunk` 98 vanilla chunks in 302 s from an empty corpus (edge coverage 2,608), then 299 cases in 302 s from 28 seeded hills inputs (coverage 5,615, still rising), no failure; `worldgen_scheduler` 28,213 cases in 91 s, no failure.

Engine (synthetic pack, deepslate 0.24.0):

- Bit-exact against deepslate: 376 xoroshiro values and 384 `java.util.Random` values, 20 improved, 640 octave and normal, 60 blended and 120 climate noise samples, the 15 fields of the synthetic router at 77 points for 2 seeds (2,310 values), and 288 column heights of `height.json`.
- Properties (D31): any seed and any position within 30,000,000 blocks gives finite, repeatable router values; batches equal points for random grids in both rounding modes; noise stays within its maximum; bounded draws stay in range. In-crate, random graphs decoded from bytes must compile or be refused, run twice to the same bits, and give the same bits in a batch and point by point.
- Fuzz target `worldgen_density`: the same graph decoder and checks as the property test. First run, 14/12/2026: 691,679 cases in 301 s, no failure, edge coverage flat at 2,288 from about 510,000 cases.

Against BDS 1.26.70.3 (reported, not asserted; seed 12345, the 400 chunks of the W0 grid, `bds-golden -features` and `examples/feature_stats.rs`, 15/12/2026). Bedrock places features with its own rules, so these are orders of magnitude, not targets. Ore blocks per km², stone and deepslate variants together (Lesslands has no deepslate layer until the surface rules land, so its ores below y 0 are mostly the stone variants):

| Ore | Lesslands | BDS | | Ore | Lesslands | BDS |
|---|---|---|---|---|---|---|
| coal | 454,700 | 409,100 | | redstone | 152,300 | 126,700 |
| iron | 301,700 | 363,700 | | lapis | 99,600 | 86,500 |
| copper | 428,800 | 385,900 | | diamond | 101,500 | 65,000 |
| gold | 105,000 | 90,100 | | emerald | 557 | 527 |

The shape per band of 16 y follows BDS for every ore (for example iron is highest from y 0 to 31 with a second small peak from y 80 to 127 on both, and diamond is all below y 16 on both). Diamonds are 1.6 × BDS: without carvers fewer ore blobs touch air, and the buried diamond blob is dropped on any air contact.

Top of the column (highest non-air block, share of columns; trees and plants need lot 30, so the second column puts grass and dirt, or sand under water, on the stone before decorating): water 32.2 % (BDS 29.6 %), snow layer 16.3 % (16.6 %), ice 8.9 % (7.4 %; BDS also has 2.5 % packed ice from icebergs and spikes). With the crude surface: oak leaves 7.9 % (8.1 %), birch leaves 3.6 % (3.5 %), dark oak leaves 1.3 % (1.3 %), short grass 3.5 % (3.6 %), grass block 19.9 % (17.1 %). Tree trunks per chunk, crude surface against BDS: forest 7.6 / 6.0, birch forest 6.6 / 7.2, dark forest 27.7 / 22.0, taiga 6.0 / 6.0, snowy taiga 7.2 / 5.6, swamp 1.2 / 1.4, savanna 0.6 / 0.9, sparse jungle 1.9 / 2.1, plains 0.0 / 0.2, jungle 45.6 / 14.1 (Java's list tries 50 trees per jungle chunk, Bedrock's is sparser); grove 0 / 5 and cherry grove 0 / 2 (unsupported trees). Leaves have `persistent_bit` 0 and `update_bit` 0 on both. Short grass 10.4 / 16.5 per chunk, flowers within a factor of 2, brown mushrooms 0.04 / 0.08; BDS also has kelp (23.6), seagrass (12.0) and leaf litter (15.0) that Lesslands does not place yet.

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

`cargo test --release -p lesslands-worldgen --test bench_features -- --ignored --nocapture`, same machine, seed 12345, 15/12/2026:

| Step | ms per chunk, one thread |
|---|---|
| Terrain (`terrain_chunk` into a snapshot) | 9.7 |
| Decoration of one chunk (about 7,300 writes) | 1.2 |
| Finish (merge of 9 logs and freeze) | 0.6 |
| Full chunk in a large area (each stage once per chunk) | 11.5 |
| One chunk alone (`pipeline::alone`: 25 terrains, 9 decorations) | 269 |

Through the `Service` (24 × 24 chunks around the origin, 784 terrains, 676 decorations, 576 chunks): 14.8 ms per chunk on one thread; 2.4 ms per chunk on 8 threads, 19 ms per chunk per thread (terrain alone scales from 10.6 to 16.8 ms per chunk per thread from 1 to 8 threads, memory bound). Isolated chunks pay their neighbours: 400 chunks 16 apart take 14 to 20 s on 8 threads.
