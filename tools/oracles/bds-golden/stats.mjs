import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const usage = "usage: node stats.mjs --bds DIR --lesslands DIR [--label TEXT] [--report FILE] [--min-columns N]";

function parseArgs(argv) {
  const out = { minColumns: 60 };
  for (let i = 0; i < argv.length; i += 2) {
    const [flag, value] = [argv[i], argv[i + 1]];
    if (value === undefined) throw new Error(usage);
    if (flag === "--bds") out.bds = value;
    else if (flag === "--lesslands") out.lesslands = value;
    else if (flag === "--label") out.label = value;
    else if (flag === "--report") out.report = value;
    else if (flag === "--min-columns") out.minColumns = Number(value);
    else throw new Error(usage);
  }
  if (!out.bds || !out.lesslands) throw new Error(usage);
  return out;
}

function load(dir, prefix) {
  const files = new Map();
  for (const name of readdirSync(dir)) {
    const m = name.match(new RegExp(`^${prefix}_(-?\\d+)\\.json$`));
    if (m) files.set(m[1], JSON.parse(readFileSync(join(dir, name), "utf8")));
  }
  return files;
}

const pct = (a, b) => (b === 0 ? null : Math.round((10000 * a) / b) / 100);
const add = (map, key, n = 1) => map.set(key, (map.get(key) ?? 0) + n);

function sectionTotals(file, chunk, sections, floor) {
  const names = file.block_palette;
  (chunk.bands ?? []).forEach((row, s) => {
    sections[s] ??= new Map();
    for (let i = 0; i < row.length; i += 2) add(sections[s], names[row[i]], row[i + 1]);
  });
  (chunk.floor ?? []).forEach((v, i) => (floor[i] = (floor[i] ?? 0) + v));
}

function distribution(map) {
  const total = [...map.values()].reduce((a, b) => a + b, 0);
  return { total, share: new Map([...map].map(([k, v]) => [k, v / total])) };
}

function overlap(a, b) {
  let sum = 0;
  for (const [k, v] of a.share) sum += Math.min(v, b.share.get(k) ?? 0);
  return sum;
}

function top(dist, n) {
  return [...dist.share]
    .sort((x, y) => y[1] - x[1])
    .slice(0, n)
    .map(([k, v]) => `${k} ${Math.round(v * 100)}`);
}

const args = parseArgs(process.argv.slice(2));
const bds = load(args.bds, "bds");
const mine = load(args.lesslands, "lesslands");
const stats = {
  columns: 0,
  bothHeights: 0,
  heightExact: 0,
  heightWithin1: 0,
  topSame: 0,
  topSameAtSameHeight: 0,
  sameHeight: 0,
};
const perBiome = new Map();
const sectionsB = [];
const sectionsL = [];
const floorB = [];
const floorL = [];
let chunks = 0;
for (const [seed, b] of bds) {
  const l = mine.get(seed);
  if (!l) continue;
  const index = new Map(l.chunks.map((c) => [`${c.cx},${c.cz}`, c]));
  for (const cb of b.chunks) {
    const cl = index.get(`${cb.cx},${cb.cz}`);
    if (!cl) continue;
    chunks++;
    sectionTotals(b, cb, sectionsB, floorB);
    sectionTotals(l, cl, sectionsL, floorL);
    cb.height.forEach((hb, i) => {
      const hl = cl.height[i];
      stats.columns++;
      const tb = b.block_palette[cb.top[i]];
      const tl = l.block_palette[cl.top[i]];
      if (hb !== null && hl !== null) {
        stats.bothHeights++;
        if (hb === hl) stats.heightExact++;
        if (Math.abs(hb - hl) <= 1) stats.heightWithin1++;
        if (tb === tl) stats.topSame++;
        if (hb === hl) {
          stats.sameHeight++;
          if (tb === tl) stats.topSameAtSameHeight++;
        }
      }
      const biome = b.biome_palette[cb.surface[i]];
      if (!perBiome.has(biome)) perBiome.set(biome, { b: new Map(), l: new Map(), same: 0, n: 0 });
      const e = perBiome.get(biome);
      add(e.b, tb);
      add(e.l, tl);
      e.n++;
      if (tb === tl) e.same++;
    });
  }
}

