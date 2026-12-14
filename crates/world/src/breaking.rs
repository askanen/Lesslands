pub const TICKS_PER_SECOND: u32 = 20;
pub const HARVESTABLE_DIVISOR: f64 = 30.0;
pub const UNHARVESTABLE_DIVISOR: f64 = 100.0;
pub const UNDERWATER_PENALTY: f64 = 5.0;
pub const AIRBORNE_PENALTY: f64 = 5.0;
pub const PROGRESS_EPSILON: f64 = 1e-9;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BreakInfo {
    pub hardness: f64,
    pub hand_harvestable: bool,
}

const fn info(hardness: f64, hand_harvestable: bool) -> BreakInfo {
    BreakInfo {
        hardness,
        hand_harvestable,
    }
}

const TABLE: &[(&str, BreakInfo)] = &[
    ("minecraft:dirt", info(0.5, true)),
    ("minecraft:coarse_dirt", info(0.5, true)),
    ("minecraft:grass_block", info(0.6, true)),
    ("minecraft:sand", info(0.5, true)),
    ("minecraft:gravel", info(0.6, true)),
    ("minecraft:clay", info(0.6, true)),
    ("minecraft:glass", info(0.3, true)),
    ("minecraft:oak_planks", info(2.0, true)),
    ("minecraft:oak_log", info(2.0, true)),
    ("minecraft:stone", info(1.5, false)),
    ("minecraft:cobblestone", info(2.0, false)),
];

pub fn break_info(name: &str) -> Option<BreakInfo> {
    TABLE
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, info)| *info)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BreakConditions {
    pub on_ground: bool,
    pub underwater: bool,
    pub flying: bool,
}

pub fn damage_per_tick(info: BreakInfo, conditions: BreakConditions) -> f64 {
    if info.hardness.is_nan() || info.hardness <= 0.0 {
        return 1.0;
    }
    let mut speed = 1.0;
    if conditions.underwater {
        speed /= UNDERWATER_PENALTY;
    }
    if !conditions.on_ground && !conditions.flying {
        speed /= AIRBORNE_PENALTY;
    }
    let divisor = if info.hand_harvestable {
        HARVESTABLE_DIVISOR
    } else {
        UNHARVESTABLE_DIVISOR
    };
    speed / (info.hardness * divisor)
}

pub fn break_ticks(info: BreakInfo, conditions: BreakConditions) -> u32 {
    let damage = damage_per_tick(info, conditions);
    if damage >= 1.0 - PROGRESS_EPSILON {
        return 0;
    }
    let ticks = (1.0 / damage - PROGRESS_EPSILON).ceil();
    if ticks >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        ticks as u32
    }
}

pub fn crack_speed(ticks: u32) -> i32 {
    if ticks == 0 {
        return 0;
    }
    i32::try_from(u32::from(u16::MAX) / ticks).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUND: BreakConditions = BreakConditions {
        on_ground: true,
        underwater: false,
        flying: false,
    };

    fn ticks(name: &str, conditions: BreakConditions) -> Option<u32> {
        break_info(name).map(|i| break_ticks(i, conditions))
    }

    #[test]
    fn hand_break_times_match_vanilla() {
        assert_eq!(ticks("minecraft:dirt", GROUND), Some(15));
        assert_eq!(ticks("minecraft:grass_block", GROUND), Some(18));
        assert_eq!(ticks("minecraft:gravel", GROUND), Some(18));
        assert_eq!(ticks("minecraft:glass", GROUND), Some(9));
        assert_eq!(ticks("minecraft:oak_planks", GROUND), Some(60));
        assert_eq!(ticks("minecraft:stone", GROUND), Some(150));
        assert_eq!(ticks("minecraft:cobblestone", GROUND), Some(200));
    }

    #[test]
    fn unbreakable_and_unknown_blocks_have_no_info() {
        assert_eq!(break_info("minecraft:bedrock"), None);
        assert_eq!(break_info("minecraft:air"), None);
        assert_eq!(break_info("minecraft:barrier"), None);
        assert_eq!(break_info(""), None);
    }

    #[test]
    fn penalties_multiply() {
        let airborne = BreakConditions {
            on_ground: false,
            ..GROUND
        };
        let underwater = BreakConditions {
            underwater: true,
            ..GROUND
        };
        let both = BreakConditions {
            on_ground: false,
            underwater: true,
            flying: false,
        };
        let flying = BreakConditions {
            on_ground: false,
            flying: true,
            ..GROUND
        };
        assert_eq!(ticks("minecraft:dirt", airborne), Some(75));
        assert_eq!(ticks("minecraft:dirt", underwater), Some(75));
        assert_eq!(ticks("minecraft:dirt", both), Some(375));
        assert_eq!(ticks("minecraft:dirt", flying), Some(15));
    }

    #[test]
    fn damage_adds_up_to_one_after_the_break_time() {
        for name in ["minecraft:dirt", "minecraft:grass_block", "minecraft:stone"] {
            let info = break_info(name).unwrap_or(info(1.0, true));
            let damage = damage_per_tick(info, GROUND);
            let n = break_ticks(info, GROUND);
            let progress: f64 = (0..n).map(|_| damage).sum();
            assert!(progress >= 1.0 - PROGRESS_EPSILON, "{name}: {progress}");
            let short: f64 = (0..n - 1).map(|_| damage).sum();
            assert!(short < 1.0 - PROGRESS_EPSILON, "{name}: {short}");
        }
    }

    #[test]
    fn zero_hardness_breaks_at_once() {
        let flower = info(0.0, true);
        assert_eq!(damage_per_tick(flower, GROUND), 1.0);
        assert_eq!(break_ticks(flower, GROUND), 0);
        assert_eq!(damage_per_tick(info(f64::NAN, true), GROUND), 1.0);
        assert_eq!(crack_speed(0), 0);
    }

    #[test]
    fn crack_speed_matches_dragonfly() {
        assert_eq!(crack_speed(15), 4369);
        assert_eq!(crack_speed(18), 3640);
        assert_eq!(crack_speed(1), 65535);
        assert_eq!(crack_speed(u32::MAX), 0);
    }
}
