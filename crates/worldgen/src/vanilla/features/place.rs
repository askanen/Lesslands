use lesslands_types::ChunkPos;
use lesslands_world::StateId;
use lesslands_world::chunk::{MAX_Y, MIN_Y};

use super::{
    Feature, Features, MAX_DEPTH, MAX_POSITIONS, ORDER, PLACED, Resolved, RuleTest, StateProvider,
    trees,
};
use crate::decorate::{Heightmap, Rule, View};
use crate::rng::Xoroshiro;
use crate::vanilla::placement::{
    Block, IntProvider, MAX_COUNT, Modifier, Predicate, Survive, cos, pick, sin,
};

pub type Pos = [i32; 3];

const HORIZONTAL: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
const NEIGHBOURS: [Pos; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

pub fn population_seed(seed: i64, x: i32, z: i32) -> i64 {
    let mut rng = Xoroshiro::from_seed(seed);
    let a = rng.next_long() | 1;
    let b = rng.next_long() | 1;
    (i64::from(x).wrapping_mul(a)).wrapping_add(i64::from(z).wrapping_mul(b)) ^ seed
}

fn offset(pos: Pos, by: [i8; 3]) -> Pos {
    [
        pos[0].saturating_add(i32::from(by[0])),
        pos[1].saturating_add(i32::from(by[1])),
        pos[2].saturating_add(i32::from(by[2])),
    ]
}

fn add(pos: Pos, dx: i32, dy: i32, dz: i32) -> Pos {
    [
        pos[0].saturating_add(dx),
        pos[1].saturating_add(dy),
        pos[2].saturating_add(dz),
    ]
}

impl Features {
    pub fn decorate(&self, seed: i64, view: &mut View<'_>) {
        let center = view.center();
        let wanted = self.wanted(view, center);
        let origin = [center.x * 16, MIN_Y, center.z * 16];
        let population = population_seed(seed, origin[0], origin[2]);
        for (step, list) in ORDER.iter().enumerate() {
            let step_index = step as u8;
            view.begin_step(step_index);
            for (index, &placed) in list.iter().enumerate() {
                if !wanted
                    .get(usize::from(placed / 64))
                    .is_some_and(|w| w & (1 << (placed % 64)) != 0)
                {
                    continue;
                }
                let feature_seed = population
                    .wrapping_add(index as i64)
                    .wrapping_add(10_000 * step as i64);
                let mut rng = Xoroshiro::from_seed(feature_seed);
                self.place(view, &mut rng, placed, origin, Some(placed), 0);
                if view.overflowed() {
                    return;
                }
            }
        }
    }

    fn wanted(&self, view: &View<'_>, center: ChunkPos) -> [u64; 4] {
        let mut out = [0u64; 4];
        let mut seen: Vec<usize> = Vec::new();
        let (x0, z0) = (center.x * 16, center.z * 16);
        for qy in 0..((MAX_Y - MIN_Y + 1) / 4) {
            for qx in 0..4 {
                for qz in 0..4 {
                    let Some(id) = view.biome(x0 + qx * 4, MIN_Y + qy * 4, z0 + qz * 4) else {
                        continue;
                    };
                    let Some(biome) = self.biome_index(id) else {
                        continue;
                    };
                    if seen.contains(&biome) {
                        continue;
                    }
                    seen.push(biome);
                    if let Some(set) = self.present.get(biome) {
                        for (o, w) in out.iter_mut().zip(set) {
                            *o |= w;
                        }
                    }
                }
            }
        }
        out
    }

    pub(super) fn place(
        &self,
        view: &mut View<'_>,
        rng: &mut Xoroshiro,
        index: u16,
        origin: Pos,
        top: Option<u16>,
        depth: u8,
    ) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let Some(placed) = PLACED.get(usize::from(index)) else {
            return false;
        };
        let mut positions = vec![origin];
        for modifier in placed.modifiers {
            positions = self.modify(view, rng, *modifier, positions, top);
            if positions.is_empty() {
                return false;
            }
        }
        let mut any = false;
        for pos in positions {
            any |= self.feature(view, rng, &placed.feature, pos, depth);
            if view.overflowed() {
                break;
            }
        }
        any
    }

    fn modify(
        &self,
        view: &mut View<'_>,
        rng: &mut Xoroshiro,
        modifier: Modifier,
        positions: Vec<Pos>,
        top: Option<u16>,
    ) -> Vec<Pos> {
        let mut out = Vec::with_capacity(positions.len());
        for pos in positions {
            if out.len() >= MAX_POSITIONS {
                break;
            }
            match modifier {
                Modifier::Count(provider) => {
                    let n = provider.sample(rng).clamp(0, MAX_COUNT);
                    for _ in 0..n {
                        out.push(pos);
                    }
                }
                Modifier::InSquare => {
                    let dx = rng.next_int_bounded(16);
                    let dz = rng.next_int_bounded(16);
                    out.push(add(pos, dx, 0, dz));
                }
                Modifier::Biome => {
                    let keep = match top {
                        None => true,
                        Some(placed) => view
                            .biome(pos[0], pos[1].clamp(MIN_Y, MAX_Y), pos[2])
                            .and_then(|id| self.biome_index(id))
                            .is_some_and(|b| self.biome_has(b, placed)),
                    };
                    if keep {
                        out.push(pos);
                    }
                }
                Modifier::Heightmap(map) => {
                    if let Some(y) = view.height(map, pos[0], pos[2])
                        && y > MIN_Y
                    {
                        out.push([pos[0], y, pos[2]]);
                    }
                }
                Modifier::HeightRange(provider) => {
                    out.push([pos[0], provider.sample(rng), pos[2]]);
                }
                Modifier::Rarity(chance) => {
                    if chance > 0 && rng.next_float() < 1.0 / chance as f32 {
                        out.push(pos);
                    }
                }
                Modifier::WaterDepth(max) => {
                    let floor = view.height(Heightmap::OceanFloor, pos[0], pos[2]);
                    let surface = view.height(Heightmap::WorldSurface, pos[0], pos[2]);
                    if let (Some(floor), Some(surface)) = (floor, surface)
                        && surface - floor <= max
                    {
                        out.push(pos);
                    }
                }
                Modifier::Filter(predicate) => {
                    if self.test(view, &predicate, pos, 0) {
                        out.push(pos);
                    }
                }
                Modifier::Offset(x, y, z) => {
                    let dx = x.sample(rng);
                    let dy = y.sample(rng);
                    let dz = z.sample(rng);
                    out.push(add(pos, dx, dy, dz));
                }
                Modifier::NoiseThresholdCount {
                    level,
                    below,
                    above,
                } => {
                    let d =
                        self.info
                            .sample(f64::from(pos[0]) / 200.0, 0.0, f64::from(pos[2]) / 200.0);
                    let n = if d < level { below } else { above };
                    for _ in 0..n.clamp(0, MAX_COUNT) {
                        out.push(pos);
                    }
                }
                Modifier::NoiseBasedCount {
                    ratio,
                    factor,
                    offset,
                } => {
                    let factor = if factor.abs() < 1e-9 { 1.0 } else { factor };
                    let d = self.info.sample(
                        f64::from(pos[0]) / factor,
                        0.0,
                        f64::from(pos[2]) / factor,
                    );
                    let n = ((d + offset) * f64::from(ratio)).ceil();
                    let n = if n.is_finite() { n as i32 } else { 0 };
                    for _ in 0..n.clamp(0, MAX_COUNT) {
                        out.push(pos);
                    }
                }
            }
        }
        out.truncate(MAX_POSITIONS);
        out
    }

    pub(super) fn state_at(&self, view: &View<'_>, pos: Pos) -> Option<StateId> {
        view.get(pos[0], pos[1], pos[2])
    }

    pub(super) fn has(&self, view: &View<'_>, pos: Pos, mask: u64) -> bool {
        view.has(pos[0], pos[1], pos[2], mask)
    }

    pub(super) fn is_air(&self, view: &View<'_>, pos: Pos) -> bool {
        self.has(view, pos, self.masks.air)
    }

    pub(super) fn test(&self, view: &View<'_>, predicate: &Predicate, pos: Pos, depth: u8) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        match predicate {
            Predicate::True => true,
            Predicate::Tag(tag, by) => self.has(view, offset(pos, *by), tag.mask()),
            Predicate::Survive(kind, by) => self.survives(view, *kind, offset(pos, *by)),
            Predicate::Solid(by) => self.has(view, offset(pos, *by), self.masks.motion),
            Predicate::Replaceable(by) => self.has(view, offset(pos, *by), self.masks.replaceable),
            Predicate::InsideWorld(by) => (MIN_Y..=MAX_Y).contains(&offset(pos, *by)[1]),
            Predicate::All(list) => list.iter().all(|p| self.test(view, p, pos, depth + 1)),
            Predicate::Any(list) => list.iter().any(|p| self.test(view, p, pos, depth + 1)),
            Predicate::Not(inner) => !self.test(view, inner, pos, depth + 1),
        }
    }

    pub(super) fn survives(&self, view: &View<'_>, kind: Survive, pos: Pos) -> bool {
        let below = add(pos, 0, -1, 0);
        match kind {
            Survive::Always => true,
            Survive::Vegetation | Survive::TallVegetation => {
                self.has(view, below, super::data::SUPPORTS_VEGETATION.mask())
            }
            Survive::DryVegetation => {
                self.has(view, below, super::data::SUPPORTS_DRY_VEGETATION.mask())
            }
            Survive::Mushroom => {
                self.has(view, below, super::data::MUSHROOM_GROW.mask())
                    || (self.has(view, below, self.masks.motion)
                        && !self.has(view, below, self.masks.leaves)
                        && view.shaded(pos[0], pos[1], pos[2]))
            }
            Survive::LilyPad => self.has(
                view,
                below,
                super::data::SUPPORTS_LILY_PAD.mask() | super::data::WATER.mask(),
            ),
            Survive::SugarCane => {
                if self.has(view, below, super::data::SUGAR_CANE.mask()) {
                    return true;
                }
                if !self.has(view, below, super::data::SUPPORTS_SUGAR_CANE.mask()) {
                    return false;
                }
                let wet = self.masks.water | super::data::SUPPORTS_SUGAR_CANE_ADJACENTLY.mask();
                HORIZONTAL
                    .iter()
                    .any(|(dx, dz)| self.has(view, add(below, *dx, 0, *dz), wet))
            }
            Survive::Cactus => {
                let blocked = HORIZONTAL.iter().any(|(dx, dz)| {
                    self.has(
                        view,
                        add(pos, *dx, 0, *dz),
                        self.masks.motion | self.masks.lava,
                    )
                });
                !blocked
                    && self.has(
                        view,
                        below,
                        super::data::CACTUS.mask() | super::data::SUPPORTS_CACTUS.mask(),
                    )
                    && !self.has(view, add(pos, 0, 1, 0), self.masks.water | self.masks.lava)
            }
        }
    }

    fn noise_value(&self, seed: i64, def: super::NoiseDef, pos: Pos, scale: f32) -> f64 {
        let scale = f64::from(scale);
        self.noise(seed, def).map_or(0.0, |n| {
            n.sample(
                f64::from(pos[0]) * scale,
                f64::from(pos[1]) * scale,
                f64::from(pos[2]) * scale,
            )
        })
    }

    fn from_noise(states: &[Block], value: f64) -> Option<Block> {
        let len = states.len();
        if len == 0 {
            return None;
        }
        let t = ((1.0 + value) / 2.0).clamp(0.0, 0.9999);
        states
            .get(((t * len as f64) as usize).min(len - 1))
            .copied()
    }

    fn one_of(rng: &mut Xoroshiro, states: &[Block]) -> Option<Block> {
        let len = i32::try_from(states.len()).ok().filter(|l| *l > 0)?;
        states.get(rng.next_int_bounded(len) as usize).copied()
    }

    pub(super) fn provide(
        &self,
        view: &View<'_>,
        rng: &mut Xoroshiro,
        provider: &StateProvider,
        pos: Pos,
        depth: u8,
    ) -> Option<Block> {
        if depth > MAX_DEPTH {
            return None;
        }
        match *provider {
            StateProvider::Simple(block) => Some(block),
            StateProvider::Weighted(entries) => pick(rng, entries),
            StateProvider::NoiseThreshold {
                seed,
                noise,
                scale,
                threshold,
                high_chance,
                default,
                low,
                high,
            } => {
                let d = self.noise_value(seed, noise, pos, scale);
                if d < f64::from(threshold) {
                    Self::one_of(rng, low)
                } else if rng.next_float() < high_chance {
                    Self::one_of(rng, high)
                } else {
                    Some(default)
                }
            }
            StateProvider::Noise {
                seed,
                noise,
                scale,
                states,
            } => Self::from_noise(states, self.noise_value(seed, noise, pos, scale)),
            StateProvider::DualNoise {
                seed,
                noise,
                scale,
                slow,
                slow_scale,
                variety,
                states,
            } => {
                let d = self.noise_value(seed, slow, pos, slow_scale);
                let (lo, hi) = variety;
                let t = ((d + 1.0) / 2.0).clamp(0.0, 1.0);
                let span = f64::from(hi.saturating_add(1).saturating_sub(lo));
                let count = (f64::from(lo) + t * span).floor().clamp(1.0, 64.0) as i32;
                let mut chosen = Vec::with_capacity(count as usize);
                for j in 0..count {
                    let shifted = add(pos, j.wrapping_mul(54_545), 0, j.wrapping_mul(34_234));
                    if let Some(b) =
                        Self::from_noise(states, self.noise_value(seed, noise, shifted, scale))
                    {
                        chosen.push(b);
                    }
                }
                Self::one_of(rng, &chosen)
            }
            StateProvider::RuleBased { rules, fallback } => {
                for (predicate, inner) in rules {
                    if self.test(view, predicate, pos, depth + 1) {
                        return self.provide(view, rng, inner, pos, depth + 1);
                    }
                }
                fallback.and_then(|f| self.provide(view, rng, f, pos, depth + 1))
            }
        }
    }

    pub(super) fn resolved(&self, block: Block) -> Option<Resolved> {
        self.block(block).copied()
    }

    pub(super) fn set_exact(&self, view: &mut View<'_>, pos: Pos, state: StateId) -> bool {
        let Some(current) = self.state_at(view, pos) else {
            return false;
        };
        view.set(pos[0], pos[1], pos[2], state, Rule::Exact(current))
    }

    fn feature(
        &self,
        view: &mut View<'_>,
        rng: &mut Xoroshiro,
        feature: &Feature,
        pos: Pos,
        depth: u8,
    ) -> bool {
        match *feature {
            Feature::Ore {
                size,
                discard,
                targets,
            } => self.ore(view, rng, size, discard, targets, pos),
            Feature::Disk {
                provider,
                target,
                radius,
                half_height,
            } => self.disk(view, rng, &provider, &target, radius, half_height, pos),
            Feature::SimpleBlock(provider) => self.simple_block(view, rng, &provider, pos),
            Feature::BlockColumn {
                layers,
                up,
                allowed,
                tip,
            } => self.block_column(view, rng, layers, up, &allowed, tip, pos),
            Feature::Tree(tree) => trees::place(self, view, rng, tree, pos),
            Feature::RandomSelector { entries, default } => {
                for (chance, index) in entries {
                    if rng.next_float() < *chance {
                        return self.place(view, rng, *index, pos, None, depth + 1);
                    }
                }
                self.place(view, rng, default, pos, None, depth + 1)
            }
            Feature::SimpleRandom(list) => {
                let Ok(len) = i32::try_from(list.len()) else {
                    return false;
                };
                if len == 0 {
                    return false;
                }
                let index = list.get(rng.next_int_bounded(len) as usize).copied();
                index.is_some_and(|i| self.place(view, rng, i, pos, None, depth + 1))
            }
            Feature::RandomBoolean(a, b) => {
                let index = if rng.next_boolean() { a } else { b };
                self.place(view, rng, index, pos, None, depth + 1)
            }
            Feature::FreezeTopLayer | Feature::Unsupported(_) => false,
        }
    }

    fn rule_test(&self, test: &RuleTest, state: StateId, y: i32, depth: u8) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        match test {
            RuleTest::Always => true,
            RuleTest::Tag(tag) => self.traits.has(state, tag.mask()),
            RuleTest::Height(lo, hi) => (*lo..=*hi).contains(&y),
            RuleTest::All(list) => list.iter().all(|t| self.rule_test(t, state, y, depth + 1)),
            RuleTest::Any(list) => list.iter().any(|t| self.rule_test(t, state, y, depth + 1)),
            RuleTest::Not(inner) => !self.rule_test(inner, state, y, depth + 1),
        }
    }

    fn exposed(&self, view: &View<'_>, pos: Pos) -> bool {
        NEIGHBOURS
            .iter()
            .any(|d| self.is_air(view, add(pos, d[0], d[1], d[2])))
    }

    fn ore(
        &self,
        view: &mut View<'_>,
        rng: &mut Xoroshiro,
        size: i32,
        discard: f32,
        targets: &[(RuleTest, Block)],
        pos: Pos,
    ) -> bool {
        let size = size.clamp(0, 64);
        if size == 0 {
            return false;
        }
        let angle = f64::from(rng.next_float()) * std::f64::consts::PI;
        let spread = f64::from(size) / 8.0;
        let inflate = ((f64::from(size) / 16.0 * 2.0 + 1.0) / 2.0).ceil() as i32;
        let (x, y, z) = (f64::from(pos[0]), pos[1], f64::from(pos[2]));
        let x0 = x + sin(angle) * spread;
        let x1 = x - sin(angle) * spread;
        let z0 = z + cos(angle) * spread;
        let z1 = z - cos(angle) * spread;
        let y0 = f64::from(y + rng.next_int_bounded(3) - 2);
        let y1 = f64::from(y + rng.next_int_bounded(3) - 2);
        let reach = spread.ceil() as i32 + inflate;
        let min_x = pos[0] - reach;
        let min_y = y - 2 - inflate;
        let min_z = pos[2] - reach;
        let width = 2 * reach;
        let height = 2 * (2 + inflate);
        let mut open = false;
        'scan: for sx in min_x..=min_x + width {
            for sz in min_z..=min_z + width {
                if view
                    .height(Heightmap::OceanFloor, sx, sz)
                    .is_some_and(|h| min_y <= h)
                {
                    open = true;
                    break 'scan;
                }
            }
        }
        if !open {
            return false;
        }
        let count = size as usize;
        let mut spheres: Vec<[f64; 4]> = Vec::with_capacity(count);
        for k in 0..count {
            let f = k as f32 / size as f32;
            let t = f64::from(f);
            let cx = x0 + (x1 - x0) * t;
            let cy = y0 + (y1 - y0) * t;
            let cz = z0 + (z1 - z0) * t;
            let h = rng.next_double() * f64::from(size) / 16.0;
            let r = ((sin(std::f64::consts::PI * t) + 1.0) * h + 1.0) / 2.0;
            spheres.push([cx, cy, cz, r]);
        }
        for k in 0..count.saturating_sub(1) {
            for m in k + 1..count {
                let (Some(a), Some(b)) = (spheres.get(k).copied(), spheres.get(m).copied()) else {
                    continue;
                };
                if a[3] <= 0.0 || b[3] <= 0.0 {
                    continue;
                }
                let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
                if d[3] * d[3] > d[0] * d[0] + d[1] * d[1] + d[2] * d[2] {
                    let loser = if d[3] > 0.0 { m } else { k };
                    if let Some(s) = spheres.get_mut(loser) {
                        s[3] = -1.0;
                    }
                }
            }
        }
        let side = (width + 1) as usize;
        let tall = (height + 1) as usize;
        let mut done = vec![false; side * side * tall];
        let mut placed = 0;
        for [cx, cy, cz, r] in spheres {
            if r < 0.0 {
                continue;
            }
            let lx = ((cx - r).floor() as i32).max(min_x);
            let ly = ((cy - r).floor() as i32).max(min_y);
            let lz = ((cz - r).floor() as i32).max(min_z);
            let hx = ((cx + r).floor() as i32).max(lx).min(min_x + width);
            let hy = ((cy + r).floor() as i32).max(ly).min(min_y + height);
            let hz = ((cz + r).floor() as i32).max(lz).min(min_z + width);
            for bx in lx..=hx {
                let u = (f64::from(bx) + 0.5 - cx) / r;
                if u * u >= 1.0 {
                    continue;
                }
                for by in ly..=hy {
                    let w = (f64::from(by) + 0.5 - cy) / r;
                    if u * u + w * w >= 1.0 {
                        continue;
                    }
                    for bz in lz..=hz {
                        let v = (f64::from(bz) + 0.5 - cz) / r;
                        if u * u + w * w + v * v >= 1.0 || !(MIN_Y..=MAX_Y).contains(&by) {
                            continue;
                        }
                        let index = ((bx - min_x) as usize)
                            + ((by - min_y) as usize) * side
                            + ((bz - min_z) as usize) * side * tall;
                        match done.get_mut(index) {
                            Some(slot) if !*slot => *slot = true,
                            _ => continue,
                        }
                        let at = [bx, by, bz];
                        let Some(current) = self.state_at(view, at) else {
                            continue;
                        };
                        for (test, block) in targets {
                            if !self.rule_test(test, current, by, 0) {
                                continue;
                            }
                            let skip = if discard <= 0.0 {
                                true
                            } else if discard >= 1.0 {
                                false
                            } else {
                                rng.next_float() >= discard
                            };
                            if !skip && self.exposed(view, at) {
                                continue;
                            }
                            if let Some(target) = self.resolved(*block)
                                && view.set(bx, by, bz, target.state, Rule::Exact(current))
                            {
                                placed += 1;
                            }
                            break;
                        }
                    }
                }
            }
        }
        placed > 0
    }

    #[allow(clippy::too_many_arguments)]
    fn disk(
        &self,
        view: &mut View<'_>,
        rng: &mut Xoroshiro,
        provider: &StateProvider,
        target: &Predicate,
        radius: IntProvider,
        half_height: i32,
        pos: Pos,
    ) -> bool {
        let top = pos[1] + half_height;
        let bottom = pos[1] - half_height - 1;
        let r = radius.sample(rng).clamp(0, 8);
        let mut any = false;
        for x in pos[0] - r..=pos[0] + r {
            for z in pos[2] - r..=pos[2] + r {
                let (dx, dz) = (x - pos[0], z - pos[2]);
                if dx * dx + dz * dz > r * r {
                    continue;
                }
                let mut y = top;
                while y > bottom {
                    let at = [x, y, z];
                    if self.test(view, target, at, 0)
                        && let Some(block) = self.provide(view, rng, provider, at, 0)
                        && let Some(resolved) = self.resolved(block)
                    {
                        any |= self.set_exact(view, at, resolved.state);
                    }
                    y -= 1;
                }
            }
        }
        any
    }

    fn simple_block(
        &self,
        view: &mut View<'_>,
        rng: &mut Xoroshiro,
        provider: &StateProvider,
        pos: Pos,
    ) -> bool {
        let Some(resolved) = self
            .provide(view, rng, provider, pos, 0)
            .and_then(|b| self.resolved(b))
        else {
            return false;
        };
        if !self.survives(view, resolved.survive, pos) {
            return false;
        }
        match resolved.upper {
            Some(upper) => {
                let above = add(pos, 0, 1, 0);
                if !self.is_air(view, above) {
                    return false;
                }
                self.set_exact(view, pos, resolved.state) && self.set_exact(view, above, upper)
            }
            None => self.set_exact(view, pos, resolved.state),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn block_column(
        &self,
        view: &mut View<'_>,
        rng: &mut Xoroshiro,
        layers: &[(IntProvider, StateProvider)],
        up: bool,
        allowed: &Predicate,
        tip: bool,
        pos: Pos,
    ) -> bool {
        let step = if up { 1 } else { -1 };
        let mut heights: Vec<i32> = layers
            .iter()
            .map(|(h, _)| h.sample(rng).clamp(0, 64))
            .collect();
        let total: i32 = heights.iter().sum();
        if total == 0 {
            return false;
        }
        let mut probe = add(pos, 0, step, 0);
        let mut reached = total;
        for l in 0..total {
            if !self.test(view, allowed, probe, 0) {
                reached = l;
                break;
            }
            probe = add(probe, 0, step, 0);
        }
        if reached < total {
            let mut cut = total - reached;
            let order: Vec<usize> = if tip {
                (0..heights.len()).collect()
            } else {
                (0..heights.len()).rev().collect()
            };
            for i in order {
                if cut <= 0 {
                    break;
                }
                if let Some(h) = heights.get_mut(i) {
                    let take = (*h).min(cut);
                    *h -= take;
                    cut -= take;
                }
            }
        }
        let mut at = pos;
        let mut any = false;
        for ((_, provider), height) in layers.iter().zip(heights) {
            for _ in 0..height {
                if let Some(resolved) = self
                    .provide(view, rng, provider, at, 0)
                    .and_then(|b| self.resolved(b))
                {
                    any |= self.set_exact(view, at, resolved.state);
                }
                at = add(at, 0, step, 0);
            }
        }
        any
    }
}
