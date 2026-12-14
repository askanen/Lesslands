use super::Block;
use super::field::Noise;
use crate::density::Precision;
use crate::rng::Xoroshiro;
use crate::vanilla::VanillaError;

pub const BANDS: usize = 192;
pub const BANDS_RANDOM: &str = "minecraft:clay_bands";
pub const BANDS_OFFSET_NOISE: &str = "minecraft:clay_bands_offset";

#[derive(Debug, Clone)]
pub struct Bands {
    bands: Vec<Block>,
    offset: Noise,
}

fn next(random: &mut Xoroshiro, bound: i32) -> usize {
    usize::try_from(random.next_int_bounded(bound)).unwrap_or(0)
}

fn paint(
    bands: &mut [Block],
    random: &mut Xoroshiro,
    count: usize,
    length: (i32, i32),
    block: Block,
) {
    for _ in 0..count {
        let len = length.0 as usize + next(random, length.1 - length.0 + 1);
        let start = next(random, BANDS as i32);
        for i in start..(start + len).min(BANDS) {
            if let Some(slot) = bands.get_mut(i) {
                *slot = block;
            }
        }
    }
}

impl Bands {
    pub fn new(seed: i64, precision: Precision) -> Result<Self, VanillaError> {
        Ok(Self::build(
            seed,
            Noise::new(seed, BANDS_OFFSET_NOISE, precision)?,
        ))
    }

    pub fn reseeded(&self, seed: i64) -> Self {
        Self::build(seed, self.offset.reseeded(seed))
    }

    fn build(seed: i64, offset: Noise) -> Self {
        let mut random = Xoroshiro::from_seed(seed)
            .fork_positional()
            .from_hash_of(BANDS_RANDOM);
        let mut bands = vec![Block::Terracotta; BANDS];
        let mut i = 0;
        while i < BANDS {
            i += 1 + next(&mut random, 5);
            if let Some(slot) = bands.get_mut(i) {
                *slot = Block::OrangeTerracotta;
            }
        }
        let count = 2 + next(&mut random, 3);
        paint(
            &mut bands,
            &mut random,
            count,
            (1, 3),
            Block::YellowTerracotta,
        );
        let count = 2 + next(&mut random, 3);
        paint(
            &mut bands,
            &mut random,
            count,
            (2, 3),
            Block::BrownTerracotta,
        );
        let count = 2 + next(&mut random, 3);
        paint(&mut bands, &mut random, count, (1, 3), Block::RedTerracotta);
        let count = 3 + next(&mut random, 3);
        let mut start = 0;
        for _ in 0..count {
            start += 4 + next(&mut random, 16);
            if start >= BANDS {
                break;
            }
            let wide = random.next_int_bounded(2) == 0;
            let len = if wide { 2 } else { 1 };
            for j in start..(start + len).min(BANDS) {
                if let Some(slot) = bands.get_mut(j) {
                    *slot = Block::WhiteTerracotta;
                }
            }
            for edge in [start.checked_sub(1), Some(start + len)]
                .into_iter()
                .flatten()
            {
                if random.next_boolean()
                    && let Some(slot) = bands.get_mut(edge)
                {
                    *slot = Block::LightGrayTerracotta;
                }
            }
        }
        Self { bands, offset }
    }

    pub fn offset(&self, x: i32, z: i32) -> i32 {
        (self.offset.sample(f64::from(x), 0.0, f64::from(z)) * 4.0).round() as i32
    }

    pub fn at(&self, y: i32) -> Block {
        let index = y.rem_euclid(BANDS as i32) as usize;
        self.bands.get(index).copied().unwrap_or(Block::Terracotta)
    }

    pub fn blocks(&self) -> &[Block] {
        &self.bands
    }
}
