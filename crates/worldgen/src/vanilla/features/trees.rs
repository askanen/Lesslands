use lesslands_world::chunk::{MAX_Y, MIN_Y};

use super::place::Pos;
use super::{FeatureSize, Features, Foliage, TREE_RULE, Tree, TrunkKind};
use crate::decorate::{Rule, View};
use crate::rng::Xoroshiro;
use crate::vanilla::placement::{below, cos, sin};

const HORIZONTAL: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
const MAX_HEIGHT: i32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Attachment {
    pos: Pos,
    radius: i32,
    double: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Y,
    Z,
}

struct Builder<'f, 'v, 'a> {
    features: &'f Features,
    view: &'v mut View<'a>,
    tree: &'f Tree,
    logs: Vec<Pos>,
}

fn add(pos: Pos, dx: i32, dy: i32, dz: i32) -> Pos {
    [
        pos[0].saturating_add(dx),
        pos[1].saturating_add(dy),
        pos[2].saturating_add(dz),
    ]
}

fn horizontal(rng: &mut Xoroshiro) -> (i32, i32) {
    HORIZONTAL
        .get(rng.next_int_bounded(4) as usize)
        .copied()
        .unwrap_or((0, -1))
}

impl FeatureSize {
    fn at(self, height: i32, y: i32) -> i32 {
        match self {
            Self::Two {
                limit,
                lower,
                upper,
                ..
            } => {
                if y < limit {
                    lower
                } else {
                    upper
                }
            }
            Self::Three {
                limit,
                upper_limit,
                lower,
                middle,
                upper,
                ..
            } => {
                if y < limit {
                    lower
                } else if y >= height - upper_limit {
                    upper
                } else {
                    middle
                }
            }
        }
    }

    fn clipped(self) -> Option<i32> {
        match self {
            Self::Two { clipped, .. } | Self::Three { clipped, .. } => clipped,
        }
    }
}

impl Foliage {
    fn height(&self, rng: &mut Xoroshiro, trunk: i32) -> i32 {
        match self {
            Self::Blob { height, .. } | Self::Bush { height, .. } | Self::Fancy { height, .. } => {
                *height
            }
            Self::Jungle { height, .. } => *height,
            Self::Spruce { trunk_height, .. } => (trunk - trunk_height.sample(rng)).max(4),
            Self::Pine { height, .. } => height.sample(rng),
            Self::Acacia { .. } => 0,
            Self::DarkOak { .. } => 4,
            Self::MegaPine { crown, .. } => crown.sample(rng),
        }
    }

    fn radius(&self, rng: &mut Xoroshiro, trunk: i32) -> i32 {
        match self {
            Self::Pine { radius, .. } => radius.sample(rng) + below(rng, trunk.max(1)),
            Self::Blob { radius, .. }
            | Self::Bush { radius, .. }
            | Self::Fancy { radius, .. }
            | Self::Jungle { radius, .. }
            | Self::Spruce { radius, .. }
            | Self::Acacia { radius, .. }
            | Self::DarkOak { radius, .. }
            | Self::MegaPine { radius, .. } => radius.sample(rng),
        }
    }

    fn offset(&self, rng: &mut Xoroshiro) -> i32 {
        match self {
            Self::Blob { offset, .. }
            | Self::Bush { offset, .. }
            | Self::Fancy { offset, .. }
            | Self::Jungle { offset, .. }
            | Self::Spruce { offset, .. }
            | Self::Pine { offset, .. }
            | Self::Acacia { offset, .. }
            | Self::DarkOak { offset, .. }
            | Self::MegaPine { offset, .. } => offset.sample(rng),
        }
    }

