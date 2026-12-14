import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { NormalNoise, XoroshiroRandom } from 'deepslate-0.24';
import { ROOT, stringify } from './lib/format.mjs';
import { CLIMATE_NOISES } from './lib/climate.mjs';
import { noiseVectors } from './lib/noise.mjs';
import { scatter } from './lib/points.mjs';
import { DEFAULT_SEEDS, randomVectors } from './lib/random.mjs';

const USAGE = `usage: node compare.mjs [options]

  --seeds LIST            signed 64-bit seeds (default: the three default seeds)
  --mc NAME               cubiomes version name (default "1.21 WD")
  --biomes FILE           biomes.json written by generate.mjs from a vanilla data pack: compares biome ids
  --selftest              exercise the biome comparison on cubiomes data with a known 10 percent perturbation
  --report FILE           write the machine-readable report
  --dump PATH             cubiomes-dump binary (default tools/oracles/cubiomes/build/cubiomes-dump)
`;

const TOLERANCE = 1e-12;

function parseArgs(argv) {
  const options = new Map();
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (!arg.startsWith('--')) {
      throw new Error(`unexpected argument ${arg}`);
    }
    const name = arg.slice(2);
    if (name === 'selftest' || name === 'help') {
      options.set(name, true);
    } else {
      i += 1;
      options.set(name, argv[i]);
    }
  }
  return options;
}

class Tally {
  constructor() {
    this.rows = new Map();
  }

  add(name, equal, difference = 0) {
    const row = this.rows.get(name) ?? { total: 0, equal: 0, max_difference: 0 };
    row.total += 1;
    row.equal += equal ? 1 : 0;
    row.max_difference = Math.max(row.max_difference, difference);
    this.rows.set(name, row);
  }

  report() {
    return Object.fromEntries(this.rows);
  }
}

function printTable(title, rows) {
  process.stdout.write(`\n${title}\n`);
  const width = Math.max(...Object.keys(rows).map((name) => name.length));
  for (const [name, row] of Object.entries(rows)) {
    const percent = row.total === 0 ? 'n/a' : `${((100 * row.equal) / row.total).toFixed(2)}%`;
    const difference = row.max_difference > 0 ? `  max |diff| ${row.max_difference.toExponential(2)}` : '';
    process.stdout.write(`  ${name.padEnd(width)}  ${row.equal}/${row.total}  ${percent}${difference}\n`);
  }
}

function makeDump(path) {
  if (!existsSync(path)) {
    throw new Error(`cubiomes-dump not found at ${path}; run tools/oracles/cubiomes/build.sh`);
  }
  return (args) => JSON.parse(execFileSync(path, args.map(String), { maxBuffer: 1 << 30 }).toString('utf8'));
}

function sameNumbers(tally, name, left, right) {
  for (let i = 0; i < left.length; i += 1) {
    const difference = Math.abs(left[i] - right[i]);
    tally.add(name, difference <= TOLERANCE, difference);
  }
}

function sameStrings(tally, name, left, right) {
  for (let i = 0; i < left.length; i += 1) {
    tally.add(name, String(left[i]) === String(right[i]));
  }
}

function compareRandom(dump, seeds, count) {
  const tally = new Tally();
  const vectors = randomVectors(seeds, count);
  vectors.xoroshiro.forEach((entry) => {
    const other = dump(['rng', '--seed', entry.seed, '--count', count]);
    tally.add('xoroshiro seed upgrade lo', String(entry.upgraded_lo) === other.xoroshiro.lo);
    tally.add('xoroshiro seed upgrade hi', String(entry.upgraded_hi) === other.xoroshiro.hi);
    sameStrings(tally, 'xoroshiro nextLong', entry.next_long, other.xoroshiro.next_long);
    sameStrings(tally, 'xoroshiro nextInt(100)', entry.next_int[100], other.xoroshiro.next_int_100);
    sameStrings(tally, 'xoroshiro nextInt(1000003)', entry.next_int[1000003], other.xoroshiro.next_int_1000003);
    sameNumbers(tally, 'xoroshiro nextDouble', entry.next_double, other.xoroshiro.next_double);
    sameNumbers(
      tally,
      'xoroshiro nextFloat',
      entry.next_float.map(Math.fround),
      other.xoroshiro.next_float.map(Math.fround),
    );
  });
  vectors.legacy.forEach((entry) => {
    const other = dump(['rng', '--seed', entry.seed, '--count', count]).java;
    sameStrings(tally, 'java.util.Random spec vs cubiomes nextInt(100)', entry.next_int_100, other.next_int_100);
    sameStrings(tally, 'java.util.Random spec vs cubiomes nextInt(64)', entry.next_int_64, other.next_int_64);
    sameStrings(tally, 'java.util.Random spec vs cubiomes nextInt(1000003)', entry.next_int_1000003, other.next_int_1000003);
    sameStrings(tally, 'java.util.Random spec vs cubiomes nextLong', entry.next_long, other.next_long);
    sameNumbers(tally, 'java.util.Random spec vs cubiomes nextFloat', entry.next_float.map(Math.fround), other.next_float.map(Math.fround));
    sameNumbers(tally, 'java.util.Random spec vs cubiomes nextDouble', entry.next_double, other.next_double);
    for (const [method, matches] of Object.entries(entry.deepslate_matches_spec)) {
      tally.add(`deepslate LegacyRandom vs spec ${method}`, matches);
    }
  });
  return tally.report();
}

