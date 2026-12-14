import { createHash } from 'node:crypto';
import { LegacyRandom, XoroshiroRandom } from 'deepslate-0.24';
import { makeMeta } from './format.mjs';

const MASK48 = (1n << 48n) - 1n;

export class JavaRandomSpec {
  constructor(seed) {
    this.seed = (BigInt.asUintN(64, seed) ^ 0x5deece66dn) & MASK48;
  }

  next(bits) {
    this.seed = (this.seed * 0x5deece66dn + 0xbn) & MASK48;
    return Number(BigInt.asIntN(32, this.seed >> BigInt(48 - bits)));
  }

  nextIntUnbounded() {
    return this.next(32);
  }

  nextInt(bound) {
    let r = this.next(31);
    const m = bound - 1;
    if ((bound & m) === 0) {
      return Number((BigInt(bound) * BigInt(r)) >> 31n);
    }
    for (let u = r; ((u - (r = u % bound) + m) | 0) < 0; u = this.next(31));
    return r;
  }

  nextLong() {
    return BigInt.asIntN(64, (BigInt(this.next(32)) << 32n) + BigInt(this.next(32)));
  }

  nextFloat() {
    return this.next(24) / 16777216;
  }

  nextDouble() {
    return Number((BigInt(this.next(26)) << 27n) + BigInt(this.next(27))) * 2 ** -53;
  }

  nextBoolean() {
    return this.next(1) !== 0;
  }
}

export const DEFAULT_SEEDS = [12345n, -4172144997902289642n, 8675309n];

const EDGE_SEEDS = [0n, -1n, 1n, 9223372036854775807n, -9223372036854775808n];
const BOUNDS = [2, 3, 64, 100, 256, 1000003, 2147483647];
const NAMES = [
  'minecraft:temperature',
  'minecraft:vegetation',
  'minecraft:continentalness',
  'minecraft:erosion',
  'minecraft:ridge',
  'minecraft:offset',
  'minecraft:terrain',
  'minecraft:aquifer',
  'minecraft:ore',
  'octave_-7',
  'octave_0',
  'lesslands_test:name',
  '',
];
const POSITIONS = [
  [0, 0, 0],
  [1, 2, 3],
  [-1, -1, -1],
  [16, 64, 16],
  [-5, 64, 17],
  [600, 0, 600],
  [1000, 5, -2000],
  [-30000, 100, 29999999],
];

function signed(value) {
  return BigInt.asIntN(64, value);
}

function takeXoroshiro(seed, count, draw) {
  const random = XoroshiroRandom.create(seed);
  const out = [];
  for (let i = 0; i < count; i += 1) {
    out.push(draw(random));
  }
  return out;
}

function stateOf(random) {
  return { lo: random.seed[0], hi: random.seed[1] };
}

function xoroshiroVector(seed, count, names) {
  const upgraded = stateOf(XoroshiroRandom.create(seed));
  const positional = XoroshiroRandom.create(seed).forkPositional();
  const fork = XoroshiroRandom.create(seed).fork();
  const [seedLo, seedHi] = positional.seedKey();

  const nextInt = {};
  for (const bound of BOUNDS) {
    nextInt[bound] = takeXoroshiro(seed, count, (random) => random.nextInt(bound));
  }

  const fromHashOf = names.map((name) => {
    const digest = createHash('md5').update(name, 'utf8').digest();
    const derived = positional.fromHashOf(name);
    const state = stateOf(derived);
    return {
      name,
      md5: digest.toString('hex'),
      hash_lo: digest.readBigUInt64BE(0),
      hash_hi: digest.readBigUInt64BE(8),
      lo: state.lo,
      hi: state.hi,
      first_long: signed(derived.next()),
    };
  });

  const atDefect = POSITIONS.map(([x, y, z]) => {
    const state = stateOf(positional.at(x, y, z));
    return { x, y, z, lo: state.lo, hi: state.hi, lo_fits_64_bits: state.lo < 1n << 64n };
  });

  return {
    seed,
    upgraded_lo: upgraded.lo,
    upgraded_hi: upgraded.hi,
    next_long: takeXoroshiro(seed, count, (random) => signed(random.next())),
    next_int_unbounded: takeXoroshiro(seed, count, (random) => random.nextInt()),
    next_int: nextInt,
    next_float: takeXoroshiro(seed, count, (random) => random.nextFloat()),
    next_double: takeXoroshiro(seed, count, (random) => random.nextDouble()),
    fork: stateOf(fork),
    fork_positional: { lo: seedLo, hi: seedHi },
    from_hash_of: fromHashOf,
    at_defect: atDefect,
  };
}

function sequence(factory, count, draw) {
  const random = factory();
  const out = [];
  for (let i = 0; i < count; i += 1) {
    out.push(draw(random));
  }
  return out;
}

function sameList(a, b) {
  return a.length === b.length && a.every((value, index) => value === b[index]);
}

function legacyVector(seed, count, names) {
  const spec = () => new JavaRandomSpec(seed);
  const deepslate = () => new LegacyRandom(seed);
  const methods = {
    next_int_unbounded: [(r) => r.nextIntUnbounded(), (r) => r.nextInt()],
    next_long: [(r) => r.nextLong(), (r) => signed(r.nextLong())],
    next_float: [(r) => r.nextFloat(), (r) => r.nextFloat()],
    next_double: [(r) => r.nextDouble(), (r) => r.nextDouble()],
  };
  for (const bound of BOUNDS) {
    methods[`next_int_${bound}`] = [(r) => r.nextInt(bound), (r) => r.nextInt(bound)];
  }
  const expected = {};
  const verdict = {};
  for (const [name, [specDraw, deepslateDraw]] of Object.entries(methods)) {
    const reference = sequence(spec, count, specDraw);
    const observed = sequence(deepslate, count, deepslateDraw);
    expected[name] = reference;
    verdict[name] = sameList(reference, observed);
  }

  const positional = new LegacyRandom(seed).forkPositional();
  const fromHashOf = names.map((name) => {
    const digest = createHash('md5').update(name, 'utf8').digest();
    const derived = positional.fromHashOf(name);
    return {
      name,
      hash_lo: digest.readBigUInt64BE(0),
      first_int_100: derived.nextInt(100),
    };
  });

  return {
    seed,
    next_boolean: sequence(spec, count, (r) => r.nextBoolean()),
    ...expected,
    deepslate_matches_spec: verdict,
    fork_positional_seed: positional.seedKey()[0],
    from_hash_of: fromHashOf,
  };
}

export function randomVectors(seeds, count = 16, compact = false) {
  const edges = compact ? [-1n, -9223372036854775808n] : EDGE_SEEDS;
  const names = compact ? [...NAMES.slice(0, 5), ''] : NAMES;
  const all = [...seeds, ...edges.filter((edge) => !seeds.includes(edge))];
  return {
    meta: makeMeta('rng', {
      legacy_note:
        'legacy values come from the Java SE specification of java.util.Random, reimplemented in lib/random.mjs; deepslate_matches_spec lists the methods where deepslate deviates',
      at_defect_note:
        'at_defect is not a set of expected values: deepslate 0.24.0 PositionalRandom.at does not wrap the position seed to 64 bits (lo_fits_64_bits is false for most positions) and computes x * 3129871 in float64; do not use it as an oracle',
    }),
    xoroshiro: all.map((seed) => xoroshiroVector(seed, count, names)),
    legacy: all.map((seed) => legacyVector(seed, count, names)),
  };
}
