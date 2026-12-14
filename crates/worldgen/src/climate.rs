use std::cmp::Ordering;
use std::fmt;

pub const DIMENSIONS: usize = 7;
pub const CHILDREN_PER_NODE: usize = 10;
pub const MAX_POINTS: usize = 1 << 16;

pub trait Coord: Copy + PartialOrd + fmt::Debug {
    const ZERO: Self;
    const LOWEST: Self;
    const HIGHEST: Self;
    fn plus(self, other: Self) -> Self;
    fn minus(self, other: Self) -> Self;
    fn square(self) -> Self;
    fn half(self) -> Self;
    fn magnitude(self) -> Self;
}

impl Coord for i64 {
    const ZERO: Self = 0;
    const LOWEST: Self = i64::MIN;
    const HIGHEST: Self = i64::MAX;

    fn plus(self, other: Self) -> Self {
        self.saturating_add(other)
    }

    fn minus(self, other: Self) -> Self {
        self.saturating_sub(other)
    }

    fn square(self) -> Self {
        self.saturating_mul(self)
    }

    fn half(self) -> Self {
        self / 2
    }

    fn magnitude(self) -> Self {
        self.saturating_abs()
    }
}

impl Coord for f64 {
    const ZERO: Self = 0.0;
    const LOWEST: Self = f64::NEG_INFINITY;
    const HIGHEST: Self = f64::INFINITY;

    fn plus(self, other: Self) -> Self {
        self + other
    }

    fn minus(self, other: Self) -> Self {
        self - other
    }

    fn square(self) -> Self {
        self * self
    }

    fn half(self) -> Self {
        self / 2.0
    }

    fn magnitude(self) -> Self {
        self.abs()
    }
}

fn order<T: Coord>(a: T, b: T) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

fn larger<T: Coord>(a: T, b: T) -> T {
    if a > b { a } else { b }
}

