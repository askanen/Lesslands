const MASK = (1n << 64n) - 1n;

export class SplitMix64 {
  constructor(seed) {
    this.state = BigInt.asUintN(64, seed);
  }

  next() {
    this.state = (this.state + 0x9e3779b97f4a7c15n) & MASK;
    let z = this.state;
    z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & MASK;
    z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & MASK;
    return (z ^ (z >> 31n)) & MASK;
  }

  below(bound) {
    return Number(this.next() % BigInt(bound));
  }
}

export function scatter(seed, count, { xz = 3000, yMin = -64, yMax = 320 } = {}) {
  const rng = new SplitMix64(seed);
  const points = [];
  for (let i = 0; i < count; i += 1) {
    const x = (rng.below(xz * 32 + 1) - xz * 16) / 16;
    const y = (rng.below((yMax - yMin) * 16 + 1) + yMin * 16) / 16;
    const z = (rng.below(xz * 32 + 1) - xz * 16) / 16;
    points.push([x, y, z]);
  }
  return points;
}

export function integerPoints(seed, count, { xz = 3000, yMin = -64, yMax = 320 } = {}) {
  const rng = new SplitMix64(seed);
  const points = [];
  for (let i = 0; i < count; i += 1) {
    points.push([rng.below(xz * 2 + 1) - xz, rng.below(yMax - yMin + 1) + yMin, rng.below(xz * 2 + 1) - xz]);
  }
  return points;
}
