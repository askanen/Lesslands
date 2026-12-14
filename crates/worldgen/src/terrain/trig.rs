use std::f64::consts::PI;
use std::sync::OnceLock;

const SIZE: usize = 65_536;
const SCALE: f64 = SIZE as f64 / (2.0 * PI);

fn series(x: f64) -> f64 {
    let x2 = x * x;
    let mut term = x;
    let mut sum = x;
    let mut n = 1.0;
    for _ in 0..12 {
        term = -term * x2 / ((n + 1.0) * (n + 2.0));
        sum += term;
        n += 2.0;
    }
    sum
}

fn exact_sin(index: usize) -> f64 {
    let quarter = SIZE / 4;
    let (folded, sign) = match index / quarter {
        0 => (index, 1.0),
        1 => (2 * quarter - index, 1.0),
        2 => (index - 2 * quarter, -1.0),
        _ => (SIZE - index, -1.0),
    };
    sign * series(folded as f64 * 2.0 * PI / SIZE as f64)
}

fn table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| (0..SIZE).map(|i| exact_sin(i) as f32).collect())
}

fn lookup(index: i64) -> f64 {
    let i = (index & (SIZE as i64 - 1)) as usize;
    table().get(i).copied().map_or(0.0, f64::from)
}

pub fn sin(x: f64) -> f64 {
    lookup((x * SCALE) as i64)
}

pub fn cos(x: f64) -> f64 {
    lookup((x * SCALE + SIZE as f64 / 4.0) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_known_values() {
        assert_eq!(sin(0.0), 0.0);
        assert!((sin(PI / 2.0) - 1.0).abs() < 1e-7);
        assert!((cos(0.0) - 1.0).abs() < 1e-7);
        assert!((sin(PI / 6.0) - 0.5).abs() < 1e-4);
        assert!((cos(PI) + 1.0).abs() < 1e-7);
        assert!((sin(-PI / 2.0) + 1.0).abs() < 1e-7);
        for i in 0..SIZE {
            assert!(exact_sin(i).abs() <= 1.0 + 1e-12);
        }
        assert!((exact_sin(SIZE / 8) - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12);
    }
}
