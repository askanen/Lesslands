import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { basename, join, relative, resolve, sep } from 'node:path';
import { ds } from './deepslate.mjs';
import { ROOT } from './format.mjs';

const { Identifier, MultiNoiseBiomeSource, WorldgenRegistries } = ds;

export const SYNTHETIC_DIR = join(ROOT, 'fixtures', 'synthetic-pack');
export const SYNTHETIC_BIOMES = join(ROOT, 'fixtures', 'synthetic-biomes.json');
export const SYNTHETIC_SETTINGS = 'lesslands_test:synthetic';

const KINDS = [
  ['noise', WorldgenRegistries.NOISE],
  ['density_function', WorldgenRegistries.DENSITY_FUNCTION],
  ['noise_settings', WorldgenRegistries.NOISE_SETTINGS],
];

function jsonFiles(dir) {
  if (!existsSync(dir)) {
    return [];
  }
  const out = [];
  for (const entry of readdirSync(dir).sort()) {
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) {
      out.push(...jsonFiles(path));
    } else if (entry.endsWith('.json')) {
      out.push(path);
    }
  }
  return out;
}

export function loadPack(packDir) {
  const dataDir = join(packDir, 'data');
  if (!existsSync(dataDir)) {
    throw new Error(`no data directory in the data pack at ${basename(packDir)}`);
  }
  const counts = {};
  for (const [kind, registry] of KINDS) {
    registry.clear();
    counts[kind] = 0;
    for (const namespace of readdirSync(dataDir).sort()) {
      const kindDir = join(dataDir, namespace, 'worldgen', kind);
      for (const file of jsonFiles(kindDir)) {
        const path = relative(kindDir, file).slice(0, -'.json'.length).split(sep).join('/');
        const json = JSON.parse(readFileSync(file, 'utf8'));
        registry.register(Identifier.parse(`${namespace}:${path}`), () => registry.parse(json));
        counts[kind] += 1;
      }
    }
  }
  return counts;
}

export function loadBiomeSource(listFile) {
  const json = JSON.parse(readFileSync(listFile, 'utf8'));
  if (!Array.isArray(json.biomes)) {
    throw new Error('the biome list must be an object with a "biomes" array of {biome, parameters}');
  }
  return { source: MultiNoiseBiomeSource.fromJson(json), count: json.biomes.length };
}

export function openContext({ pack, biomeList, noiseSettings }) {
  const synthetic = pack === undefined || pack === 'synthetic';
  const packDir = synthetic ? SYNTHETIC_DIR : resolve(pack);
  const listFile = biomeList ? resolve(biomeList) : synthetic ? SYNTHETIC_BIOMES : undefined;
  const settingsId = noiseSettings ?? (synthetic ? SYNTHETIC_SETTINGS : 'minecraft:overworld');

  const counts = loadPack(packDir);
  const settings = WorldgenRegistries.NOISE_SETTINGS.getOrThrow(Identifier.parse(settingsId));
  const biomes = listFile ? loadBiomeSource(listFile) : undefined;

  return {
    settings,
    biomeSource: biomes?.source,
    description: {
      kind: synthetic ? 'synthetic' : 'external',
      name: synthetic ? 'lesslands-synthetic-1' : basename(packDir),
      licence: synthetic ? 'AGPL-3.0-or-later, written for Lesslands, not derived from any game data' : 'supplied by the developer, not redistributed',
      noise_settings: settingsId,
      files: counts,
      biome_list: listFile ? { file: basename(listFile), entries: biomes.count } : null,
    },
  };
}