    fn skip(
        &self,
        rng: &mut Xoroshiro,
        dx: i32,
        y: i32,
        dz: i32,
        range: i32,
        double: bool,
    ) -> bool {
        match self {
            Self::Blob { .. } => {
                dx == range && dz == range && (rng.next_int_bounded(2) == 0 || y == 0)
            }
            Self::Bush { .. } => dx == range && dz == range && rng.next_int_bounded(2) == 0,
            Self::Fancy { .. } => {
                let (fx, fz) = (dx as f32 + 0.5, dz as f32 + 0.5);
                fx * fx + fz * fz > (range * range) as f32
            }
            Self::Spruce { .. } | Self::Pine { .. } => dx == range && dz == range && range > 0,
            Self::Acacia { .. } => {
                if y == 0 {
                    (dx > 1 || dz > 1) && dx != 0 && dz != 0
                } else {
                    dx == range && dz == range && range > 0
                }
            }
            Self::DarkOak { .. } => {
                if y == -1 && !double {
                    dx == range && dz == range
                } else if y == 1 {
                    dx + dz > range * 2 - 2
                } else {
                    false
                }
            }
            Self::MegaPine { .. } | Self::Jungle { .. } => {
                dx + dz >= 7 || dx * dx + dz * dz > range * range
            }
        }
    }

    fn skip_signed(
        &self,
        rng: &mut Xoroshiro,
        dx: i32,
        y: i32,
        dz: i32,
        range: i32,
        double: bool,
    ) -> bool {
        if let Self::DarkOak { .. } = self
            && y == 0
            && double
            && (dx == -range || dx >= range)
            && (dz == -range || dz >= range)
        {
            return true;
        }
        let (ax, az) = if double {
            (dx.abs().min((dx - 1).abs()), dz.abs().min((dz - 1).abs()))
        } else {
            (dx.abs(), dz.abs())
        };
        self.skip(rng, ax, y, az, range, double)
    }
}

impl<'f, 'v, 'a> Builder<'f, 'v, 'a> {
    fn valid(&self, pos: Pos) -> bool {
        self.features.has(self.view, pos, self.features.masks.tree)
    }

    fn free(&self, pos: Pos) -> bool {
        self.features.has(
            self.view,
            pos,
            self.features.masks.tree | self.features.masks.logs,
        )
    }

    fn air_or_leaves(&self, pos: Pos) -> bool {
        self.features.has(
            self.view,
            pos,
            self.features.masks.air | self.features.masks.leaves,
        )
    }

    fn log(&mut self, rng: &mut Xoroshiro, pos: Pos, axis: Axis) -> bool {
        if !self.valid(pos) {
            return false;
        }
        let Some(resolved) = self
            .features
            .provide(self.view, rng, &self.tree.log, pos, 0)
            .and_then(|b| self.features.resolved(b))
        else {
            return false;
        };
        let state = match (resolved.axes, axis) {
            (Some([x, _, _]), Axis::X) => x,
            (Some([_, _, z]), Axis::Z) => z,
            (Some([_, y, _]), Axis::Y) => y,
            (None, _) => resolved.state,
        };
        let placed = self
            .view
            .set(pos[0], pos[1], pos[2], state, Rule::Class(TREE_RULE));
        if placed {
            self.logs.push(pos);
        }
        placed
    }

    fn leaf(&mut self, rng: &mut Xoroshiro, pos: Pos) {
        if !self.valid(pos) {
            return;
        }
        if let Some(resolved) = self
            .features
            .provide(self.view, rng, &self.tree.leaves, pos, 0)
            .and_then(|b| self.features.resolved(b))
        {
            self.view.set(
                pos[0],
                pos[1],
                pos[2],
                resolved.state,
                Rule::Class(TREE_RULE),
            );
        }
    }

    fn dirt(&mut self, rng: &mut Xoroshiro, pos: Pos) {
        if let Some(resolved) = self
            .features
            .provide(self.view, rng, &self.tree.below, pos, 0)
            .and_then(|b| self.features.resolved(b))
        {
            self.features.set_exact(self.view, pos, resolved.state);
        }
    }

    fn row(&mut self, rng: &mut Xoroshiro, center: Pos, range: i32, y: i32, double: bool) {
        let extra = i32::from(double);
        let range = range.clamp(0, 16);
        for dx in -range..=range + extra {
            for dz in -range..=range + extra {
                if !self.tree.foliage.skip_signed(rng, dx, y, dz, range, double) {
                    self.leaf(rng, add(center, dx, y, dz));
                }
            }
        }
    }

