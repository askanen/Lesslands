import { NormalNoise, XoroshiroRandom } from 'deepslate-0.24';
import { makeMeta } from './format.mjs';
import { scatter } from './points.mjs';

export const CLIMATE_NOISES = [
  { key: 'temperature', name: 'minecraft:temperature', firstOctave: -10, amplitudes: [1.5, 0, 1, 0, 0, 0] },
  { key: 'humidity', name: 'minecraft:vegetation', firstOctave: -8, amplitudes: [1, 1, 0, 0, 0, 0] },
  { key: 'continentalness', name: 'minecraft:continentalness', firstOctave: -9, amplitudes: [1, 1, 2, 2, 2, 1, 1, 1, 1] },
  { key: 'erosion', name: 'minecraft:erosion', firstOctave: -9, amplitudes: [1, 1, 0, 1, 1] },
  { key: 'weirdness', name: 'minecraft:ridge', firstOctave: -7, amplitudes: [1, 2, 1, 0, 0, 0] },
  { key: 'shift', name: 'minecraft:offset', firstOctave: -3, amplitudes: [1, 1, 1, 0] },
];

export function climateVectors(seeds, pointCount = 24) {
  const points = scatter(0x636c696dn, pointCount, { xz: 4000 });
  const perSeed = seeds.map((seed) => {
    const positional = XoroshiroRandom.create(seed).forkPositional();
    const noises = CLIMATE_NOISES.map((noise) => {
      const derived = positional.fromHashOf(noise.name);
      const sampler = new NormalNoise(positional.fromHashOf(noise.name), noise);
      return {
        key: noise.key,
        name: noise.name,
        lo: derived.seed[0],
        hi: derived.seed[1],
        values: points.map(([x, y, z]) => sampler.sample(x, y, z)),
      };
    });
    return { seed, noises };
  });
  return {
    meta: makeMeta('climate', {
      parameters_source:
        'first octave and amplitudes of the six climate noises as hard-coded in cubiomes biomenoise.c (MIT) at commit e61f90580cbdd883214a8054670dacae655e59c0; deepslate and cubiomes agree on these samples to better than 1e-15 (tools/oracles/deepslate/compare.mjs)',
      note: 'sampled directly with NormalNoise.sample(x, y, z), without the quart scaling or shift that the biome sampler applies',
    }),
    parameters: CLIMATE_NOISES.map(({ key, name, firstOctave, amplitudes }) => ({ key, name, first_octave: firstOctave, amplitudes })),
    points,
    seeds: perSeed,
  };
}
