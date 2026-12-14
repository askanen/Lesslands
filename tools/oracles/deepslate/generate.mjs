import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { climateVectors } from './lib/climate.mjs';
import { writeJson } from './lib/format.mjs';
import { noiseVectors } from './lib/noise.mjs';
import { openContext } from './lib/pack.mjs';
import { DEFAULT_SEEDS, randomVectors } from './lib/random.mjs';
import { biomeVectors, heightVectors, routerVectors, terrainVectors } from './lib/worldgen.mjs';

const USAGE = `usage: node generate.mjs --out DIR [options]

  --sections LIST      rng,noise,climate,router,biomes,height,terrain (default: all but terrain)
  --seeds LIST         comma-separated signed 64-bit seeds
  --grid N --step S    N x N chunk grid with spacing S chunks, centred on the origin (default 20 and 16)
  --chunk-list FILE    JSON array of [cx, cz] instead of the grid
  --pack synthetic|DIR data pack root holding data/<namespace>/worldgen (default: synthetic)
  --noise-settings ID  noise settings id (default: lesslands_test:synthetic, else minecraft:overworld)
  --biome-list FILE    explicit multi-noise list {"biomes":[{"biome","parameters"}]} (default: synthetic list)
  --qy LIST            quart y levels for biome vectors (default 15,-8,40)
  --height-stride N    column spacing in blocks, divides 16 (default 4)
  --rng-count N        values per random sequence (default 16)
  --noise-points N     sample points per noise case (default 24)
  --router-points N    random router sample points (default 64)
  --sample             small preset for committed samples
`;

function parseArgs(argv) {
  const options = new Map();
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (!arg.startsWith('--')) {
      throw new Error(`unexpected argument ${arg}`);
    }
    const name = arg.slice(2);
    if (name === 'sample' || name === 'help') {
      options.set(name, true);
    } else {
      i += 1;
      if (i >= argv.length) {
        throw new Error(`missing value for ${arg}`);
      }
      options.set(name, argv[i]);
    }
  }
  return options;
}

function gridChunks(grid, step) {
  const chunks = [];
  const half = Math.floor(grid / 2);
  for (let j = 0; j < grid; j += 1) {
    for (let i = 0; i < grid; i += 1) {
      chunks.push([(i - half) * step, (j - half) * step]);
    }
  }
  return chunks;
}

function list(value, convert) {
  return value.split(',').map((item) => convert(item.trim()));
}

const options = parseArgs(process.argv.slice(2));
if (options.has('help') || !options.has('out')) {
  process.stdout.write(USAGE);
  process.exit(options.has('help') ? 0 : 2);
}

const sample = options.has('sample');
const out = resolve(options.get('out'));
const sections = options.has('sections')
  ? list(options.get('sections'), String)
  : ['rng', 'noise', 'climate', 'router', 'biomes', 'height'];
const seeds = options.has('seeds')
  ? list(options.get('seeds'), BigInt)
  : sample
    ? DEFAULT_SEEDS.slice(0, 2)
    : DEFAULT_SEEDS;
const chunks = options.has('chunk-list')
  ? JSON.parse(readFileSync(resolve(options.get('chunk-list')), 'utf8'))
  : gridChunks(Number(options.get('grid') ?? (sample ? 3 : 20)), Number(options.get('step') ?? (sample ? 5 : 16)));
const levels = options.has('qy') ? list(options.get('qy'), Number) : sample ? [15, -8] : [15, -8, 40];
const stride = Number(options.get('height-stride') ?? 4);
const rngCount = Number(options.get('rng-count') ?? (sample ? 8 : 16));
const noisePoints = Number(options.get('noise-points') ?? (sample ? 10 : 24));
const routerPoints = Number(options.get('router-points') ?? (sample ? 12 : 64));

const needsPack = sections.some((name) => ['router', 'biomes', 'height', 'terrain'].includes(name));
const context = needsPack
  ? openContext({
      pack: options.get('pack'),
      biomeList: options.get('biome-list'),
      noiseSettings: options.get('noise-settings'),
    })
  : undefined;

function settingsJson() {
  const id = options.get('noise-settings') ?? 'minecraft:overworld';
  const [namespace, path] = id.includes(':') ? id.split(':') : ['minecraft', id];
  return JSON.parse(readFileSync(join(resolve(options.get('pack')), 'data', namespace, 'worldgen', 'noise_settings', `${path}.json`), 'utf8'));
}

const writers = {
  rng: () => randomVectors(seeds, rngCount, sample),
  noise: () => noiseVectors(seeds, noisePoints),
  climate: () => climateVectors(seeds, noisePoints),
  router: () => routerVectors(context, seeds, routerPoints),
  biomes: () => biomeVectors(context, seeds, chunks, levels),
  height: () => heightVectors(context, seeds, chunks, stride),
  terrain: () => terrainVectors(context, seeds, settingsJson(), routerPoints),
};

for (const name of sections) {
  if (!(name in writers)) {
    throw new Error(`unknown section ${name}`);
  }
  const started = Date.now();
  const vectors = writers[name]();
  const path = join(out, `${name}.json`);
  writeJson(path, vectors);
  process.stdout.write(`${name}: ${path} (${((Date.now() - started) / 1000).toFixed(1)} s)\n`);
}
