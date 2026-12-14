import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');

export function readPackage(name) {
  return JSON.parse(readFileSync(join(ROOT, 'node_modules', name, 'package.json'), 'utf8'));
}

export function stringify(value) {
  return JSON.stringify(value, (key, item) => {
    if (typeof item === 'bigint') {
      return item.toString();
    }
    if (typeof item === 'number' && !Number.isFinite(item)) {
      throw new Error('non-finite number in output');
    }
    return item;
  });
}

export function writeJson(path, object) {
  mkdirSync(dirname(path), { recursive: true });
  const lines = Object.entries(object).map(([key, value]) => `  ${JSON.stringify(key)}: ${stringify(value)}`);
  writeFileSync(path, `{\n${lines.join(',\n')}\n}\n`);
}

const FORMATS = {
  'deepslate-0.24': {
    java_format:
      'Java Edition 1.21.x data pack format, up to about 1.21.8 (deepslate 0.24.0 predates preliminary_surface_level, added in 0.25.0)',
    precision: 'float64, except cubic splines which deepslate evaluates in float32',
  },
  deepslate: {
    java_format:
      'Java Edition 26.3 data pack format: fBm noise definitions, cache, interpolated with cell sizes, gradient, lerp, interval_select, aquifers and ore veins outside the router',
    precision:
      'float64, except cubic splines (float32 constants and arithmetic, coordinate kept in float64) and the lerp of the lerp function and of old_blended_noise (float32); Java 26.3 evaluates density functions and noises in single precision, deepslate does not',
  },
};

export function makeMeta(kind, extra = {}, packageName = 'deepslate-0.24') {
  const deepslate = readPackage(packageName);
  return {
    kind,
    generator: 'tools/oracles/deepslate/generate.mjs',
    oracle: 'deepslate',
    oracle_version: deepslate.version,
    oracle_licence: deepslate.license,
    oracle_source: 'npm package deepslate, repository github.com/misode/deepslate',
    dependencies: Object.fromEntries(
      ['gl-matrix', 'md5', 'pako'].map((name) => {
        const pkg = readPackage(name);
        return [name, `${pkg.version} ${typeof pkg.license === 'string' ? pkg.license : JSON.stringify(pkg.license)}`];
      }),
    ),
    ...FORMATS[packageName],
    node: process.version,
    ...extra,
  };
}
