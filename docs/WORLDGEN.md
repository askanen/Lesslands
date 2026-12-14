# World generation engine

The deterministic base of terrain generation (D36, phase W1): random sources, noises and density functions in `crates/worldgen`, the Java 26.3 overworld definitions written as Rust on top of them (D39), the multi-noise biome search and a first `VanillaGenerator`.

## Layout

- `rng`: xoroshiro128++ with the Java seed upgrade, `fork`, `fork_positional`, `at` and `from_hash_of` (MD5 of the name, RFC 1321, written in safe Rust); `java.util.Random` from the Java SE API specification. All integer arithmetic wraps.
- `math`: lerps, clamped lerp and map, smoothstep, Java `Math.min`/`max` (NaN and signed zero), saturating floors, the 2^25 coordinate wrap, exact powers of two. No transcendental function: `clippy.toml` bans them in the crate because their results differ across platforms.
- `noise`: improved (Perlin) noise, octave noise (positional and legacy construction), normal (double) noise, `old_blended_noise`; for the 26.3 format, `FbmNoise` (`base_amplitude`, `base_octave`, `octave_count`, `amplitude_modifiers`, `normalize` enabled, disabled or legacy) and `LayeredBlendedNoise` (the 26.3 `old_blended_noise`). Parameters are validated: 1 to 64 octaves, first octave in -256..=256, finite amplitudes.
- `climate`: the R-tree of multi-noise parameter points (a port of deepslate's `Climate.RTree`, MIT), generic over quantized `i64` points (the game: `(long)(value × 10000f)` in float) and unquantized `f64` points (deepslate), with the warm start of the last leaf.
- `vanilla`: the overworld as typed Rust, read from the Java 26.3 data generator output (each module carries `SOURCE`, `JAVA_VERSION` is 26.3): `noises` (the 27 noises the router uses), `router` (22 named density functions in dependency order and the `ROUTER` outputs), `settings` (min y -64, height 384, sea level 63, cells 4 × 8), `biomes` (the 7,594 parameter points as 3,795 surface rows at depth 0 and 1 plus 4 cave rows, 56 biomes with their Bedrock name and id from Dragonfly's registry). `dsl` holds the constructors the definitions are written with and lowers them to a `Graph`. The files were written by a script that reads the locally exported data; neither the data nor the script is in the repository.
- `vanilla::VanillaGenerator` (behind the lot 19 `Generator` trait): `final_density` on the 16 × 384 × 16 blocks gives stone where it is positive, water below sea level (y < 63) elsewhere, air above, and bedrock at y = -64; biomes come from the climate at every quart (4 × 96 × 4 per chunk, warm start reset per chunk, quarts visited in a fixed order) and fill the 4 × 4 × 4 blocks of the quart. No surface rule, carver, aquifer, ore vein or feature yet. `spawn` is the first chunk centre whose top solid block is at or above sea level, ring by ring from chunk 0,0 up to 32 chunks away (one column of `final_density` per chunk), else 0, 64, 0.
- `density`: the 1.21 density function vocabulary (`end_islands` left out) and the 26.3 additions (`sub`, `div`, `negate`, `lerp`, `gradient` on any axis with `clamp_to_edge`, `repeat` and `mirrored_repeat`, `interval_select`, `interpolated` with its own cell sizes) as a `Graph` of nodes that only refer to earlier nodes. `Program::compile` turns a graph and its outputs into passes of flat instruction tapes with registers allocated by liveness; `Instance` seeds the noises; `Evaluator` runs a `Grid` in batches of 128 lanes with buffers kept between calls, so a chunk allocates nothing once warm.

Caching markers become passes over derived grids: `interpolated` evaluates its argument on the cell corners and interpolates (one corner pass per cell size); `flat_cache` on the quart corners at y = 0; `cache_2d` once per column at y = 0. 26.3 has no explicit 2D cache, so the compiler hoists every maximal subgraph that does not depend on y (noises with `y_scale` 0, shifts, splines of such inputs, x and z gradients) into a per-column pass; the values are the same, the work drops by the column height. `cache_once`, `cache_all_in_cell` and `blend_density` are the identity; `blend_alpha` is 1, `blend_offset` and `beardifier` are 0 until blending and structures exist. A single point is a 1×1×1 grid and gives the same bits as the same point inside a batch.

Limits (hostile or careless definitions fail to compile, they never panic): 16,384 nodes, 1,024 noises, 4,096 splines of at most 64 points and depth 16, 64 outputs, 32 passes, 2,048 live registers per pass, cell sizes 1 to 64. Grids: |x|, |z| ≤ 2^25, |y| ≤ 2^16, step 1 to 4,096, at most 2^21 lanes.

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
