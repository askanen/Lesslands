import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

const USAGE = `usage: node compare.mjs --bds DIR (--deepslate DIR | --bds-b DIR) [--report FILE] [--top N]

  --bds DIR        bds_<seed>.json files written by the bds-golden tool
  --deepslate DIR  biomes.json and height.json written by tools/oracles/deepslate/generate.mjs
  --bds-b DIR      a second set of BDS summaries (BDS against itself)
  --report FILE    write the numbers as JSON
  --top N          confusions listed (default 15)
  --label TEXT     what the reference is (data version, biome list), copied into the report
`;

function parseArgs(argv) {
  const options = new Map();
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (!arg.startsWith('--')) {
      throw new Error(`unexpected argument ${arg}`);
    }
    if (arg === '--help') {
      options.set('help', true);
      continue;
    }
    i += 1;
    if (i >= argv.length) {
      throw new Error(`missing value for ${arg}`);
    }
    options.set(arg.slice(2), argv[i]);
  }
  return options;
}

const FROZEN_OCEANS = new Set(['frozen_ocean', 'deep_frozen_ocean', 'legacy_frozen_ocean']);

function readJson(path) {
  return JSON.parse(readFileSync(path, 'utf8'));
}

function key(seed, cx, cz) {
  return `${seed}:${cx}:${cz}`;
}

function strip(name) {
  return name.startsWith('minecraft:') ? name.slice('minecraft:'.length) : name;
}

function loadBds(dir) {
  const files = readdirSync(dir).filter((name) => /^bds_-?\d+\.json$/.test(name));
  if (files.length === 0) {
    throw new Error(`no bds_<seed>.json in ${dir}`);
  }
  const chunks = new Map();
  const metas = {};
  for (const file of files) {
    const data = readJson(join(dir, file));
    const biome = (i) => data.biome_palette[i];
    const block = (i) => data.block_palette[i];
    metas[data.seed] = data.meta;
    for (const c of data.chunks) {
      const levels = {};
      for (const [qy, row] of Object.entries(c.levels)) {
        levels[qy] = row.map(biome);
      }
      chunks.set(key(data.seed, c.cx, c.cz), {
        finalized: c.finalized,
        height: c.height,
        top: c.top.map(block),
        cover: c.cover ? c.cover.map(block) : null,
        wet: c.wet ?? null,
        levels,
        surface: c.surface.map(biome),
        runs: c.runs ? c.runs.map((run) => run.map((v, i) => (i % 2 === 1 ? biome(v) : v))) : null,
        stride: data.stride,
      });
    }
  }
  return { chunks, metas };
}

function loadDeepslate(dir) {
  const biomes = readJson(join(dir, 'biomes.json'));
  const height = existsSync(join(dir, 'height.json')) ? readJson(join(dir, 'height.json')) : null;
  const chunks = new Map();
  const name = (i) => strip(biomes.palette[i]);
  for (const s of biomes.seeds) {
    for (const c of s.chunks) {
      const levels = {};
      for (const [qy, row] of Object.entries(c.levels)) {
        levels[qy] = row.map(name);
      }
      chunks.set(key(s.seed, c.cx, c.cz), { levels, surface: c.surface.biomes.map(name), surfaceY: c.surface.y });
    }
  }
  height?.seeds.forEach((s) => {
    s.heights.forEach((row, i) => {
      const [cx, cz] = height.chunks[i];
      const entry = chunks.get(key(s.seed, cx, cz));
      if (entry) {
        entry.height = row;
        entry.stride = height.stride;
      }
    });
  });
  return { chunks, meta: { biomes: biomes.meta, height: height?.meta } };
}

function runAt(run, qy) {
  let found = null;
  for (let i = 0; i < run.length; i += 2) {
    if (run[i] <= qy) {
      found = run[i + 1];
    }
  }
  return found;
}

class Tally {
  constructor() {
    this.total = 0;
    this.same = 0;
    this.pairs = new Map();
  }

  add(expected, actual) {
    this.total += 1;
    if (expected === actual) {
      this.same += 1;
      return;
    }
    const k = `${expected} -> ${actual}`;
    this.pairs.set(k, (this.pairs.get(k) ?? 0) + 1);
  }

