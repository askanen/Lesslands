import { BlendedNoise, ImprovedNoise, NormalNoise, PerlinNoise, XoroshiroRandom } from 'deepslate-0.24';
import { makeMeta } from './format.mjs';
import { scatter } from './points.mjs';

export const NOISE_PARAMETERS = [
  { firstOctave: -7, amplitudes: [1, 1] },
  { firstOctave: -7, amplitudes: [1, 1, 0.5] },
  { firstOctave: -10, amplitudes: [1.5, 0, 1, 0, 0, 0] },
  { firstOctave: -3, amplitudes: [1, 1, 1, 0] },
  { firstOctave: -1, amplitudes: [1, 1] },
  { firstOctave: -9, amplitudes: [1, 1, 2, 2, 2, 1, 1, 1, 1] },
  { firstOctave: -12, amplitudes: [0, 1] },
];

const NAMES = ['lesslands_test:alpha', 'lesslands_test:beta', 'lesslands_test:gamma'];

const BLENDED_PARAMETERS = [
  { xzScale: 1, yScale: 1, xzFactor: 80, yFactor: 160, smear: 8 },
  { xzScale: 0.25, yScale: 0.125, xzFactor: 80, yFactor: 160, smear: 8 },
  { xzScale: 0.3, yScale: 0.2, xzFactor: 70, yFactor: 140, smear: 6 },
];

function randomOf(lo, hi) {
  return new XoroshiroRandom([lo, hi]);
}

function sampleAll(sampler, points) {
  return points.map(([x, y, z]) => sampler.sample(x, y, z));
}

function improvedCase(lo, hi, points) {
  const noise = new ImprovedNoise(randomOf(lo, hi));
  return {
    lo,
    hi,
    offsets: [noise.xo, noise.yo, noise.zo],
    permutation_head: noise.p.slice(0, 16).map((value) => value & 0xff),
    values: sampleAll(noise, points),
  };
}

function parameterCase(lo, hi, parameters, points) {
  const perlin = new PerlinNoise(randomOf(lo, hi), parameters.firstOctave, parameters.amplitudes);
  const normal = new NormalNoise(randomOf(lo, hi), parameters);
  return {
    lo,
    hi,
    first_octave: parameters.firstOctave,
    amplitudes: parameters.amplitudes,
    perlin: { max_value: perlin.maxValue, values: sampleAll(perlin, points) },
    normal: { max_value: normal.maxValue, value_factor: normal.valueFactor, values: sampleAll(normal, points) },
  };
}

function blendedCase(lo, hi, parameters, points) {
  const noise = new BlendedNoise(
    randomOf(lo, hi),
    parameters.xzScale,
    parameters.yScale,
    parameters.xzFactor,
    parameters.yFactor,
    parameters.smear,
  );
  return {
    lo,
    hi,
    xz_scale: parameters.xzScale,
    y_scale: parameters.yScale,
    xz_factor: parameters.xzFactor,
    y_factor: parameters.yFactor,
    smear_scale_multiplier: parameters.smear,
    max_value: noise.maxValue,
    values: sampleAll(noise, points),
  };
}

export function noiseVectors(seeds, pointCount = 24) {
  const points = scatter(0x6c657373n, pointCount);
  const improved = [];
  const explicit = [];
  const named = [];
  const blended = [];

  for (const seed of seeds) {
    const positional = XoroshiroRandom.create(seed).forkPositional();
    const [seedLo, seedHi] = positional.seedKey();
    improved.push({ seed, ...improvedCase(seedLo, seedHi, points) });
    for (const parameters of NOISE_PARAMETERS) {
      explicit.push({ seed, ...parameterCase(seedLo, seedHi, parameters, points) });
    }
    for (const name of NAMES) {
      const derived = positional.fromHashOf(name);
      const [lo, hi] = derived.seed;
      for (const parameters of NOISE_PARAMETERS.slice(0, 3)) {
        named.push({ seed, name, ...parameterCase(lo, hi, parameters, points) });
      }
    }
    const terrain = positional.fromHashOf('minecraft:terrain');
    for (const parameters of BLENDED_PARAMETERS) {
      blended.push({ seed, name: 'minecraft:terrain', ...blendedCase(terrain.seed[0], terrain.seed[1], parameters, points) });
    }
  }

  return {
    meta: makeMeta('noise', {
      note: 'lo and hi are the xoroshiro128++ state handed to the noise constructor; named cases derive it with positional.fromHashOf(name) from the seed',
      parameters_note: 'octave parameters are test values chosen for coverage, not game data',
    }),
    points,
    improved,
    explicit,
    named,
    blended,
  };
}
