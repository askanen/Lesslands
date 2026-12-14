use super::md5::md5;
use super::{RandomSource, position_seed};

const SILVER_RATIO: u64 = 0x6a09_e667_f3bc_c909;
const GOLDEN_RATIO: u64 = 0x9e37_79b9_7f4a_7c15;
const STAFFORD_1: u64 = 0xbf58_476d_1ce4_e5b9;
const STAFFORD_2: u64 = 0x94d0_49bb_1331_11eb;
const FLOAT_UNIT: f32 = 1.0 / 16_777_216.0;
const DOUBLE_UNIT: f64 = 1.0 / 9_007_199_254_740_992.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Xoroshiro {
    lo: u64,
    hi: u64,
}

fn mix_stafford_13(value: u64) -> u64 {
    let value = (value ^ (value >> 30)).wrapping_mul(STAFFORD_1);
    let value = (value ^ (value >> 27)).wrapping_mul(STAFFORD_2);
    value ^ (value >> 31)
}

impl Xoroshiro {
    pub const fn from_state(lo: u64, hi: u64) -> Self {
        Self { lo, hi }
    }

    pub fn from_seed(seed: i64) -> Self {
        let lo = (seed as u64) ^ SILVER_RATIO;
        let hi = lo.wrapping_add(GOLDEN_RATIO);
        Self {
            lo: mix_stafford_13(lo),
            hi: mix_stafford_13(hi),
        }
    }

    pub const fn state(&self) -> (u64, u64) {
        (self.lo, self.hi)
    }

    pub fn next_u64(&mut self) -> u64 {
        let lo = self.lo;
        let mut hi = self.hi;
        let value = lo.wrapping_add(hi).rotate_left(17).wrapping_add(lo);
        hi ^= lo;
        self.lo = lo.rotate_left(49) ^ hi ^ (hi << 21);
        self.hi = hi.rotate_left(28);
        value
    }

    pub fn next_long(&mut self) -> i64 {
        self.next_u64() as i64
    }

    pub fn next_int(&mut self) -> i32 {
        self.next_u64() as u32 as i32
    }

    pub fn next_bits(&mut self, bits: u32) -> u64 {
        self.next_u64() >> (64 - bits.clamp(1, 64))
    }

    pub fn next_int_bounded(&mut self, bound: i32) -> i32 {
        let Ok(bound) = u32::try_from(bound) else {
            return 0;
        };
        if bound == 0 {
            return 0;
        }
        let wide = u64::from(bound);
        let mut product = (self.next_u64() & 0xffff_ffff) * wide;
        if (product as u32) < bound {
            let threshold = bound.wrapping_neg() % bound;
            while (product as u32) < threshold {
                product = (self.next_u64() & 0xffff_ffff) * wide;
            }
        }
        (product >> 32) as i32
    }

    pub fn next_float(&mut self) -> f32 {
        (self.next_bits(24) as f32) * FLOAT_UNIT
    }

    pub fn next_double(&mut self) -> f64 {
        (self.next_bits(53) as f64) * DOUBLE_UNIT
    }

    pub fn next_boolean(&mut self) -> bool {
        self.next_u64() & 1 != 0
    }

    pub fn consume(&mut self, count: u32) {
        for _ in 0..count {
            self.next_u64();
        }
    }

    pub fn fork(&mut self) -> Self {
        let lo = self.next_u64();
        let hi = self.next_u64();
        Self { lo, hi }
    }

    pub fn fork_positional(&mut self) -> XoroshiroPositional {
        let lo = self.next_u64();
        let hi = self.next_u64();
        XoroshiroPositional { lo, hi }
    }
}

impl RandomSource for Xoroshiro {
    fn next_int_bounded(&mut self, bound: i32) -> i32 {
        Xoroshiro::next_int_bounded(self, bound)
    }

    fn next_double(&mut self) -> f64 {
        Xoroshiro::next_double(self)
    }

    fn consume(&mut self, count: u32) {
        Xoroshiro::consume(self, count);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XoroshiroPositional {
    lo: u64,
    hi: u64,
}

impl XoroshiroPositional {
    pub const fn from_state(lo: u64, hi: u64) -> Self {
        Self { lo, hi }
    }

    pub const fn seed_key(&self) -> (u64, u64) {
        (self.lo, self.hi)
    }

    pub fn at(&self, x: i32, y: i32, z: i32) -> Xoroshiro {
        Xoroshiro {
            lo: (position_seed(x, y, z) as u64) ^ self.lo,
            hi: self.hi,
        }
    }

    pub fn from_hash_of(&self, name: &str) -> Xoroshiro {
        let (lo, hi) = hash_halves(name);
        Xoroshiro {
            lo: lo ^ self.lo,
            hi: hi ^ self.hi,
        }
    }
}

pub fn hash_halves(name: &str) -> (u64, u64) {
    let digest = md5(name.as_bytes());
    let mut lo = [0u8; 8];
    let mut hi = [0u8; 8];
    for (i, byte) in digest.into_iter().enumerate() {
        if let Some(slot) = lo.get_mut(i) {
            *slot = byte;
        } else if let Some(slot) = hi.get_mut(i - 8) {
            *slot = byte;
        }
    }
    (u64::from_be_bytes(lo), u64::from_be_bytes(hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubiomes_octave_hashes() {
        let table = [
            ("octave_-12", 0xb198_de63_a801_2672, 0x7b84_cad4_3ef7_b5a8),
            ("octave_-7", 0xf112_6812_8982_754f, 0x257a_1d67_0430_b0aa),
            ("octave_-1", 0xdffa_22b5_34c5_f608, 0xb9b6_7517_d366_5ca9),
            ("octave_0", 0xd507_0808_6cef_4d7c, 0x6e16_51ec_c7f4_3309),
        ];
        for (name, lo, hi) in table {
            assert_eq!(hash_halves(name), (lo, hi), "{name}");
        }
    }

    #[test]
    fn bounded_values_stay_in_range() {
        let mut random = Xoroshiro::from_seed(-1);
        for bound in [1, 2, 3, 7, 100, 1 << 30, i32::MAX] {
            for _ in 0..64 {
                let value = random.next_int_bounded(bound);
                assert!((0..bound).contains(&value));
            }
        }
        assert_eq!(random.next_int_bounded(0), 0);
        assert_eq!(random.next_int_bounded(-5), 0);
    }

    #[test]
    fn consume_matches_drawing() {
        let mut a = Xoroshiro::from_seed(42);
        let mut b = a;
        a.consume(262);
        for _ in 0..262 {
            b.next_u64();
        }
        assert_eq!(a, b);
    }
}