  result(top) {
    return {
      total: this.total,
      agree: this.same,
      percent: this.total ? Number(((100 * this.same) / this.total).toFixed(2)) : null,
      confusions: [...this.pairs.entries()]
        .sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1))
        .slice(0, top)
        .map(([pair, count]) => ({ pair, count })),
    };
  }
}

class Heights {
  constructor() {
    this.deltas = [];
  }

  add(delta) {
    this.deltas.push(delta);
  }

  result() {
    const d = [...this.deltas].sort((a, b) => a - b);
    const n = d.length;
    if (n === 0) {
      return { columns: 0 };
    }
    const pct = (p) => d[Math.min(n - 1, Math.floor((p / 100) * n))];
    const within = (k) => Number(((100 * d.filter((v) => Math.abs(v) <= k).length) / n).toFixed(2));
    const counts = new Map();
    const bucket = (v) => {
      if (v < -32) return '< -32';
      if (v < -16) return '-32..-17';
      if (v < -8) return '-16..-9';
      if (v > 32) return '> 32';
      if (v > 16) return '17..32';
      if (v > 8) return '9..16';
      return String(v);
    };
    const order = ['< -32', '-32..-17', '-16..-9', ...Array.from({ length: 17 }, (_, i) => String(i - 8)), '9..16', '17..32', '> 32'];
    for (const v of d) {
      counts.set(bucket(v), (counts.get(bucket(v)) ?? 0) + 1);
    }
    const histogram = order.map((label) => [label, counts.get(label) ?? 0]);
    return {
      columns: n,
      exact_percent: within(0),
      within_1_percent: within(1),
      within_2_percent: within(2),
      within_4_percent: within(4),
      within_8_percent: within(8),
      mean: Number((d.reduce((a, b) => a + b, 0) / n).toFixed(3)),
      median: pct(50),
      p1: pct(1),
      p5: pct(5),
      p95: pct(95),
      p99: pct(99),
      histogram,
    };
  }
}

function compare(a, b, top, labels) {
  const levels = new Map();
  const overall = new Tally();
  const surface = new Tally();
  const surfaceAtA = new Tally();
  const heights = {
    all: new Heights(),
    dry: new Heights(),
    wet: new Heights(),
    dry_same_surface_biome: new Heights(),
    outside_frozen_oceans: new Heights(),
  };
  const outliers = new Map();
  let chunks = 0;
  let missing = 0;
  let nullHeights = 0;
  for (const [k, bc] of b.chunks) {
    const ac = a.chunks.get(k);
    if (!ac) {
      missing += 1;
      continue;
    }
    chunks += 1;
    for (const [qy, row] of Object.entries(bc.levels)) {
      const expected = ac.levels[qy];
      if (!expected) {
        continue;
      }
      if (!levels.has(qy)) {
        levels.set(qy, new Tally());
      }
      row.forEach((name, i) => {
        levels.get(qy).add(expected[i], name);
        overall.add(expected[i], name);
      });
    }
    bc.surface.forEach((name, i) => surface.add(ac.surface[i], name));
    if (bc.runs && ac.surfaceY) {
      bc.runs.forEach((run, i) => {
        const y = ac.surfaceY[i];
        surfaceAtA.add(ac.surface[i], runAt(run, (y ?? -64) >> 2));
      });
    }
    if (!ac.height || ac.stride !== bc.stride) {
      continue;
    }
    const perRow = 16 / bc.stride;
    bc.height.forEach((h, i) => {
      const expected = ac.height[i];
      if (h === null || expected === null) {
        nullHeights += 1;
        return;
      }
      const delta = h - expected;
      heights.all.add(delta);
      const wet = bc.wet ? bc.wet[i] === 1 : false;
      (wet ? heights.wet : heights.dry).add(delta);
      const dx = (i % perRow) * bc.stride;
      const dz = Math.floor(i / perRow) * bc.stride;
      const quart = (dz >> 2) * 4 + (dx >> 2);
      if (!wet && bc.surface[quart] === ac.surface[quart]) {
        heights.dry_same_surface_biome.add(delta);
      }
      if (!FROZEN_OCEANS.has(ac.surface[quart]) && !FROZEN_OCEANS.has(bc.surface[quart])) {
        heights.outside_frozen_oceans.add(delta);
      }
      if (Math.abs(delta) > 8) {
        const label = `${delta > 0 ? 'above' : 'below'} ${bc.top[i]}${bc.cover && bc.cover[i] !== bc.top[i] ? ` under ${bc.cover[i]}` : ''}`;
        outliers.set(label, (outliers.get(label) ?? 0) + 1);
      }
    });
  }
  return {
    reference: labels[0],
    candidate: labels[1],
    chunks,
    chunks_missing_in_reference: missing,
    biomes: {
      overall_levels: overall.result(top),
      levels: Object.fromEntries([...levels.entries()].map(([qy, t]) => [qy, t.result(top)])),
      surface_own_heights: surface.result(top),
      surface_at_reference_height: surfaceAtA.total ? surfaceAtA.result(top) : null,
    },
    heights: {
      null_columns_skipped: nullHeights,
      ...Object.fromEntries(Object.entries(heights).map(([name, h]) => [name, h.result()])),
      outliers_over_8: [...outliers.entries()]
        .sort((x, y) => y[1] - x[1])
        .slice(0, top)
        .map(([what, count]) => ({ what, count })),
    },
  };
}

