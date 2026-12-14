use super::{RandomSource, position_seed};

const MULTIPLIER: u64 = 0x5_deec_e66d;
const INCREMENT: u64 = 0xb;
const MASK: u64 = (1 << 48) - 1;
const FLOAT_UNIT: f32 = 1.0 / 16_777_216.0;
const DOUBLE_UNIT: f64 = 1.0 / 9_007_199_254_740_992.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JavaRandom {
    seed: u64,
}

impl JavaRandom {
    pub fn new(seed: i64) -> Self {
        Self {
            seed: ((seed as u64) ^ MULTIPLIER) & MASK,
        }
    }

    pub fn set_seed(&mut self, seed: i64) {
        *self = Self::new(seed);
    }

    pub const fn scrambled_seed(&self) -> u64 {
        self.seed
    }

    fn advance(&mut self) {
        self.seed = self.seed.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT) & MASK;
    }

    pub fn next(&mut self, bits: u32) -> i32 {
        self.advance();
        (self.seed >> (48 - bits.clamp(1, 32))) as u32 as i32
    }

    pub fn next_int(&mut self) -> i32 {
        self.next(32)
    }

    pub fn next_int_bounded(&mut self, bound: i32) -> i32 {
        if bound <= 0 {
            return 0;
        }
        if bound.isolate_lowest_one() == bound {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }

    pub fn next_long(&mut self) -> i64 {
        let high = i64::from(self.next(32));
        let low = i64::from(self.next(32));
        (high << 32).wrapping_add(low)
    }

    pub fn next_boolean(&mut self) -> bool {
        self.next(1) != 0
    }

    pub fn next_float(&mut self) -> f32 {
        self.next(24) as f32 * FLOAT_UNIT
    }

    pub fn next_double(&mut self) -> f64 {
        let high = i64::from(self.next(26));
        let low = i64::from(self.next(27));
        ((high << 27) + low) as f64 * DOUBLE_UNIT
    }

    pub fn consume(&mut self, count: u32) {
        for _ in 0..count {
            self.advance();
        }
    }

    pub fn fork(&mut self) -> Self {
        Self::new(self.next_long())
    }

    pub fn fork_positional(&mut self) -> JavaPositional {
        JavaPositional {
            seed: self.next_long(),
        }
    }
}

impl RandomSource for JavaRandom {
    fn next_int_bounded(&mut self, bound: i32) -> i32 {
        JavaRandom::next_int_bounded(self, bound)
    }

    fn next_double(&mut self) -> f64 {
        JavaRandom::next_double(self)
    }

    fn consume(&mut self, count: u32) {
        JavaRandom::consume(self, count);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JavaPositional {
    seed: i64,
}

impl JavaPositional {
    pub const fn seed(&self) -> i64 {
        self.seed
    }

    pub fn at(&self, x: i32, y: i32, z: i32) -> JavaRandom {
        JavaRandom::new(position_seed(x, y, z) ^ self.seed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_se_documented_sequence() {
        let mut random = JavaRandom::new(0);
        assert_eq!(random.next_int(), -1_155_484_576);
        assert_eq!(random.next_int(), -723_955_400);
        let mut random = JavaRandom::new(42);
        assert_eq!(random.next_int_bounded(10), 0);
        assert_eq!(random.next_int_bounded(10), 3);
    }

    #[test]
    fn bounded_values_stay_in_range() {
        let mut random = JavaRandom::new(-7);
        for bound in [1, 2, 3, 64, 100, 1_000_003, i32::MAX] {
            for _ in 0..64 {
                assert!((0..bound).contains(&random.next_int_bounded(bound)));
            }
        }
        assert_eq!(random.next_int_bounded(0), 0);
        assert_eq!(random.next_int_bounded(i32::MIN), 0);
    }
}
