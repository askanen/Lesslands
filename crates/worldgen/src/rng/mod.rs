mod java;
mod md5;
mod xoroshiro;

pub use java::{JavaPositional, JavaRandom};
pub use md5::md5;
pub use xoroshiro::{Xoroshiro, XoroshiroPositional, hash_halves};

pub trait RandomSource {
    fn next_int_bounded(&mut self, bound: i32) -> i32;
    fn next_double(&mut self) -> f64;
    fn consume(&mut self, count: u32);
}

pub fn position_seed(x: i32, y: i32, z: i32) -> i64 {
    let mut seed = i64::from(x.wrapping_mul(3_129_871))
        ^ i64::from(z).wrapping_mul(116_129_781)
        ^ i64::from(y);
    seed = seed
        .wrapping_mul(seed)
        .wrapping_mul(42_317_861)
        .wrapping_add(seed.wrapping_mul(11));
    seed >> 16
}
