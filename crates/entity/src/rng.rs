#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range_u8(&mut self, min: u8, max: u8) -> u8 {
        if max <= min {
            return min;
        }
        let span = u64::from(max - min) + 1;
        min + (self.next_u64() % span) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_stay_in_range_and_repeat_per_seed() {
        let mut a = Rng::new(7);
        let mut b = Rng::new(7);
        for _ in 0..1000 {
            let f = a.next_f32();
            assert!((0.0..1.0).contains(&f));
            assert_eq!(f, b.next_f32());
            let n = a.range_u8(4, 9);
            assert!((4..=9).contains(&n));
            b.range_u8(4, 9);
        }
        assert_eq!(a.range_u8(5, 5), 5);
        assert_eq!(a.range_u8(9, 2), 9);
    }

    #[test]
    fn every_value_of_a_range_comes_up() {
        let mut r = Rng::new(1);
        let mut seen = [false; 6];
        for _ in 0..200 {
            if let Some(s) = seen.get_mut(usize::from(r.range_u8(4, 9) - 4)) {
                *s = true;
            }
        }
        assert!(seen.iter().all(|s| *s));
    }
}