fn smaller<T: Coord>(a: T, b: T) -> T {
    if a < b { a } else { b }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Param<T> {
    pub min: T,
    pub max: T,
}

impl<T: Coord> Param<T> {
    pub fn new(min: T, max: T) -> Self {
        Self { min, max }
    }

    pub fn point(value: T) -> Self {
        Self {
            min: value,
            max: value,
        }
    }

    pub fn distance(&self, value: T) -> T {
        let above = value.minus(self.max);
        let below = self.min.minus(value);
        if above > T::ZERO {
            above
        } else {
            larger(below, T::ZERO)
        }
    }

    fn union(&self, other: &Self) -> Self {
        Self {
            min: smaller(self.min, other.min),
            max: larger(self.max, other.max),
        }
    }

    fn middle(&self) -> T {
        self.min.plus(self.max).half()
    }
}

pub type Space<T> = [Param<T>; DIMENSIONS];

fn distance<T: Coord>(space: &Space<T>, target: &[T; DIMENSIONS]) -> T {
    space
        .iter()
        .zip(target)
        .fold(T::ZERO, |sum, (param, value)| {
            sum.plus(param.distance(*value).square())
        })
}

fn area<T: Coord>(space: &Space<T>) -> T {
    space
        .iter()
        .fold(T::ZERO, |sum, p| sum.plus(p.max.minus(p.min).magnitude()))
}

fn union_of<T: Coord>(spaces: impl Iterator<Item = Space<T>>) -> Space<T> {
    let empty = Param::new(T::HIGHEST, T::LOWEST);
    spaces.fold([empty; DIMENSIONS], |acc, space| {
        let mut out = acc;
        for (o, s) in out.iter_mut().zip(&space) {
            *o = o.union(s);
        }
        out
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeError {
    Empty,
    TooManyPoints,
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("a parameter list needs at least one point"),
            Self::TooManyPoints => write!(f, "a parameter list holds at most {MAX_POINTS} points"),
        }
    }
}

impl std::error::Error for TreeError {}

#[derive(Debug, Clone, PartialEq)]
enum Node<T> {
    Leaf {
        space: Space<T>,
        value: usize,
    },
    Sub {
        space: Space<T>,
        children: Vec<usize>,
    },
}

impl<T: Coord> Node<T> {
    fn space(&self) -> &Space<T> {
        match self {
            Self::Leaf { space, .. } | Self::Sub { space, .. } => space,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tree<T> {
    nodes: Vec<Node<T>>,
    root: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Warm(Option<usize>);

impl<T: Coord> Tree<T> {
    pub fn new(points: &[Space<T>]) -> Result<Self, TreeError> {
        if points.is_empty() {
            return Err(TreeError::Empty);
        }
        if points.len() > MAX_POINTS {
            return Err(TreeError::TooManyPoints);
        }
        let mut nodes: Vec<Node<T>> = points
            .iter()
            .enumerate()
            .map(|(value, space)| Node::Leaf {
                space: *space,
                value,
            })
            .collect();
        let leaves: Vec<usize> = (0..points.len()).collect();
        let root = build(&mut nodes, leaves);
        Ok(Self { nodes, root })
    }

    pub fn len(&self) -> usize {
        self.nodes
            .iter()
            .filter(|n| matches!(n, Node::Leaf { .. }))
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn search(&self, target: &[T; DIMENSIONS], warm: &mut Warm) -> usize {
        let found = self.search_node(self.root, target, warm.0);
        warm.0 = found;
        match found.and_then(|leaf| self.nodes.get(leaf)) {
            Some(Node::Leaf { value, .. }) => *value,
            _ => 0,
        }
    }

    fn leaf_distance(&self, leaf: Option<usize>, target: &[T; DIMENSIONS]) -> T {
        leaf.and_then(|l| self.nodes.get(l))
            .map_or(T::HIGHEST, |n| distance(n.space(), target))
    }

    fn search_node(
        &self,
        node: usize,
        target: &[T; DIMENSIONS],
        closest: Option<usize>,
    ) -> Option<usize> {
        let children = match self.nodes.get(node) {
            Some(Node::Leaf { .. }) => return Some(node),
            Some(Node::Sub { children, .. }) => children,
            None => return closest,
        };
        let mut best = self.leaf_distance(closest, target);
        let mut leaf = closest;
        for &child in children {
            let Some(child_node) = self.nodes.get(child) else {
                continue;
            };
            let d1 = distance(child_node.space(), target);
            if best <= d1 {
                continue;
            }
            let Some(found) = self.search_node(child, target, leaf) else {
                continue;
            };
            let d2 = if found == child {
                d1
            } else {
                self.leaf_distance(Some(found), target)
            };
            if d2 == T::ZERO {
                return Some(found);
            }
            if best <= d2 {
                continue;
            }
            best = d2;
            leaf = Some(found);
        }
        leaf
    }
}

fn space_of<T: Coord>(nodes: &[Node<T>], members: &[usize]) -> Space<T> {
    union_of(
        members
            .iter()
            .filter_map(|m| nodes.get(*m))
            .map(|n| *n.space()),
    )
}

fn sorted_by<T: Coord>(items: &mut [(Space<T>, Vec<usize>)], dimension: usize, absolute: bool) {
    items.sort_by(|a, b| {
        let key = |space: &Space<T>| {
            let middle = space.get(dimension).map_or(T::ZERO, |p| p.middle());
            if absolute { middle.magnitude() } else { middle }
        };
        order(key(&a.0), key(&b.0))
    });
}

fn bucket_size(len: usize) -> usize {
    let mut size = 1;
    while size * 10 < len {
        size *= 10;
    }
    size
}

fn bucketize<T: Coord>(
    nodes: &[Node<T>],
    members: &[(Space<T>, Vec<usize>)],
) -> Vec<(Space<T>, Vec<usize>)> {
    let size = bucket_size(members.len());
    members
        .chunks(size)
        .map(|chunk| {
            let ids: Vec<usize> = chunk.iter().flat_map(|(_, m)| m.iter().copied()).collect();
            (space_of(nodes, &ids), ids)
        })
        .collect()
}

fn build<T: Coord>(nodes: &mut Vec<Node<T>>, leaves: Vec<usize>) -> usize {
    if let [single] = leaves.as_slice() {
        return *single;
    }
    let mut items: Vec<(Space<T>, Vec<usize>)> = leaves
        .iter()
        .filter_map(|l| nodes.get(*l).map(|n| (*n.space(), vec![*l])))
        .collect();
    if items.len() <= CHILDREN_PER_NODE {
        items.sort_by(|a, b| {
            let key = |space: &Space<T>| {
                space
                    .iter()
                    .fold(T::ZERO, |sum, p| sum.plus(p.middle().magnitude()))
            };
            order(key(&a.0), key(&b.0))
        });
        let children: Vec<usize> = items.iter().flat_map(|(_, m)| m.iter().copied()).collect();
        let space = space_of(nodes, &children);
        nodes.push(Node::Sub { space, children });
        return nodes.len() - 1;
    }
    let mut best = T::HIGHEST;
    let mut best_dimension = 0;
    for dimension in 0..DIMENSIONS {
        sorted_by(&mut items, dimension, false);
        let total = bucketize(nodes, &items)
            .iter()
            .fold(T::ZERO, |sum, (space, _)| sum.plus(area(space)));
        if best > total {
            best = total;
            best_dimension = dimension;
        }
    }
    sorted_by(&mut items, best_dimension, false);
    let mut buckets = bucketize(nodes, &items);
    sorted_by(&mut buckets, best_dimension, true);
    let children: Vec<usize> = buckets
        .into_iter()
        .map(|(_, members)| build(nodes, members))
        .collect();
    let space = space_of(nodes, &children);
    nodes.push(Node::Sub { space, children });
    nodes.len() - 1
}

pub fn quantize(value: f32) -> i64 {
    (value * 10_000.0f32) as i64
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn brute<T: Coord>(points: &[Space<T>], target: &[T; DIMENSIONS]) -> T {
        points
            .iter()
            .map(|p| distance(p, target))
            .fold(T::HIGHEST, smaller)
    }

    fn grid(n: i64) -> Vec<Space<i64>> {
        let mut points = Vec::new();
        for a in 0..n {
            for b in 0..n {
                let mut space = [Param::point(0); DIMENSIONS];
                space[0] = Param::new(a * 100, a * 100 + 99);
                space[1] = Param::new(b * 100, b * 100 + 99);
                space[2] = Param::point((a * 7 + b * 3) % 11 * 50);
                points.push(space);
            }
        }
        points
    }

    #[test]
    fn search_finds_a_nearest_point() {
        let points = grid(17);
        let tree = Tree::new(&points).unwrap();
        assert_eq!(tree.len(), points.len());
        let mut warm = Warm::default();
        let mut state = 0x1234_5678u64;
        for _ in 0..2000 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let mut target = [0i64; DIMENSIONS];
            for (i, t) in target.iter_mut().enumerate().take(3) {
                *t = ((state >> (i * 16)) & 0xffff) as i64 % 2200 - 100;
            }
            let found = tree.search(&target, &mut warm);
            assert_eq!(
                distance(&points[found], &target),
                brute(&points, &target),
                "{target:?}"
            );
        }
    }

    #[test]
    fn buckets_are_the_largest_power_of_ten_below_the_length() {
        assert_eq!(bucket_size(2), 1);
        assert_eq!(bucket_size(10), 1);
        assert_eq!(bucket_size(11), 10);
        assert_eq!(bucket_size(100), 10);
        assert_eq!(bucket_size(101), 100);
        assert_eq!(bucket_size(7594), 1000);
    }

    #[test]
    fn empty_lists_are_refused() {
        assert_eq!(Tree::<i64>::new(&[]), Err(TreeError::Empty));
    }

    #[test]
    fn quantization_truncates_like_a_float_product() {
        assert_eq!(quantize(-0.45), -4500);
        assert_eq!(quantize(0.3), 3000);
        assert_eq!(quantize(-0.19), -1900);
        assert_eq!(quantize(f32::INFINITY), i64::MAX);
        assert_eq!(quantize(f32::NAN), 0);
    }
}