    fn max_free(&self, height: i32, origin: Pos) -> i32 {
        for y in 0..=height + 1 {
            let r = self.tree.size.at(height, y).clamp(0, 8);
            for dx in -r..=r {
                for dz in -r..=r {
                    if !self.free(add(origin, dx, y, dz)) {
                        return y - 2;
                    }
                }
            }
        }
        height
    }

    fn trunk(&mut self, rng: &mut Xoroshiro, height: i32, origin: Pos) -> Vec<Attachment> {
        let below = add(origin, 0, -1, 0);
        match self.tree.trunk.kind {
            TrunkKind::Straight => {
                self.dirt(rng, below);
                for i in 0..height {
                    self.log(rng, add(origin, 0, i, 0), Axis::Y);
                }
                vec![Attachment {
                    pos: add(origin, 0, height, 0),
                    radius: 0,
                    double: false,
                }]
            }
            TrunkKind::Forking => self.forking(rng, height, origin),
            TrunkKind::DarkOak => self.dark_oak(rng, height, origin),
            TrunkKind::Fancy => self.fancy(rng, height, origin),
            TrunkKind::Giant => self.giant(rng, height, origin),
            TrunkKind::MegaJungle => {
                let mut list = self.giant(rng, height, origin);
                let mut j = height - 2 - rng.next_int_bounded(4);
                while j > height / 2 {
                    let f = f64::from(rng.next_float()) * std::f64::consts::TAU;
                    let (mut k, mut l) = (0, 0);
                    for m in 0..5 {
                        k = (1.5 + cos(f) * f64::from(m)) as i32;
                        l = (1.5 + sin(f) * f64::from(m)) as i32;
                        self.log(rng, add(origin, k, j - 3 + m / 2, l), Axis::Y);
                    }
                    list.push(Attachment {
                        pos: add(origin, k, j, l),
                        radius: -2,
                        double: false,
                    });
                    j -= 2 + rng.next_int_bounded(4);
                }
                list
            }
        }
    }

    fn forking(&mut self, rng: &mut Xoroshiro, height: i32, origin: Pos) -> Vec<Attachment> {
        self.dirt(rng, add(origin, 0, -1, 0));
        let mut list = Vec::new();
        let dir = horizontal(rng);
        let start = height - rng.next_int_bounded(4) - 1;
        let mut length = 3 - rng.next_int_bounded(3);
        let (mut k, mut l) = (origin[0], origin[2]);
        let mut top = origin[1];
        for n in 0..height {
            let y = origin[1] + n;
            if n >= start && length > 0 {
                k += dir.0;
                l += dir.1;
                length -= 1;
            }
            if self.log(rng, [k, y, l], Axis::Y) {
                top = y + 1;
            }
        }
        list.push(Attachment {
            pos: [k, top, l],
            radius: 1,
            double: false,
        });
        let (mut k, mut l) = (origin[0], origin[2]);
        let second = horizontal(rng);
        if second != dir {
            let mut r = start - rng.next_int_bounded(2) - 1;
            let mut n = 1 + rng.next_int_bounded(3);
            let mut top = 0;
            while r < height && n > 0 {
                if r >= 1 {
                    let y = origin[1] + r;
                    k += second.0;
                    l += second.1;
                    if self.log(rng, [k, y, l], Axis::Y) {
                        top = y + 1;
                    }
                }
                r += 1;
                n -= 1;
            }
            if top > 1 {
                list.push(Attachment {
                    pos: [k, top, l],
                    radius: 0,
                    double: false,
                });
            }
        }
        list
    }

