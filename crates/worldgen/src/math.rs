const WRAP_PERIOD: f64 = 33_554_432.0;
const LONG_LIMIT: f64 = 9_223_372_036_854_775_808.0;

pub fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

pub fn lerp2(tx: f64, ty: f64, v00: f64, v10: f64, v01: f64, v11: f64) -> f64 {
    lerp(ty, lerp(tx, v00, v10), lerp(tx, v01, v11))
}

#[allow(clippy::too_many_arguments)]
pub fn lerp3(
    tx: f64,
    ty: f64,
    tz: f64,
    v000: f64,
    v100: f64,
    v010: f64,
    v110: f64,
    v001: f64,
    v101: f64,
    v011: f64,
    v111: f64,
) -> f64 {
    lerp(
        tz,
        lerp2(tx, ty, v000, v100, v010, v110),
        lerp2(tx, ty, v001, v101, v011, v111),
    )
}

pub fn lazy_lerp(t: f64, a: f64, b: f64) -> f64 {
    if t == 0.0 {
        a
    } else if t == 1.0 {
        b
    } else {
        lerp(t, a, b)
    }
}

pub fn lazy_lerp2(tx: f64, ty: f64, v00: f64, v10: f64, v01: f64, v11: f64) -> f64 {
    if ty == 0.0 {
        lazy_lerp(tx, v00, v10)
    } else if ty == 1.0 {
        lazy_lerp(tx, v01, v11)
    } else {
        lerp(ty, lazy_lerp(tx, v00, v10), lazy_lerp(tx, v01, v11))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn lazy_lerp3(
    tx: f64,
    ty: f64,
    tz: f64,
    v000: f64,
    v100: f64,
    v010: f64,
    v110: f64,
    v001: f64,
    v101: f64,
    v011: f64,
    v111: f64,
) -> f64 {
    if tz == 0.0 {
        lazy_lerp2(tx, ty, v000, v100, v010, v110)
    } else if tz == 1.0 {
        lazy_lerp2(tx, ty, v001, v101, v011, v111)
    } else {
        lerp(
            tz,
            lazy_lerp2(tx, ty, v000, v100, v010, v110),
            lazy_lerp2(tx, ty, v001, v101, v011, v111),
        )
    }
}

pub fn clamped_lerp(a: f64, b: f64, t: f64) -> f64 {
    if t < 0.0 {
        a
    } else if t > 1.0 {
        b
    } else {
        lerp(t, a, b)
    }
}

pub fn inverse_lerp(value: f64, a: f64, b: f64) -> f64 {
    (value - a) / (b - a)
}

pub fn clamped_map(value: f64, from_a: f64, from_b: f64, to_a: f64, to_b: f64) -> f64 {
    clamped_lerp(to_a, to_b, inverse_lerp(value, from_a, from_b))
}

pub fn smoothstep(x: f64) -> f64 {
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

pub fn java_min(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        a
    } else if b.is_nan() {
        b
    } else if a == b {
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

pub fn java_max(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        a
    } else if b.is_nan() {
        b
    } else if a == b {
        if a.is_sign_positive() { a } else { b }
    } else if a > b {
        a
    } else {
        b
    }
}

pub fn clamp(value: f64, min: f64, max: f64) -> f64 {
    java_max(min, java_min(max, value))
}

pub fn floor_int(value: f64) -> i32 {
    value.floor() as i32
}

pub fn floor_long(value: f64) -> f64 {
    value.floor().clamp(-LONG_LIMIT, LONG_LIMIT)
}

pub fn wrap(value: f64) -> f64 {
    value - floor_long(value / WRAP_PERIOD + 0.5) * WRAP_PERIOD
}

pub fn pow2(exponent: i32) -> f64 {
    let biased = exponent.clamp(-1022, 1023) + 1023;
    f64::from_bits((biased as u64) << 52)
}

pub fn round32(value: f64) -> f64 {
    f64::from(value as f32)
}

pub fn float_lerp(t: f64, a: f64, b: f64) -> f64 {
    round32(a + round32(t * round32(b - a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powers_of_two_are_exact() {
        let mut expected = 1.0f64;
        for exponent in 0..60 {
            assert_eq!(pow2(exponent), expected);
            assert_eq!(pow2(-exponent), 1.0 / expected);
            expected *= 2.0;
        }
    }

    #[test]
    fn floors_saturate_like_java() {
        assert_eq!(floor_int(-0.5), -1);
        assert_eq!(floor_int(3.0), 3);
        assert_eq!(floor_int(1e300), i32::MAX);
        assert_eq!(floor_int(-1e300), i32::MIN);
        assert_eq!(floor_int(f64::NAN), 0);
        assert_eq!(floor_long(1e300), LONG_LIMIT);
        assert_eq!(wrap(f64::INFINITY), f64::INFINITY);
        assert!(wrap(f64::NAN).is_nan());
        assert_eq!(wrap(33_554_432.0 * 3.0 + 5.0), 5.0);
    }

    #[test]
    fn java_min_max_signed_zero_and_nan() {
        assert!(java_min(0.0, -0.0).is_sign_negative());
        assert!(java_max(-0.0, 0.0).is_sign_positive());
        assert!(java_min(f64::NAN, 1.0).is_nan());
        assert!(java_max(1.0, f64::NAN).is_nan());
        assert_eq!(clamp(5.0, -1.0, 1.0), 1.0);
        assert_eq!(clamp(-5.0, -1.0, 1.0), -1.0);
        assert!(clamp(f64::NAN, -1.0, 1.0).is_nan());
    }
}
