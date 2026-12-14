use super::dsl::*;
use crate::density::Axis;

pub const SOURCE: &str = "read from Java 26.3 data generator output";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Name {
    ShiftX,
    ShiftZ,
    Temperature,
    Vegetation,
    Continents,
    Erosion,
    Ridges,
    RidgesFolded,
    Offset,
    Depth,
    Jaggedness,
    Factor,
    Base3dNoise,
    SlopedCheese,
    SpaghettiRoughnessFunction,
    Entrances,
    Spaghetti2dThicknessModulator,
    Spaghetti2d,
    Pillars,
    Y,
    Noodle,
    FinalDensity,
}

impl Name {
    pub fn id(self) -> &'static str {
        match self {
            Self::ShiftX => "minecraft:shift_x",
            Self::ShiftZ => "minecraft:shift_z",
            Self::Temperature => "minecraft:overworld/temperature",
            Self::Vegetation => "minecraft:overworld/vegetation",
            Self::Continents => "minecraft:overworld/continents",
            Self::Erosion => "minecraft:overworld/erosion",
            Self::Ridges => "minecraft:overworld/ridges",
            Self::RidgesFolded => "minecraft:overworld/ridges_folded",
            Self::Offset => "minecraft:overworld/offset",
            Self::Depth => "minecraft:overworld/depth",
            Self::Jaggedness => "minecraft:overworld/jaggedness",
            Self::Factor => "minecraft:overworld/factor",
            Self::Base3dNoise => "minecraft:overworld/base_3d_noise",
            Self::SlopedCheese => "minecraft:overworld/sloped_cheese",
            Self::SpaghettiRoughnessFunction => {
                "minecraft:overworld/caves/spaghetti_roughness_function"
            }
            Self::Entrances => "minecraft:overworld/caves/entrances",
            Self::Spaghetti2dThicknessModulator => {
                "minecraft:overworld/caves/spaghetti_2d_thickness_modulator"
            }
            Self::Spaghetti2d => "minecraft:overworld/caves/spaghetti_2d",
            Self::Pillars => "minecraft:overworld/caves/pillars",
            Self::Y => "minecraft:y",
            Self::Noodle => "minecraft:overworld/caves/noodle",
            Self::FinalDensity => "minecraft:overworld/final_density",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Router {
    pub temperature: Name,
    pub vegetation: Name,
    pub continents: Name,
    pub erosion: Name,
    pub depth: Name,
    pub ridges: Name,
    pub final_density: Name,
}

pub const ROUTER: Router = Router {
    temperature: Name::Temperature,
    vegetation: Name::Vegetation,
    continents: Name::Continents,
    erosion: Name::Erosion,
    depth: Name::Depth,
    ridges: Name::Ridges,
    final_density: Name::FinalDensity,
};

pub fn definitions() -> Vec<(Name, F)> {
    vec![
        (Name::ShiftX, cache(shift_a("minecraft:offset"))),
        (Name::ShiftZ, cache(shift_b("minecraft:offset"))),
        (
            Name::Temperature,
            shifted_noise(
                "minecraft:temperature",
                0.25,
                0.0,
                named(Name::ShiftX),
                named(Name::ShiftZ),
            ),
        ),
        (
            Name::Vegetation,
            shifted_noise(
                "minecraft:vegetation",
                0.25,
                0.0,
                named(Name::ShiftX),
                named(Name::ShiftZ),
            ),
        ),
        (
            Name::Continents,
            cache(shifted_noise(
                "minecraft:continentalness",
                0.25,
                0.0,
                named(Name::ShiftX),
                named(Name::ShiftZ),
            )),
        ),
        (
            Name::Erosion,
            cache(shifted_noise(
                "minecraft:erosion",
                0.25,
                0.0,
                named(Name::ShiftX),
                named(Name::ShiftZ),
            )),
        ),
        (
            Name::Ridges,
            cache(shifted_noise(
                "minecraft:ridge",
                0.25,
                0.0,
                named(Name::ShiftX),
                named(Name::ShiftZ),
            )),
        ),
        (
            Name::RidgesFolded,
            mul(
                add(
                    abs(add(abs(named(Name::Ridges)), c(-0.6666667))),
                    c(-0.33333334),
                ),
                c(-3.0),
            ),
        ),
        (
            Name::Offset,
            cache(lerp(
                blend_alpha(),
                blend_offset(),
                add(
                    c(-0.50375),
                    spline(
                        named(Name::Continents),
                        vec![
                            p(-1.1, v(0.044), 0.0),
                            p(-1.02, v(-0.2222), 0.0),
                            p(-0.51, v(-0.2222), 0.0),
                            p(-0.44, v(-0.12), 0.0),
                            p(-0.18, v(-0.12), 0.0),
                            p(
                                -0.16,
                                sp(
                                    named(Name::Erosion),
                                    vec![
                                        p(
                                            -0.85,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.08880186), 0.38940096),
                                                    p(1.0, v(0.69000006), 0.38940096),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.7,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.115760356), 0.37788022),
                                                    p(1.0, v(0.6400001), 0.37788022),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.4,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.2222), 0.0),
                                                    p(-0.75, v(-0.2222), 0.0),
                                                    p(-0.65, v(0.0), 0.0),
                                                    p(0.5954547, v(2.9802322e-8), 0.0),
                                                    p(0.6054547, v(2.9802322e-8), 0.2534563),
                                                    p(1.0, v(0.100000024), 0.2534563),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.35,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.3), 0.5),
                                                    p(-0.4, v(0.05), 0.0),
                                                    p(0.0, v(0.05), 0.0),
                                                    p(0.4, v(0.05), 0.0),
                                                    p(1.0, v(0.060000002), 0.007000001),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.1,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.15), 0.5),
                                                    p(-0.4, v(0.0), 0.0),
                                                    p(0.0, v(0.0), 0.0),
                                                    p(0.4, v(0.05), 0.1),
                                                    p(1.0, v(0.060000002), 0.007000001),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.2,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.15), 0.5),
                                                    p(-0.4, v(0.0), 0.0),
                                                    p(0.0, v(0.0), 0.0),
                                                    p(0.4, v(0.0), 0.0),
                                                    p(1.0, v(0.0), 0.0),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.7,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.02), 0.0),
                                                    p(-0.4, v(-0.03), 0.0),
                                                    p(0.0, v(-0.03), 0.0),
                                                    p(0.4, v(0.0), 0.06),
                                                    p(1.0, v(0.0), 0.0),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                    ],
                                ),
                                0.0,
                            ),
                            p(
                                -0.15,
                                sp(
                                    named(Name::Erosion),
                                    vec![
                                        p(
                                            -0.85,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.08880186), 0.38940096),
                                                    p(1.0, v(0.69000006), 0.38940096),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.7,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.115760356), 0.37788022),
                                                    p(1.0, v(0.6400001), 0.37788022),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.4,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.2222), 0.0),
                                                    p(-0.75, v(-0.2222), 0.0),
                                                    p(-0.65, v(0.0), 0.0),
                                                    p(0.5954547, v(2.9802322e-8), 0.0),
                                                    p(0.6054547, v(2.9802322e-8), 0.2534563),
                                                    p(1.0, v(0.100000024), 0.2534563),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.35,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.3), 0.5),
                                                    p(-0.4, v(0.05), 0.0),
                                                    p(0.0, v(0.05), 0.0),
                                                    p(0.4, v(0.05), 0.0),
                                                    p(1.0, v(0.060000002), 0.007000001),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.1,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.15), 0.5),
                                                    p(-0.4, v(0.0), 0.0),
                                                    p(0.0, v(0.0), 0.0),
                                                    p(0.4, v(0.05), 0.1),
                                                    p(1.0, v(0.060000002), 0.007000001),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.2,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.15), 0.5),
                                                    p(-0.4, v(0.0), 0.0),
                                                    p(0.0, v(0.0), 0.0),
                                                    p(0.4, v(0.0), 0.0),
                                                    p(1.0, v(0.0), 0.0),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.7,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.02), 0.0),
                                                    p(-0.4, v(-0.03), 0.0),
                                                    p(0.0, v(-0.03), 0.0),
                                                    p(0.4, v(0.0), 0.06),
                                                    p(1.0, v(0.0), 0.0),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                    ],
                                ),
                                0.0,
                            ),
                            p(
                                -0.1,
                                sp(
                                    named(Name::Erosion),
                                    vec![
                                        p(
                                            -0.85,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.08880186), 0.38940096),
                                                    p(1.0, v(0.69000006), 0.38940096),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.7,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.115760356), 0.37788022),
                                                    p(1.0, v(0.6400001), 0.37788022),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.4,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.2222), 0.0),
                                                    p(-0.75, v(-0.2222), 0.0),
                                                    p(-0.65, v(0.0), 0.0),
                                                    p(0.5954547, v(2.9802322e-8), 0.0),
                                                    p(0.6054547, v(2.9802322e-8), 0.2534563),
                                                    p(1.0, v(0.100000024), 0.2534563),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.35,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.25), 0.5),
                                                    p(-0.4, v(0.05), 0.0),
                                                    p(0.0, v(0.05), 0.0),
                                                    p(0.4, v(0.05), 0.0),
                                                    p(1.0, v(0.060000002), 0.007000001),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.1,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.1), 0.5),
                                                    p(-0.4, v(0.001), 0.01),
                                                    p(0.0, v(0.003), 0.01),
                                                    p(0.4, v(0.05), 0.094000004),
                                                    p(1.0, v(0.060000002), 0.007000001),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.2,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.1), 0.5),
                                                    p(-0.4, v(0.01), 0.0),
                                                    p(0.0, v(0.01), 0.0),
                                                    p(0.4, v(0.03), 0.04),
                                                    p(1.0, v(0.1), 0.049),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.7,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.02), 0.0),
                                                    p(-0.4, v(-0.03), 0.0),
                                                    p(0.0, v(-0.03), 0.0),
                                                    p(0.4, v(0.03), 0.12),
                                                    p(1.0, v(0.1), 0.049),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                    ],
                                ),
                                0.0,
                            ),
                            p(
                                0.25,
                                sp(
                                    named(Name::Erosion),
                                    vec![
                                        p(
                                            -0.85,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(0.20235021), 0.0),
                                                    p(0.0, v(0.7161751), 0.5138249),
                                                    p(1.0, v(1.23), 0.5138249),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.7,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(0.2), 0.0),
                                                    p(0.0, v(0.44682026), 0.43317974),
                                                    p(1.0, v(0.88), 0.43317974),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.4,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(0.2), 0.0),
                                                    p(0.0, v(0.30829495), 0.3917051),
                                                    p(1.0, v(0.70000005), 0.3917051),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.35,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.25), 0.5),
                                                    p(-0.4, v(0.35), 0.0),
                                                    p(0.0, v(0.35), 0.0),
                                                    p(0.4, v(0.35), 0.0),
                                                    p(1.0, v(0.42000002), 0.049000014),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.1,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.1), 0.5),
                                                    p(-0.4, v(0.0069999998), 0.07),
                                                    p(0.0, v(0.021), 0.07),
                                                    p(0.4, v(0.35), 0.658),
                                                    p(1.0, v(0.42000002), 0.049000014),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.2,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.1), 0.5),
                                                    p(-0.4, v(0.01), 0.0),
                                                    p(0.0, v(0.01), 0.0),
                                                    p(0.4, v(0.03), 0.04),
                                                    p(1.0, v(0.1), 0.049),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.4,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.1), 0.5),
                                                    p(-0.4, v(0.01), 0.0),
                                                    p(0.0, v(0.01), 0.0),
                                                    p(0.4, v(0.03), 0.04),
                                                    p(1.0, v(0.1), 0.049),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.45,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.1), 0.0),
                                                    p(
                                                        -0.4,
                                                        sp(
                                                            named(Name::RidgesFolded),
                                                            vec![
                                                                p(-1.0, v(-0.1), 0.5),
                                                                p(-0.4, v(0.01), 0.0),
                                                                p(0.0, v(0.01), 0.0),
                                                                p(0.4, v(0.03), 0.04),
                                                                p(1.0, v(0.1), 0.049),
                                                            ],
                                                        ),
                                                        0.0,
                                                    ),
                                                    p(0.0, v(0.17), 0.0),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.55,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.1), 0.0),
                                                    p(
                                                        -0.4,
                                                        sp(
                                                            named(Name::RidgesFolded),
                                                            vec![
                                                                p(-1.0, v(-0.1), 0.5),
                                                                p(-0.4, v(0.01), 0.0),
                                                                p(0.0, v(0.01), 0.0),
                                                                p(0.4, v(0.03), 0.04),
                                                                p(1.0, v(0.1), 0.049),
                                                            ],
                                                        ),
                                                        0.0,
                                                    ),
                                                    p(0.0, v(0.17), 0.0),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.58,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.1), 0.5),
                                                    p(-0.4, v(0.01), 0.0),
                                                    p(0.0, v(0.01), 0.0),
                                                    p(0.4, v(0.03), 0.04),
                                                    p(1.0, v(0.1), 0.049),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.7,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.02), 0.0),
                                                    p(-0.4, v(-0.03), 0.0),
                                                    p(0.0, v(-0.03), 0.0),
                                                    p(0.4, v(0.03), 0.12),
                                                    p(1.0, v(0.1), 0.049),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                    ],
                                ),
                                0.0,
                            ),
                            p(
                                1.0,
                                sp(
                                    named(Name::Erosion),
                                    vec![
                                        p(
                                            -0.85,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(0.34792626), 0.0),
                                                    p(0.0, v(0.9239631), 0.5760369),
                                                    p(1.0, v(1.5), 0.5760369),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.7,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(0.2), 0.0),
                                                    p(0.0, v(0.5391705), 0.4608295),
                                                    p(1.0, v(1.0), 0.4608295),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.4,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(0.2), 0.0),
                                                    p(0.0, v(0.5391705), 0.4608295),
                                                    p(1.0, v(1.0), 0.4608295),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.35,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.2), 0.5),
                                                    p(-0.4, v(0.5), 0.0),
                                                    p(0.0, v(0.5), 0.0),
                                                    p(0.4, v(0.5), 0.0),
                                                    p(1.0, v(0.6), 0.070000015),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            -0.1,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.05), 0.5),
                                                    p(-0.4, v(0.01), 0.099999994),
                                                    p(0.0, v(0.03), 0.099999994),
                                                    p(0.4, v(0.5), 0.94),
                                                    p(1.0, v(0.6), 0.070000015),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.2,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.05), 0.5),
                                                    p(-0.4, v(0.01), 0.0),
                                                    p(0.0, v(0.01), 0.0),
                                                    p(0.4, v(0.03), 0.04),
                                                    p(1.0, v(0.1), 0.049),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.4,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.05), 0.5),
                                                    p(-0.4, v(0.01), 0.0),
                                                    p(0.0, v(0.01), 0.0),
                                                    p(0.4, v(0.03), 0.04),
                                                    p(1.0, v(0.1), 0.049),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.45,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.05), 0.0),
                                                    p(
                                                        -0.4,
                                                        sp(
                                                            named(Name::RidgesFolded),
                                                            vec![
                                                                p(-1.0, v(-0.05), 0.5),
                                                                p(-0.4, v(0.01), 0.0),
                                                                p(0.0, v(0.01), 0.0),
                                                                p(0.4, v(0.03), 0.04),
                                                                p(1.0, v(0.1), 0.049),
                                                            ],
                                                        ),
                                                        0.0,
                                                    ),
                                                    p(0.0, v(0.17), 0.0),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.55,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.05), 0.0),
                                                    p(
                                                        -0.4,
                                                        sp(
                                                            named(Name::RidgesFolded),
                                                            vec![
                                                                p(-1.0, v(-0.05), 0.5),
                                                                p(-0.4, v(0.01), 0.0),
                                                                p(0.0, v(0.01), 0.0),
                                                                p(0.4, v(0.03), 0.04),
                                                                p(1.0, v(0.1), 0.049),
                                                            ],
                                                        ),
                                                        0.0,
                                                    ),
                                                    p(0.0, v(0.17), 0.0),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.58,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.05), 0.5),
                                                    p(-0.4, v(0.01), 0.0),
                                                    p(0.0, v(0.01), 0.0),
                                                    p(0.4, v(0.03), 0.04),
                                                    p(1.0, v(0.1), 0.049),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                        p(
                                            0.7,
                                            sp(
                                                named(Name::RidgesFolded),
                                                vec![
                                                    p(-1.0, v(-0.02), 0.015),
                                                    p(-0.4, v(0.01), 0.0),
                                                    p(0.0, v(0.01), 0.0),
                                                    p(0.4, v(0.03), 0.04),
                                                    p(1.0, v(0.1), 0.049),
                                                ],
                                            ),
                                            0.0,
                                        ),
                                    ],
                                ),
                                0.0,
                            ),
                        ],
                    ),
                ),
            )),
        ),
        (
            Name::Depth,
            add(gradient(Axis::Y, -64, 320, 1.5, -1.5), named(Name::Offset)),
        ),
        (
            Name::Jaggedness,
            cache(lerp(
                blend_alpha(),
                c(0.0),
                spline(
                    named(Name::Continents),
                    vec![
                        p(-0.11, v(0.0), 0.0),
                        p(
                            0.03,
                            sp(
                                named(Name::Erosion),
                                vec![
                                    p(
                                        -1.0,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(0.19999999, v(0.0), 0.0),
                                                p(0.44999996, v(0.0), 0.0),
                                                p(
                                                    1.0,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.01, v(0.63), 0.0),
                                                            p(0.01, v(0.3), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.78,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(0.19999999, v(0.0), 0.0),
                                                p(0.44999996, v(0.0), 0.0),
                                                p(
                                                    1.0,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.01, v(0.315), 0.0),
                                                            p(0.01, v(0.15), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.5775,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(0.19999999, v(0.0), 0.0),
                                                p(0.44999996, v(0.0), 0.0),
                                                p(
                                                    1.0,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.01, v(0.315), 0.0),
                                                            p(0.01, v(0.15), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(-0.375, v(0.0), 0.0),
                                ],
                            ),
                            0.0,
                        ),
                        p(
                            0.65,
                            sp(
                                named(Name::Erosion),
                                vec![
                                    p(
                                        -1.0,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(0.19999999, v(0.0), 0.0),
                                                p(
                                                    0.44999996,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.01, v(0.63), 0.0),
                                                            p(0.01, v(0.3), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                                p(
                                                    1.0,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.01, v(0.63), 0.0),
                                                            p(0.01, v(0.3), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.78,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(0.19999999, v(0.0), 0.0),
                                                p(0.44999996, v(0.0), 0.0),
                                                p(
                                                    1.0,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.01, v(0.63), 0.0),
                                                            p(0.01, v(0.3), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.5775,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(0.19999999, v(0.0), 0.0),
                                                p(0.44999996, v(0.0), 0.0),
                                                p(
                                                    1.0,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.01, v(0.63), 0.0),
                                                            p(0.01, v(0.3), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(-0.375, v(0.0), 0.0),
                                ],
                            ),
                            0.0,
                        ),
                    ],
                ),
            )),
        ),
        (
            Name::Factor,
            cache(lerp(
                blend_alpha(),
                c(10.0),
                spline(
                    named(Name::Continents),
                    vec![
                        p(-0.19, v(3.95), 0.0),
                        p(
                            -0.15,
                            sp(
                                named(Name::Erosion),
                                vec![
                                    p(
                                        -0.6,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(6.25), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.5,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.05, v(6.3), 0.0), p(0.05, v(2.67), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.35,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(6.25), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.25,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(6.25), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.1,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.05, v(2.67), 0.0), p(0.05, v(6.3), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.03,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(6.25), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(0.35, v(6.25), 0.0),
                                    p(
                                        0.45,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(-0.9, v(6.25), 0.0),
                                                p(
                                                    -0.69,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(0.0, v(6.25), 0.0),
                                                            p(0.1, v(0.625), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.55,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(-0.9, v(6.25), 0.0),
                                                p(
                                                    -0.69,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(0.0, v(6.25), 0.0),
                                                            p(0.1, v(0.625), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(0.62, v(6.25), 0.0),
                                ],
                            ),
                            0.0,
                        ),
                        p(
                            -0.1,
                            sp(
                                named(Name::Erosion),
                                vec![
                                    p(
                                        -0.6,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(5.47), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.5,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.05, v(6.3), 0.0), p(0.05, v(2.67), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.35,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(5.47), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.25,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(5.47), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.1,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.05, v(2.67), 0.0), p(0.05, v(6.3), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.03,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(5.47), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(0.35, v(5.47), 0.0),
                                    p(
                                        0.45,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(-0.9, v(5.47), 0.0),
                                                p(
                                                    -0.69,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(0.0, v(5.47), 0.0),
                                                            p(0.1, v(0.625), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.55,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(-0.9, v(5.47), 0.0),
                                                p(
                                                    -0.69,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(0.0, v(5.47), 0.0),
                                                            p(0.1, v(0.625), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(0.62, v(5.47), 0.0),
                                ],
                            ),
                            0.0,
                        ),
                        p(
                            0.03,
                            sp(
                                named(Name::Erosion),
                                vec![
                                    p(
                                        -0.6,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(5.08), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.5,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.05, v(6.3), 0.0), p(0.05, v(2.67), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.35,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(5.08), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.25,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(5.08), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.1,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.05, v(2.67), 0.0), p(0.05, v(6.3), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.03,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(5.08), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(0.35, v(5.08), 0.0),
                                    p(
                                        0.45,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(-0.9, v(5.08), 0.0),
                                                p(
                                                    -0.69,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(0.0, v(5.08), 0.0),
                                                            p(0.1, v(0.625), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.55,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(-0.9, v(5.08), 0.0),
                                                p(
                                                    -0.69,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(0.0, v(5.08), 0.0),
                                                            p(0.1, v(0.625), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(0.62, v(5.08), 0.0),
                                ],
                            ),
                            0.0,
                        ),
                        p(
                            0.06,
                            sp(
                                named(Name::Erosion),
                                vec![
                                    p(
                                        -0.6,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(4.69), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.5,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.05, v(6.3), 0.0), p(0.05, v(2.67), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.35,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(4.69), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.25,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(4.69), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        -0.1,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.05, v(2.67), 0.0), p(0.05, v(6.3), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.03,
                                        sp(
                                            named(Name::Ridges),
                                            vec![p(-0.2, v(6.3), 0.0), p(0.2, v(4.69), 0.0)],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.05,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(
                                                    0.45,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.2, v(6.3), 0.0),
                                                            p(0.2, v(4.69), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                                p(0.7, v(1.56), 0.0),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.4,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(
                                                    0.45,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.2, v(6.3), 0.0),
                                                            p(0.2, v(4.69), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                                p(0.7, v(1.56), 0.0),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.45,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(
                                                    -0.7,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.2, v(6.3), 0.0),
                                                            p(0.2, v(4.69), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                                p(-0.15, v(1.37), 0.0),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(
                                        0.55,
                                        sp(
                                            named(Name::RidgesFolded),
                                            vec![
                                                p(
                                                    -0.7,
                                                    sp(
                                                        named(Name::Ridges),
                                                        vec![
                                                            p(-0.2, v(6.3), 0.0),
                                                            p(0.2, v(4.69), 0.0),
                                                        ],
                                                    ),
                                                    0.0,
                                                ),
                                                p(-0.15, v(1.37), 0.0),
                                            ],
                                        ),
                                        0.0,
                                    ),
                                    p(0.58, v(4.69), 0.0),
                                ],
                            ),
                            0.0,
                        ),
                    ],
                ),
            )),
        ),
        (
            Name::Base3dNoise,
            old_blended_noise(0.25, 0.125, 80.0, 160.0, 8.0),
        ),
        (
            Name::SlopedCheese,
            cache(add(
                mul(
                    quarter_negative(mul(
                        add(
                            named(Name::Depth),
                            cache(mul(
                                named(Name::Jaggedness),
                                half_negative(noise("minecraft:jagged", 1500.0, 0.0)),
                            )),
                        ),
                        named(Name::Factor),
                    )),
                    c(4.0),
                ),
                named(Name::Base3dNoise),
            )),
        ),
        (
            Name::SpaghettiRoughnessFunction,
            cache(mul(
                add(
                    mul(
                        noise("minecraft:spaghetti_roughness_modulator", 1.0, 1.0),
                        c(-0.05),
                    ),
                    c(-0.05),
                ),
                add(
                    abs(noise("minecraft:spaghetti_roughness", 1.0, 1.0)),
                    c(-0.4),
                ),
            )),
        ),
        (
            Name::Entrances,
            cache(min(
                add(
                    add(noise("minecraft:cave_entrance", 0.75, 0.5), c(0.37)),
                    gradient(Axis::Y, -10, 30, 0.3, 0.0),
                ),
                add(
                    named(Name::SpaghettiRoughnessFunction),
                    clamp(
                        add(
                            max(
                                abs(interval_select(
                                    cache(noise("minecraft:spaghetti_3d_rarity", 2.0, 1.0)),
                                    &[-0.5, 0.0, 0.5],
                                    vec![
                                        mul(
                                            noise(
                                                "minecraft:spaghetti_3d_1",
                                                1.3333333333333333,
                                                1.3333333333333333,
                                            ),
                                            c(0.75),
                                        ),
                                        mul(noise("minecraft:spaghetti_3d_1", 1.0, 1.0), c(1.0)),
                                        mul(
                                            noise(
                                                "minecraft:spaghetti_3d_1",
                                                0.6666666666666666,
                                                0.6666666666666666,
                                            ),
                                            c(1.5),
                                        ),
                                        mul(noise("minecraft:spaghetti_3d_1", 0.5, 0.5), c(2.0)),
                                    ],
                                )),
                                abs(interval_select(
                                    cache(noise("minecraft:spaghetti_3d_rarity", 2.0, 1.0)),
                                    &[-0.5, 0.0, 0.5],
                                    vec![
                                        mul(
                                            noise(
                                                "minecraft:spaghetti_3d_2",
                                                1.3333333333333333,
                                                1.3333333333333333,
                                            ),
                                            c(0.75),
                                        ),
                                        mul(noise("minecraft:spaghetti_3d_2", 1.0, 1.0), c(1.0)),
                                        mul(
                                            noise(
                                                "minecraft:spaghetti_3d_2",
                                                0.6666666666666666,
                                                0.6666666666666666,
                                            ),
                                            c(1.5),
                                        ),
                                        mul(noise("minecraft:spaghetti_3d_2", 0.5, 0.5), c(2.0)),
                                    ],
                                )),
                            ),
                            add(
                                mul(
                                    noise("minecraft:spaghetti_3d_thickness", 1.0, 1.0),
                                    c(-0.011500001),
                                ),
                                c(-0.0765),
                            ),
                        ),
                        -1.0,
                        1.0,
                    ),
                ),
            )),
        ),
        (
            Name::Spaghetti2dThicknessModulator,
            cache(add(
                mul(
                    noise("minecraft:spaghetti_2d_thickness", 2.0, 1.0),
                    c(-0.34999996),
                ),
                c(-0.95),
            )),
        ),
        (
            Name::Spaghetti2d,
            clamp(
                max(
                    add(
                        abs(interval_select(
                            noise("minecraft:spaghetti_2d_modulator", 2.0, 1.0),
                            &[-0.75, -0.5, 0.5, 0.75],
                            vec![
                                mul(noise("minecraft:spaghetti_2d", 2.0, 2.0), c(0.5)),
                                mul(
                                    noise(
                                        "minecraft:spaghetti_2d",
                                        1.3333333333333333,
                                        1.3333333333333333,
                                    ),
                                    c(0.75),
                                ),
                                mul(noise("minecraft:spaghetti_2d", 1.0, 1.0), c(1.0)),
                                mul(noise("minecraft:spaghetti_2d", 0.5, 0.5), c(2.0)),
                                mul(
                                    noise(
                                        "minecraft:spaghetti_2d",
                                        0.3333333333333333,
                                        0.3333333333333333,
                                    ),
                                    c(3.0),
                                ),
                            ],
                        )),
                        mul(named(Name::Spaghetti2dThicknessModulator), c(0.083)),
                    ),
                    cube(add(
                        abs(add(
                            cache(mul(
                                noise("minecraft:spaghetti_2d_elevation", 1.0, 0.0),
                                c(8.0),
                            )),
                            gradient(Axis::Y, -64, 320, 8.0, -40.0),
                        )),
                        named(Name::Spaghetti2dThicknessModulator),
                    )),
                ),
                -1.0,
                1.0,
            ),
        ),
        (
            Name::Pillars,
            cache(mul(
                add(
                    mul(noise("minecraft:pillar", 25.0, 0.3), c(2.0)),
                    add(
                        mul(noise("minecraft:pillar_rareness", 1.0, 1.0), c(-1.0)),
                        c(-1.0),
                    ),
                ),
                cube(add(
                    mul(noise("minecraft:pillar_thickness", 1.0, 1.0), c(0.55)),
                    c(0.55),
                )),
            )),
        ),
        (Name::Y, gradient(Axis::Y, -4064, 4062, -4064.0, 4062.0)),
        (
            Name::Noodle,
            range_choice(
                interpolated(
                    4,
                    8,
                    range_choice(
                        named(Name::Y),
                        -60.0,
                        321.0,
                        noise("minecraft:noodle", 1.0, 1.0),
                        c(-1.0),
                    ),
                ),
                -1000000.0,
                0.0,
                c(64.0),
                add(
                    interpolated(
                        4,
                        8,
                        range_choice(
                            named(Name::Y),
                            -60.0,
                            321.0,
                            add(
                                mul(noise("minecraft:noodle_thickness", 1.0, 1.0), c(-0.025)),
                                c(-0.075),
                            ),
                            c(0.0),
                        ),
                    ),
                    mul(
                        max(
                            abs(interpolated(
                                4,
                                8,
                                range_choice(
                                    named(Name::Y),
                                    -60.0,
                                    321.0,
                                    noise(
                                        "minecraft:noodle_ridge_a",
                                        2.6666666666666665,
                                        2.6666666666666665,
                                    ),
                                    c(0.0),
                                ),
                            )),
                            abs(interpolated(
                                4,
                                8,
                                range_choice(
                                    named(Name::Y),
                                    -60.0,
                                    321.0,
                                    noise(
                                        "minecraft:noodle_ridge_b",
                                        2.6666666666666665,
                                        2.6666666666666665,
                                    ),
                                    c(0.0),
                                ),
                            )),
                        ),
                        c(1.5),
                    ),
                ),
            ),
        ),
        (
            Name::FinalDensity,
            add(
                min(
                    squeeze(interpolated(
                        4,
                        8,
                        mul(
                            blend_density(lerp(
                                gradient(Axis::Y, -64, -40, 0.0, 1.0),
                                c(0.1171875),
                                lerp(
                                    gradient(Axis::Y, 240, 256, 1.0, 0.0),
                                    c(-0.078125),
                                    range_choice(
                                        named(Name::SlopedCheese),
                                        -1000000.0,
                                        1.5625,
                                        min(
                                            named(Name::SlopedCheese),
                                            mul(named(Name::Entrances), c(5.0)),
                                        ),
                                        max(
                                            min(
                                                min(
                                                    add(
                                                        mul(
                                                            square(noise(
                                                                "minecraft:cave_layer",
                                                                1.0,
                                                                8.0,
                                                            )),
                                                            c(4.0),
                                                        ),
                                                        add(
                                                            clamp(
                                                                add(
                                                                    noise(
                                                                        "minecraft:cave_cheese",
                                                                        1.0,
                                                                        0.6666666666666666,
                                                                    ),
                                                                    c(0.27),
                                                                ),
                                                                -1.0,
                                                                1.0,
                                                            ),
                                                            clamp(
                                                                add(
                                                                    mul(
                                                                        named(Name::SlopedCheese),
                                                                        c(-0.64),
                                                                    ),
                                                                    c(1.5),
                                                                ),
                                                                0.0,
                                                                0.5,
                                                            ),
                                                        ),
                                                    ),
                                                    named(Name::Entrances),
                                                ),
                                                add(
                                                    named(Name::Spaghetti2d),
                                                    named(Name::SpaghettiRoughnessFunction),
                                                ),
                                            ),
                                            range_choice(
                                                named(Name::Pillars),
                                                -1000000.0,
                                                0.03,
                                                c(-1000000.0),
                                                named(Name::Pillars),
                                            ),
                                        ),
                                    ),
                                ),
                            )),
                            c(0.64),
                        ),
                    )),
                    named(Name::Noodle),
                ),
                beardifier(),
            ),
        ),
    ]
}
