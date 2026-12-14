import { ds, isLegacy, PACKAGE } from './deepslate.mjs';
import { makeMeta } from './format.mjs';
import { integerPoints } from './points.mjs';

const { RandomState } = ds;

const LEGACY_ROUTER_FIELDS = [
  ['barrier', 'barrier'],
  ['fluid_level_floodedness', 'fluidLevelFloodedness'],
  ['fluid_level_spread', 'fluidLevelSpread'],
  ['lava', 'lava'],
  ['temperature', 'temperature'],
  ['vegetation', 'vegetation'],
  ['continents', 'continents'],
  ['erosion', 'erosion'],
  ['depth', 'depth'],
  ['ridges', 'ridges'],
  ['initial_density_without_jaggedness', 'initialDensityWithoutJaggedness'],
  ['final_density', 'finalDensity'],
  ['vein_toggle', 'veinToggle'],
  ['vein_ridged', 'veinRidged'],
  ['vein_gap', 'veinGap'],
];

const CURRENT_ROUTER_FIELDS = [
  ['temperature', 'temperature'],
  ['vegetation', 'vegetation'],
  ['continents', 'continents'],
  ['erosion', 'erosion'],
  ['depth', 'depth'],
  ['ridges', 'ridges'],
  ['final_density', 'finalDensity'],
];

const ROUTER_FIELDS = isLegacy ? LEGACY_ROUTER_FIELDS : CURRENT_ROUTER_FIELDS;

function packMeta(context, kind, extra) {
  return makeMeta(kind, { pack: context.description, ...extra }, PACKAGE);
}

function evaluate(fn, x, y, z) {
  return fn.compute({ x, y, z });
}

function routerPoints(settings, count) {
  const minY = settings.noise.minY;
  const maxY = minY + settings.noise.height - 1;
  const column = [];
  for (let y = minY; y <= maxY; y += 16) {
    column.push([0, y, 0]);
    column.push([-37, y, 211]);
  }
  const row = [];
  for (let x = -512; x <= 512; x += 64) {
    row.push([x, 64, 96]);
  }
  return [...column, ...row, ...integerPoints(0x726f7574n, count, { yMin: minY, yMax: maxY })];
}

export function routerVectors(context, seeds, pointCount = 64) {
  const points = routerPoints(context.settings, pointCount);
  const perSeed = seeds.map((seed) => {
    const state = new RandomState(context.settings, seed);
    const fields = {};
    for (const [name, property] of ROUTER_FIELDS) {
      fields[name] = points.map(([x, y, z]) => evaluate(state.router[property], x, y, z));
    }
    return { seed, fields };
  });
  return {
    meta: packMeta(context, 'router', {
      note: isLegacy
        ? 'values at block coordinates; final_density and any interpolated function use deepslate cell interpolation with the cell size of the noise settings'
        : 'values at block coordinates; interpolated functions use deepslate cell interpolation with their own cell_size_xz and cell_size_y',
    }),
    noise: isLegacy
      ? {
          min_y: context.settings.noise.minY,
          height: context.settings.noise.height,
          size_horizontal: context.settings.noise.xzSize,
          size_vertical: context.settings.noise.ySize,
        }
      : { min_y: context.settings.noise.minY, height: context.settings.noise.height },
    points,
    seeds: perSeed,
  };
}

export function topSolid(settings, finalDensity, x, z) {
  const minY = settings.noise.minY;
  for (let y = minY + settings.noise.height - 1; y >= minY; y -= 1) {
    if (evaluate(finalDensity, x, y, z) > 0) {
      return y;
    }
  }
  return null;
}

export function heightVectors(context, seeds, chunks, stride = 4) {
  if (16 % stride !== 0) {
    throw new Error('height stride must divide 16');
  }
  const perSeed = seeds.map((seed) => {
    const rows = chunks.map(([cx, cz]) => {
      const state = new RandomState(context.settings, seed);
      const heights = [];
      for (let dz = 0; dz < 16; dz += stride) {
        for (let dx = 0; dx < 16; dx += stride) {
          heights.push(topSolid(context.settings, state.router.finalDensity, cx * 16 + dx, cz * 16 + dz));
        }
      }
      return heights;
    });
    return { seed, heights: rows };
  });
  return {
    meta: packMeta(context, 'height', {
      definition:
        'highest y with final_density > 0 scanning down from the top of the noise range, no aquifer, no carver, no surface rule, no features; null when the column has no solid block',
      layout: 'index = (dz / stride) * (16 / stride) + (dx / stride), block x = cx * 16 + dx, block z = cz * 16 + dz',
    }),
    stride,
    chunks,
    seeds: perSeed,
  };
}

function quantized(target) {
  return [target.temperature, target.humidity, target.continentalness, target.erosion, target.depth, target.weirdness].map((value) =>
    Math.trunc(value * 10000),
  );
}

