use super::dsl::*;
use super::router::Name;
use crate::density::Axis;

pub const SOURCE: &str = "read from Java 26.3 data generator output";

pub const SURFACE_LEVEL_LOWER_BOUND: i32 = -64;
pub const SURFACE_LEVEL_CELL_HEIGHT: i32 = 8;
pub const CHUNK_SURFACE_CELL_WIDTH: i32 = 16;

pub fn barrier() -> F {
    noise("minecraft:aquifer_barrier", 1.0, 0.5)
}

pub fn fluid_level_floodedness() -> F {
    noise("minecraft:aquifer_fluid_level_floodedness", 1.0, 0.67)
}

pub fn fluid_level_spread() -> F {
    noise(
        "minecraft:aquifer_fluid_level_spread",
        1.0,
        0.7142857142857143,
    )
}

pub fn lava() -> F {
    noise("minecraft:aquifer_lava", 1.0, 1.0)
}

pub fn exclusion() -> F {
    min(
        sub(c(-0.225), named(Name::Erosion)),
        max(sub(named(Name::Depth), c(0.9)), c(0.0)),
    )
}

pub fn surface_level_density() -> F {
    add(
        lerp(
            gradient(Axis::Y, -64, -40, 0.0, 1.0),
            c(0.1171875),
            lerp(
                gradient(Axis::Y, 240, 256, 1.0, 0.0),
                c(-0.078125),
                clamp(
                    add(
                        mul(
                            quarter_negative(mul(
                                add(gradient(Axis::Y, -64, 320, 1.5, -1.5), named(Name::Offset)),
                                named(Name::Factor),
                            )),
                            c(4.0),
                        ),
                        c(-0.703125),
                    ),
                    -64.0,
                    64.0,
                ),
            ),
        ),
        c(-0.390625),
    )
}

pub fn surface_level_upper_bound() -> F {
    clamp(
        add(
            mul(
                sub(div(c(0.2734375), named(Name::Factor)), named(Name::Offset)),
                c(-128.0),
            ),
            c(128.0),
        ),
        -40.0,
        320.0,
    )
}