    fn square_dirt(&mut self, rng: &mut Xoroshiro, origin: Pos) {
        let below = add(origin, 0, -1, 0);
        for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            self.dirt(rng, add(below, dx, 0, dz));
        }
    }

    fn giant(&mut self, rng: &mut Xoroshiro, height: i32, origin: Pos) -> Vec<Attachment> {
        self.square_dirt(rng, origin);
        for j in 0..height {
            self.log(rng, add(origin, 0, j, 0), Axis::Y);
            if j < height - 1 {
                self.log(rng, add(origin, 1, j, 0), Axis::Y);
                self.log(rng, add(origin, 1, j, 1), Axis::Y);
                self.log(rng, add(origin, 0, j, 1), Axis::Y);
            }
        }
        vec![Attachment {
            pos: add(origin, 0, height, 0),
            radius: 0,
            double: true,
        }]
    }

    fn dark_oak(&mut self, rng: &mut Xoroshiro, height: i32, origin: Pos) -> Vec<Attachment> {
        self.square_dirt(rng, origin);
        let mut list = Vec::new();
        let dir = horizontal(rng);
        let start = height - rng.next_int_bounded(4);
        let mut length = 2 - rng.next_int_bounded(3);
        let (x, y, z) = (origin[0], origin[1], origin[2]);
        let (mut o, mut p) = (x, z);
        let q = y + height - 1;
        for r in 0..height {
            if r >= start && length > 0 {
                o += dir.0;
                p += dir.1;
                length -= 1;
            }
            let at = [o, y + r, p];
            if self.air_or_leaves(at) {
                for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    self.log(rng, add(at, dx, 0, dz), Axis::Y);
                }
            }
        }
        list.push(Attachment {
            pos: [o, q, p],
            radius: 0,
            double: true,
        });
        for r in -1..=2 {
            for s in -1..=2 {
                if (!(0..=1).contains(&r) || !(0..=1).contains(&s)) && rng.next_int_bounded(3) == 0
                {
                    let t = rng.next_int_bounded(3) + 2;
                    for u in 0..t {
                        self.log(rng, [x + r, q - u - 1, z + s], Axis::Y);
                    }
                    list.push(Attachment {
                        pos: [x + r, q, z + s],
                        radius: 0,
                        double: false,
                    });
                }
            }
        }
        list
    }

    fn limb(&mut self, rng: &mut Xoroshiro, start: Pos, end: Pos, make: bool) -> bool {
        if !make && start == end {
            return true;
        }
        let d = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
        let steps = d[0].abs().max(d[1].abs()).max(d[2].abs());
        let (fx, fy, fz) = if steps == 0 {
            (0.0, 0.0, 0.0)
        } else {
            (
                d[0] as f32 / steps as f32,
                d[1] as f32 / steps as f32,
                d[2] as f32 / steps as f32,
            )
        };
        for j in 0..=steps {
            let jf = j as f32;
            let at = add(
                start,
                (0.5 + jf * fx).floor() as i32,
                (0.5 + jf * fy).floor() as i32,
                (0.5 + jf * fz).floor() as i32,
            );
            if make {
                let (ax, az) = ((at[0] - start[0]).abs(), (at[2] - start[2]).abs());
                let most = ax.max(az);
                let axis = if most == 0 {
                    Axis::Y
                } else if ax == most {
                    Axis::X
                } else {
                    Axis::Z
                };
                self.log(rng, at, axis);
            } else if !self.free(at) {
                return false;
            }
        }
        true
    }

    fn fancy(&mut self, rng: &mut Xoroshiro, height: i32, origin: Pos) -> Vec<Attachment> {
        let j = height + 2;
        let k = (f64::from(j) * 0.618).floor() as i32;
        self.dirt(rng, add(origin, 0, -1, 0));
        let ratio = f64::from(j) / 13.0;
        let per = ((1.382 + ratio * ratio).floor() as i32).min(1);
        let m = origin[1] + k;
        let mut n = j - 5;
        let mut coords: Vec<(Pos, i32)> = vec![(add(origin, 0, n, 0), m)];
        while n >= 0 {
            let f = tree_shape(j, n);
            if f >= 0.0 {
                for _ in 0..per {
                    let e = f64::from(f) * (f64::from(rng.next_float()) + 0.328);
                    let g = f64::from(rng.next_float()) * 2.0 * std::f64::consts::PI;
                    let h = e * sin(g) + 0.5;
                    let p = e * cos(g) + 0.5;
                    let branch = add(origin, h.floor() as i32, n - 1, p.floor() as i32);
                    let tip = add(branch, 0, 5, 0);
                    if self.limb(rng, branch, tip, false) {
                        let q = f64::from(origin[0] - branch[0]);
                        let r = f64::from(origin[2] - branch[2]);
                        let s = f64::from(branch[1]) - (q * q + r * r).sqrt() * 0.381;
                        let t = if s > f64::from(m) { m } else { s as i32 };
                        let base = [origin[0], t, origin[2]];
                        if self.limb(rng, base, branch, false) {
                            coords.push((branch, t));
                        }
                    }
                }
            }
            n -= 1;
        }
        self.limb(rng, origin, add(origin, 0, k, 0), true);
        for (pos, base) in &coords {
            let start = [origin[0], *base, origin[2]];
            if start != *pos && f64::from(*base - origin[1]) >= f64::from(j) * 0.2 {
                self.limb(rng, start, *pos, true);
            }
        }
        coords
            .into_iter()
            .filter(|(_, base)| f64::from(*base - origin[1]) >= f64::from(j) * 0.2)
            .map(|(pos, _)| Attachment {
                pos,
                radius: 0,
                double: false,
            })
            .collect()
    }

    fn foliage(&mut self, rng: &mut Xoroshiro, at: Attachment, height: i32, radius: i32) {
        let offset = self.tree.foliage.offset(rng);
        let foliage = self.tree.foliage;
        let pos = at.pos;
        let double = at.double;
        let r = radius + at.radius;
        match foliage {
            Foliage::Blob { .. } => {
                let mut l = offset;
                while l >= offset - height {
                    self.row(rng, pos, (r - 1 - l / 2).max(0), l, double);
                    l -= 1;
                }
            }
            Foliage::Bush { .. } => {
                let mut l = offset;
                while l >= offset - height {
                    self.row(rng, pos, r - 1 - l, l, double);
                    l -= 1;
                }
            }
            Foliage::Fancy { .. } => {
                let mut l = offset;
                while l >= offset - height {
                    let extra = i32::from(l != offset && l != offset - height);
                    self.row(rng, pos, radius + extra, l, double);
                    l -= 1;
                }
            }
            Foliage::Spruce { .. } => {
                let mut i = rng.next_int_bounded(2);
                let mut j = 1;
                let mut k = 0;
                let mut l = offset;
                while l >= -height {
                    self.row(rng, pos, i, l, double);
                    if i >= j {
                        i = k;
                        k = 1;
                        j = (j + 1).min(r);
                    } else {
                        i += 1;
                    }
                    l -= 1;
                }
            }
            Foliage::Pine { .. } => {
                let mut i = 0;
                let mut j = offset;
                while j >= offset - height {
                    self.row(rng, pos, i, j, double);
                    if i >= 1 && j == offset - height + 1 {
                        i -= 1;
                    } else if i < r {
                        i += 1;
                    }
                    j -= 1;
                }
            }
            Foliage::Acacia { .. } => {
                let p = add(pos, 0, offset, 0);
                self.row(rng, p, r, -1 - height, double);
                self.row(rng, p, radius - 1, -height, double);
                self.row(rng, p, r - 1, 0, double);
            }
            Foliage::DarkOak { .. } => {
                let p = add(pos, 0, offset, 0);
                if double {
                    self.row(rng, p, radius + 2, -1, double);
                    self.row(rng, p, radius + 3, 0, double);
                    self.row(rng, p, radius + 2, 1, double);
                    if rng.next_boolean() {
                        self.row(rng, p, radius, 2, double);
                    }
                } else {
                    self.row(rng, p, radius + 2, -1, double);
                    self.row(rng, p, radius + 1, 0, double);
                }
            }
            Foliage::MegaPine { .. } => {
                let mut previous = 0;
                let height = height.max(1);
                let mut y = pos[1] - height + offset;
                while y <= pos[1] + offset {
                    let k = pos[1] - y;
                    let l = r + (k as f32 / height as f32 * 3.5).floor() as i32;
                    let m = if k > 0 && l == previous && y & 1 == 0 {
                        l + 1
                    } else {
                        l
                    };
                    self.row(rng, [pos[0], y, pos[2]], m, 0, double);
                    previous = l;
                    y += 1;
                }
            }
            Foliage::Jungle { .. } => {
                let i = if double {
                    height
                } else {
                    1 + rng.next_int_bounded(2)
                };
                let mut j = offset;
                while j >= offset - i {
                    self.row(rng, pos, r + 1 - j, j, double);
                    j -= 1;
                }
            }
        }
    }

    fn podzol(&mut self, rng: &mut Xoroshiro) {
        let Some(lowest) = self.logs.iter().map(|p| p[1]).min() else {
            return;
        };
        let bases: Vec<Pos> = self
            .logs
            .iter()
            .filter(|p| p[1] == lowest)
            .copied()
            .collect();
        for base in bases {
            for (dx, dz) in [(-1, -1), (2, -1), (-1, 2), (2, 2)] {
                self.circle(add(base, dx, 0, dz));
            }
            for _ in 0..5 {
                let k = rng.next_int_bounded(64);
                let (l, m) = (k % 8, k / 8);
                if l == 0 || l == 7 || m == 0 || m == 7 {
                    self.circle(add(base, -3 + l, 0, -3 + m));
                }
            }
        }
    }

    fn circle(&mut self, center: Pos) {
        let mask = super::data::BENEATH_TREE_PODZOL_REPLACEABLE.mask();
        for i in -2..=2 {
            for j in -2..=2 {
                if i32::abs(i) == 2 && i32::abs(j) == 2 {
                    continue;
                }
                let column = add(center, i, 0, j);
                for dy in (-3..=2).rev() {
                    let at = add(column, 0, dy, 0);
                    if self.features.has(self.view, at, mask) {
                        let podzol = self.features.special.podzol;
                        self.features.set_exact(self.view, at, podzol);
                        break;
                    }
                    if !self.features.is_air(self.view, at) && dy < 0 {
                        break;
                    }
                }
            }
        }
    }
}