function compareNoise(dump, seeds, pointCount) {
  const tally = new Tally();
  const vectors = noiseVectors(seeds, pointCount);
  const pointsArg = vectors.points.map((point) => point.join(':')).join(',');
  vectors.improved.forEach((entry) => {
    const other = dump(['noise', '--lo', entry.lo, '--hi', entry.hi, '--first-octave', -7, '--amps', '1,1', '--points', pointsArg]);
    sameNumbers(tally, 'improved noise sample', entry.values, other.improved);
  });
  vectors.explicit.forEach((entry) => {
    const other = dump([
      'noise',
      '--lo',
      entry.lo,
      '--hi',
      entry.hi,
      '--first-octave',
      entry.first_octave,
      '--amps',
      entry.amplitudes.join(','),
      '--points',
      pointsArg,
    ]);
    sameNumbers(tally, 'octave (perlin) noise sample', entry.perlin.values, other.octave);
    sameNumbers(tally, 'double perlin (normal) noise sample', entry.normal.values, other.normal);
  });
  return tally.report();
}

function compareClimate(dump, seeds, mc, pointCount) {
  const tally = new Tally();
  const points = scatter(0x636c696dn, pointCount, { xz: 4000 });
  const pointsArg = points.map((point) => point.join(':')).join(',');
  for (const seed of seeds) {
    const positional = XoroshiroRandom.create(seed).forkPositional();
    const other = dump(['climate', '--mc', mc, '--seed', seed, '--points', pointsArg]);
    for (const noise of CLIMATE_NOISES) {
      const sampler = new NormalNoise(positional.fromHashOf(noise.name), noise);
      const ours = points.map(([x, y, z]) => sampler.sample(x, y, z));
      const theirs = other.points.map((point) => point.raw[noise.key]);
      sameNumbers(tally, `climate noise ${noise.key} (${noise.name})`, ours, theirs);
    }
  }
  return tally.report();
}

function perturb(index) {
  return index % 10 === 9;
}

function biomeSamples(file) {
  const palette = file.palette.map((name) => name.replace(/^minecraft:/, ''));
  const samples = [];
  for (const seedEntry of file.seeds) {
    const points = [];
    const expected = [];
    const labels = [];
    for (const chunk of seedEntry.chunks) {
      for (const [qy, indices] of Object.entries(chunk.levels)) {
        indices.forEach((index, i) => {
          points.push([chunk.cx * 4 + (i & 3), Number(qy), chunk.cz * 4 + (i >> 2)]);
          expected.push(palette[index]);
          labels.push(`level ${qy}`);
        });
      }
      chunk.surface.biomes.forEach((index, i) => {
        const top = chunk.surface.y[i];
        const qy = (top ?? file.min_y) >> 2;
        points.push([chunk.cx * 4 + (i & 3), qy, chunk.cz * 4 + (i >> 2)]);
        expected.push(palette[index]);
        labels.push('surface');
      });
    }
    samples.push({ seed: seedEntry.seed, points, expected, labels });
  }
  return samples;
}