export function biomeVectors(context, seeds, chunks, levels = [15, -8, 40]) {
  if (!context.biomeSource) {
    throw new Error('no biome list: pass --biome-list with an explicit multi-noise parameter list');
  }
  const settings = context.settings;
  const palette = [];
  const indexOf = (name) => {
    let index = palette.indexOf(name);
    if (index < 0) {
      index = palette.length;
      palette.push(name);
    }
    return index;
  };
  const biomeAt = (qx, qy, qz, state) => indexOf(context.biomeSource.getBiome(qx, qy, qz, state.sampler).toString());
  const perSeed = seeds.map((seed) => {
    const rows = chunks.map(([cx, cz]) => {
      const state = new RandomState(settings, seed);
      const byLevel = {};
      for (const qy of levels) {
        const names = [];
        for (let dz = 0; dz < 4; dz += 1) {
          for (let dx = 0; dx < 4; dx += 1) {
            names.push(biomeAt(cx * 4 + dx, qy, cz * 4 + dz, state));
          }
        }
        byLevel[qy] = names;
      }
      const climate = [];
      const surfaceY = [];
      const surfaceBiomes = [];
      for (let dz = 0; dz < 4; dz += 1) {
        for (let dx = 0; dx < 4; dx += 1) {
          const qx = cx * 4 + dx;
          const qz = cz * 4 + dz;
          const top = topSolid(settings, state.router.finalDensity, qx * 4, qz * 4);
          const qy = (top ?? settings.noise.minY) >> 2;
          surfaceY.push(top);
          surfaceBiomes.push(biomeAt(qx, qy, qz, state));
          climate.push(quantized(state.sampler.sample(qx, qy, qz)));
        }
      }
      return { cx, cz, levels: byLevel, surface: { y: surfaceY, biomes: surfaceBiomes, climate_quantized: climate } };
    });
    return { seed, chunks: rows };
  });
  return {
    meta: packMeta(context, 'biomes', {
      layout:
        'index = qz * 4 + qx within the chunk, quart coordinates qx = cx * 4 + i; level keys are quart y (block y >> 2); biome values are indices into palette',
      surface_definition:
        'biome at the quart column whose corner block is (4 qx, 4 qz), at quart y = (top solid block y) >> 2 as in the height file; climate_quantized is the target point (temperature, humidity, continentalness, erosion, depth, weirdness) there as trunc(value * 10000) in float64',
      quantization: 'deepslate searches the parameter list with unquantized float64 targets; climate_quantized is only informative',
    }),
    min_y: settings.noise.minY,
    levels,
    palette,
    seeds: perSeed,
  };
}

const TERRAIN_FIELDS = [
  ['barrier', (s) => s.aquifers?.barrier],
  ['fluid_level_floodedness', (s) => s.aquifers?.fluid_level_floodedness],
  ['fluid_level_spread', (s) => s.aquifers?.fluid_level_spread],
  ['lava', (s) => s.aquifers?.lava],
  ['exclusion', (s) => s.aquifers?.exclusion],
  ['copper_density', () => 'minecraft:overworld/ore_vein/copper_density'],
  ['iron_density', () => 'minecraft:overworld/ore_vein/iron_density'],
  ['richness', () => 'minecraft:overworld/ore_vein/richness'],
  ['gap', () => 'minecraft:overworld/ore_vein/gap'],
];

function terrainPoints(count) {
  const column = [];
  for (let y = -64; y < 64; y += 4) {
    column.push([5, y, -3]);
  }
  return [...column, ...integerPoints(0x7465727261696en, count, { yMin: -64, yMax: 64 })];
}

function quartColumns(count) {
  const out = [];
  for (let i = -8; i < 8; i += 1) {
    out.push([i * 4, 0]);
    out.push([0, i * 4]);
  }
  for (const [x, , z] of integerPoints(0x7073_6cn, count, { yMin: 0, yMax: 0 })) {
    out.push([Math.floor(x / 4) * 4, Math.floor(z / 4) * 4]);
  }
  return out;
}

export function terrainVectors(context, seeds, settingsJson, pointCount = 64) {
  if (isLegacy) {
    throw new Error('the terrain section needs DEEPSLATE=0.27');
  }
  const { DensityFunction } = ds;
  const points = terrainPoints(pointCount);
  const columns = quartColumns(pointCount);
  const first = new RandomState(context.settings, seeds[0]);
  const firstVisitor = first.createVisitor(false);
  for (const [name, yMin, yMax] of [['copper_density', 0, 49], ['iron_density', -60, -9]]) {
    const fn = DensityFunction.fromJson(TERRAIN_FIELDS.find(([n]) => n === name)[1](settingsJson)).mapAll(firstVisitor);
    let kept = 0;
    for (const p of integerPoints(0x7665696en + BigInt(yMin + 64), 40000, { xz: 4000, yMin, yMax })) {
      if (kept >= 48) break;
      if (evaluate(fn, ...p) > 0) {
        points.push(p);
        kept += 1;
      }
    }
  }
  const surfaceJson = settingsJson.aquifers?.surface_level;
  const perSeed = seeds.map((seed) => {
    const state = new RandomState(context.settings, seed);
    const visitor = state.createVisitor(false);
    const fields = {};
    for (const [name, pick] of TERRAIN_FIELDS) {
      const fn = DensityFunction.fromJson(pick(settingsJson)).mapAll(visitor);
      fields[name] = points.map(([x, y, z]) => evaluate(fn, x, y, z));
    }
    const surface = DensityFunction.fromJson(surfaceJson).mapAll(visitor);
    const surfaceLevel = columns.map(([x, z]) => evaluate(surface, x, 0, z));
    return { seed, fields, surface_level: surfaceLevel };
  });
  return {
    meta: packMeta(context, 'terrain', {
      note: 'aquifer density functions of the noise settings and the ore vein functions of the 26.3 material rule at block points; surface_level = aquifers.surface_level (find_top_surface) at quart-aligned columns, y 0',
    }),
    points,
    columns,
    seeds: perSeed,
  };
}
