# World generation engine

The deterministic base of terrain generation (D36, phase W1): random sources, noises and density functions in `crates/worldgen`. No vanilla definition lives here yet; the router, biome tables and noise settings will be written as Rust on top of it.

## Layout

- `rng`: xoroshiro128++ with the Java seed upgrade, `fork`, `fork_positional`, `at` and `from_hash_of` (MD5 of the name, RFC 1321, written in safe Rust); `java.util.Random` from the Java SE API specification. All integer arithmetic wraps.
- `math`: lerps, clamped lerp and map, smoothstep, Java `Math.min`/`max` (NaN and signed zero), saturating floors, the 2^25 coordinate wrap, exact powers of two. No transcendental function: `clippy.toml` bans them in the crate because their results differ across platforms.
- `noise`: improved (Perlin) noise, octave noise (positional and legacy construction), normal (double) noise, `old_blended_noise`. Parameters are validated: 1 to 64 octaves, first octave in -256..=256, finite amplitudes.
- `density`: the 1.21 density function vocabulary (`end_islands` left out) as a `Graph` of nodes that only refer to earlier nodes. `Program::compile` turns a graph and its outputs into passes of flat instruction tapes with registers allocated by liveness; `Instance` seeds the noises; `Evaluator` runs a `Grid` in batches of 128 lanes with buffers kept between calls, so a chunk allocates nothing once warm.

Caching markers become passes over derived grids: `interpolated` evaluates its argument on the cell corners and interpolates; `flat_cache` on the quart corners at y = 0; `cache_2d` once per column at y = 0. `cache_once`, `cache_all_in_cell` and `blend_density` are the identity; `blend_alpha` is 1, `blend_offset` and `beardifier` are 0 until blending and structures exist. A single point is a 1×1×1 grid and gives the same bits as the same point inside a batch.

Limits (hostile or careless definitions fail to compile, they never panic): 16,384 nodes, 1,024 noises, 4,096 splines of at most 64 points and depth 16, 64 outputs, 32 passes, 2,048 live registers per pass, cell sizes 1 to 64. Grids: |x|, |z| ≤ 2^25, |y| ≤ 2^16, step 1 to 4,096, at most 2^21 lanes.

## Precision

Everything is f64 with Java 1.21 semantics. Cubic splines are single precision; `SplineRounding::Single` (default) rounds the coordinate and constant values to f32 before use, as an all-f32 spline does (cubiomes); `SplineRounding::Deepslate` keeps them in f64 until they are combined, as deepslate 0.24.0 does, and exists to compare with its vectors. The two differ on 177 of the 2,310 synthetic router values, by at most 1.6e-6.

The 26.3+ single precision variant is not written. It will sit beside the f64 one: same graph and compiler, a second sampler and evaluator set over f32 registers, chosen per world by the W0 measurement.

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

## Tests

- Bit-exact against deepslate: 376 xoroshiro values and 384 `java.util.Random` values, 20 improved, 640 octave and normal, 60 blended and 120 climate noise samples, the 15 fields of the synthetic router at 77 points for 2 seeds (2,310 values), and 288 column heights of `height.json`.
- Properties (D31): any seed and any position within 30,000,000 blocks gives finite, repeatable router values; batches equal points for random grids in both rounding modes; noise stays within its maximum; bounded draws stay in range. In-crate, random graphs decoded from bytes must compile or be refused, run twice to the same bits, and give the same bits in a batch and point by point.
- Fuzz target `worldgen_density`: the same graph decoder and checks as the property test. First run, 14/12/2026: 691,679 cases in 301 s, no failure, edge coverage flat at 2,288 from about 510,000 cases.

## Measurements

`cargo test --release -p lesslands-worldgen --test bench_density -- --ignored --nocapture`, one thread, Ryzen 9 9900X, synthetic pack, 16 × 384 × 16 blocks per chunk, single precision splines, 14/12/2026:

| Output | ns per block | ms per chunk |
|---|---|---|
| `final_density` (interpolated cells of 4 × 8 × 4) | 25 to 27 | 2.5 to 2.7 |
| `initial_density_without_jaggedness` (flat caches and splines at every block) | 15.5 to 16 | 1.5 to 1.6 |
| All 15 router fields at every block | 1,040 to 1,070 | 102 to 105 |

The last line is an upper bound: it samples the aquifer and vein noises at every block, which a chunk generator does on coarser grids. Known costs left: noise loops are per lane rather than per octave, splines are evaluated lane by lane, `range_choice` computes both branches.