fn tree_shape(height: i32, y: i32) -> f32 {
    if (y as f32) < height as f32 * 0.3 {
        return -1.0;
    }
    let f = height as f32 / 2.0;
    let g = f - y as f32;
    if g == 0.0 {
        return f * 0.5;
    }
    if g.abs() >= f {
        return 0.0;
    }
    (f * f - g * g).sqrt() * 0.5
}

pub(super) fn place(
    features: &Features,
    view: &mut View<'_>,
    rng: &mut Xoroshiro,
    tree: &Tree,
    origin: Pos,
) -> bool {
    let trunk = tree.trunk;
    let height = (trunk.base
        + below(rng, trunk.a.saturating_add(1))
        + below(rng, trunk.b.saturating_add(1)))
    .clamp(1, MAX_HEIGHT);
    let foliage_height = tree.foliage.height(rng, height).clamp(0, MAX_HEIGHT);
    let radius = tree
        .foliage
        .radius(rng, height - foliage_height)
        .clamp(0, 16);
    if origin[1] < MIN_Y + 1 || origin[1] + height + 1 > MAX_Y + 1 {
        return false;
    }
    let mut builder = Builder {
        features,
        view,
        tree,
        logs: Vec::new(),
    };
    let free = builder.max_free(height, origin);
    if free < height && tree.size.clipped().is_none_or(|c| free < c) {
        return false;
    }
    let attachments = builder.trunk(rng, free, origin);
    for attachment in attachments {
        builder.foliage(rng, attachment, foliage_height, radius);
    }
    if tree.podzol {
        builder.podzol(rng);
    }
    !builder.logs.is_empty()
}