function print(report) {
  const b = report.biomes;
  const line = (label, t) => `${label}: ${t.percent}% of ${t.total}`;
  process.stdout.write(`${report.candidate} against ${report.reference}, ${report.chunks} chunks\n`);
  process.stdout.write(`biomes ${line('levels', b.overall_levels)}\n`);
  for (const [qy, t] of Object.entries(b.levels)) {
    process.stdout.write(`  ${line(`qy ${qy}`, t)}\n`);
  }
  process.stdout.write(`  ${line('surface (own heights)', b.surface_own_heights)}\n`);
  if (b.surface_at_reference_height) {
    process.stdout.write(`  ${line('surface (reference height)', b.surface_at_reference_height)}\n`);
  }
  for (const c of b.overall_levels.confusions.slice(0, 8)) {
    process.stdout.write(`    ${c.count} ${c.pair}\n`);
  }
  for (const [name, h] of Object.entries(report.heights)) {
    if (h && h.columns) {
      process.stdout.write(
        `heights ${name}: ${h.columns} columns, exact ${h.exact_percent}%, |d|<=1 ${h.within_1_percent}%, <=4 ${h.within_4_percent}%, <=8 ${h.within_8_percent}%, median ${h.median}, p5 ${h.p5}, p95 ${h.p95}\n`,
      );
    }
  }
}

const options = parseArgs(process.argv.slice(2));
if (options.has('help') || !options.has('bds') || (!options.has('deepslate') && !options.has('bds-b'))) {
  process.stdout.write(USAGE);
  process.exit(options.has('help') ? 0 : 2);
}
const top = Number(options.get('top') ?? 15);
const bds = loadBds(resolve(options.get('bds')));
let report;
if (options.has('deepslate')) {
  const ds = loadDeepslate(resolve(options.get('deepslate')));
  report = compare(ds, bds, top, ['deepslate', 'bds']);
  report.meta = {
    generator: 'tools/oracles/bds-golden/compare.mjs',
    label: options.get('label') ?? null,
    deepslate: {
      oracle_version: ds.meta.biomes.oracle_version,
      pack: ds.meta.biomes.pack,
      height_definition: ds.meta.height?.definition ?? null,
    },
    bds: Object.fromEntries(Object.entries(bds.metas).map(([seed, m]) => [seed, { timing: m.timing, not_finalized: m.not_finalized, quarts: m.quarts }])),
  };
} else {
  const other = loadBds(resolve(options.get('bds-b')));
  report = compare(other, bds, top, ['bds-b', 'bds']);
  report.meta = {
    generator: 'tools/oracles/bds-golden/compare.mjs',
    label: options.get('label') ?? null,
    bds: Object.fromEntries(Object.entries(bds.metas).map(([seed, m]) => [seed, { timing: m.timing, level_dat: m.level_dat }])),
    bds_b: Object.fromEntries(Object.entries(other.metas).map(([seed, m]) => [seed, { timing: m.timing, level_dat: m.level_dat }])),
  };
}
print(report);
if (options.has('report')) {
  const path = resolve(options.get('report'));
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, `${JSON.stringify(report, null, 1)}\n`);
}