const biomes = [...perBiome]
  .filter(([, e]) => e.n >= args.minColumns)
  .sort((x, y) => y[1].n - x[1].n)
  .map(([biome, e]) => {
    const db = distribution(e.b);
    const dl = distribution(e.l);
    return {
      biome,
      columns: e.n,
      top_same: pct(e.same, e.n),
      distribution_overlap: Math.round(overlap(db, dl) * 1000) / 10,
      bds: top(db, 5),
      lesslands: top(dl, 5),
    };
  });
let weighted = 0;
let weight = 0;
for (const [, e] of perBiome) {
  weighted += overlap(distribution(e.b), distribution(e.l)) * e.n;
  weight += e.n;
}

const volume = chunks * 4096;
const tracked = ["air@under", "water@under", "lava@under", "water", "lava", "bedrock", "deepslate", "stone", "tuff", "granite", "copper_ore", "raw_copper_block", "deepslate_iron_ore", "raw_iron_block", "packed_ice", "sulfur", "cinnabar"];
const sections = sectionsB.map((mb, s) => {
  const ml = sectionsL[s] ?? new Map();
  const row = { y: -64 + 16 * s };
  for (const name of tracked) {
    const vb = mb.get(name) ?? 0;
    const vl = ml.get(name) ?? 0;
    if (vb || vl) row[name] = [pct(vb, volume), pct(vl, volume)];
  }
  return row;
});
const sum = (sections, name) => sections.reduce((a, m) => a + (m?.get(name) ?? 0), 0);
const fluids = {};
for (const name of ["air@under", "water@under", "lava@under", "water", "lava"]) {
  fluids[name] = { bds: sum(sectionsB, name), lesslands: sum(sectionsL, name) };
}
const columnsPerChunk = 256;
const floor = floorB.map((v, i) => ({
  y: -64 + i,
  bds: Math.round((1000 * v) / (chunks * columnsPerChunk)) / 1000,
  lesslands: Math.round((1000 * (floorL[i] ?? 0)) / (chunks * columnsPerChunk)) / 1000,
}));

const report = {
  label: args.label ?? "",
  chunks,
  columns: stats.columns,
  height_exact: pct(stats.heightExact, stats.bothHeights),
  height_within_1: pct(stats.heightWithin1, stats.bothHeights),
  top_block_same: pct(stats.topSame, stats.bothHeights),
  top_block_same_at_same_height: pct(stats.topSameAtSameHeight, stats.sameHeight),
  top_distribution_overlap: Math.round((weighted / weight) * 1000) / 10,
  biomes,
  fluids,
  floor,
  sections_percent_of_volume: sections,
  note: "bds and lesslands per section: [bds %, lesslands %] of all blocks in the section over every probed chunk; @under = below the terrain height of its column; top_distribution_overlap = sum over blocks of min(share bds, share lesslands) per surface biome, weighted by columns",
};

if (args.report) writeFileSync(args.report, JSON.stringify(report, null, 1) + "\n");
console.log(`${report.label} chunks ${chunks}, columns ${stats.columns}`);
console.log(`height exact ${report.height_exact} %, within 1 ${report.height_within_1} %`);
console.log(`top block same ${report.top_block_same} % (at same height ${report.top_block_same_at_same_height} %), distribution overlap ${report.top_distribution_overlap} %`);
for (const b of biomes) console.log(`  ${b.biome} (${b.columns}): same ${b.top_same} %, overlap ${b.distribution_overlap} % | bds ${b.bds.join(", ")} | lesslands ${b.lesslands.join(", ")}`);
for (const [k, v] of Object.entries(fluids)) console.log(`${k}: bds ${v.bds}, lesslands ${v.lesslands}`);
console.log("floor:", floor.map((f) => `${f.y}: ${f.bds}/${f.lesslands}`).join(", "));
for (const s of sections) {
  const parts = Object.entries(s)
    .filter(([k]) => k !== "y")
    .map(([k, [vb, vl]]) => `${k} ${vb}/${vl}`);
  console.log(`  y ${s.y}: ${parts.join(", ")}`);
}