function compareBiomes(dump, file, mc) {
  const tally = new Tally();
  const confusion = new Map();
  for (const sample of biomeSamples(file)) {
    const theirNames = [];
    for (let start = 0; start < sample.points.length; start += 4096) {
      const batch = sample.points.slice(start, start + 4096);
      const other = dump(['points', '--mc', mc, '--seed', sample.seed, '--qpoints', batch.map((p) => p.join(':')).join(',')]);
      for (const id of other.ids) theirNames.push(other.biome_names[id] ?? 'none');
    }
    sample.points.forEach((_, i) => {
      const theirs = theirNames[i];
      const equal = theirs === sample.expected[i];
      tally.add(sample.labels[i], equal);
      tally.add('all quarts', equal);
      if (!equal) {
        const key = `${sample.expected[i]} (deepslate) vs ${theirs} (cubiomes)`;
        confusion.set(key, (confusion.get(key) ?? 0) + 1);
      }
    });
  }
  const worst = [...confusion.entries()].sort((a, b) => b[1] - a[1]).slice(0, 15);
  return { rows: tally.report(), worst };
}

function selfTestFile(dump, seeds, mc) {
  const palette = [];
  const index = (name) => {
    const found = palette.indexOf(`minecraft:${name}`);
    if (found >= 0) {
      return found;
    }
    palette.push(`minecraft:${name}`);
    return palette.length - 1;
  };
  const chunks = [];
  for (let cz = -4; cz < 4; cz += 1) {
    for (let cx = -4; cx < 4; cx += 1) {
      chunks.push([cx * 16, cz * 16]);
    }
  }
  const seedEntries = seeds.map((seed) => {
    const qpoints = [];
    for (const [cx, cz] of chunks) {
      for (let i = 0; i < 16; i += 1) {
        qpoints.push([cx * 4 + (i & 3), 15, cz * 4 + (i >> 2)]);
      }
    }
    const reference = dump(['points', '--mc', mc, '--seed', seed, '--qpoints', qpoints.map((p) => p.join(':')).join(',')]);
    let counter = 0;
    const rows = chunks.map(([cx, cz], c) => {
      const indices = [];
      for (let i = 0; i < 16; i += 1) {
        const name = reference.biome_names[reference.ids[c * 16 + i]];
        indices.push(index(perturb(counter) ? `${name}_perturbed` : name));
        counter += 1;
      }
      return {
        cx,
        cz,
        levels: { 15: indices },
        surface: { y: [], biomes: [] },
      };
    });
    return { seed: String(seed), chunks: rows };
  });
  return { palette, seeds: seedEntries };
}

const options = parseArgs(process.argv.slice(2));
if (options.has('help')) {
  process.stdout.write(USAGE);
  process.exit(0);
}

const seeds = options.has('seeds') ? options.get('seeds').split(',').map((item) => BigInt(item.trim())) : DEFAULT_SEEDS;
const mc = options.get('mc') ?? '1.21 WD';
const dump = makeDump(resolve(options.get('dump') ?? join(ROOT, '..', 'cubiomes', 'build', 'cubiomes-dump')));
const report = { mc, seeds: seeds.map(String) };

report.random = compareRandom(dump, seeds, 16);
printTable('random number generators (deepslate 0.24.0 vs cubiomes e61f905)', report.random);

report.noise = compareNoise(dump, seeds, 24);
printTable('noise samples from an explicit xoroshiro state (explicit test parameters)', report.noise);

report.climate = compareClimate(dump, seeds, mc, 200);
printTable('named climate noises, seed and name hashing included (parameters taken from cubiomes)', report.climate);

if (options.has('selftest')) {
  const file = selfTestFile(dump, seeds, mc);
  const result = compareBiomes(dump, file, mc);
  report.biome_selftest = result.rows;
  printTable('biome comparison self-test: about 90% expected, every tenth quart is perturbed on purpose', result.rows);
}

if (options.has('biomes')) {
  const file = JSON.parse(readFileSync(resolve(options.get('biomes')), 'utf8'));
  if (file.meta?.pack?.kind !== 'external') {
    throw new Error('biome comparison needs a biomes.json generated from a vanilla data pack (--pack DIR), not the synthetic pack');
  }
  const result = compareBiomes(dump, file, mc);
  report.biomes = result.rows;
  printTable('biome ids, deepslate vs cubiomes at the same quart positions', result.rows);
  process.stdout.write('\nmost frequent disagreements\n');
  for (const [pair, count] of result.worst) {
    process.stdout.write(`  ${count}  ${pair}\n`);
  }
  report.biome_disagreements = result.worst;
} else {
  process.stdout.write(
    '\nbiome ids: not compared. deepslate has no climate parameter list and no overworld density functions without game data files;\npass --biomes FILE made by generate.mjs --pack DIR with a developer-supplied data pack and --biome-list\n',
  );
}

if (options.has('report')) {
  writeFileSync(resolve(options.get('report')), `${stringify(report)}\n`);
}
