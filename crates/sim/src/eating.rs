use lesslands_world::ItemId;

pub const DEFAULT_EAT_TICKS: u16 = 32;
pub const EAT_SLACK: u16 = 4;
pub const PARTICLE_INTERVAL: u64 = 4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Food {
    pub points: u32,
    pub saturation: f32,
    pub always: bool,
    pub ticks: u16,
    pub residue: Option<&'static str>,
}

const fn food(points: u32, saturation: f32) -> Food {
    Food {
        points,
        saturation,
        always: false,
        ticks: DEFAULT_EAT_TICKS,
        residue: None,
    }
}

const fn bowl(points: u32, saturation: f32) -> Food {
    Food {
        residue: Some("minecraft:bowl"),
        ..food(points, saturation)
    }
}

const FOODS: &[(&str, Food)] = &[
    ("apple", food(4, 2.4)),
    ("baked_potato", food(5, 6.0)),
    ("beef", food(3, 1.8)),
    ("beetroot", food(1, 1.2)),
    ("beetroot_soup", bowl(6, 7.2)),
    ("bread", food(5, 6.0)),
    ("carrot", food(3, 3.6)),
    ("chicken", food(2, 1.2)),
    ("cod", food(2, 0.4)),
    ("cooked_beef", food(8, 12.8)),
    ("cooked_chicken", food(6, 7.2)),
    ("cooked_cod", food(5, 6.0)),
    ("cooked_mutton", food(6, 9.6)),
    ("cooked_porkchop", food(8, 12.8)),
    ("cooked_rabbit", food(5, 6.0)),
    ("cooked_salmon", food(6, 9.6)),
    ("cookie", food(2, 0.4)),
    (
        "dried_kelp",
        Food {
            ticks: DEFAULT_EAT_TICKS / 2,
            ..food(1, 0.2)
        },
    ),
    (
        "enchanted_golden_apple",
        Food {
            always: true,
            ..food(4, 9.6)
        },
    ),
    ("glow_berries", food(2, 0.4)),
    (
        "golden_apple",
        Food {
            always: true,
            ..food(4, 9.6)
        },
    ),
    ("golden_carrot", food(6, 14.4)),
    (
        "honey_bottle",
        Food {
            always: true,
            ticks: 40,
            residue: Some("minecraft:glass_bottle"),
            ..food(6, 1.2)
        },
    ),
    ("melon_slice", food(2, 1.2)),
    ("mushroom_stew", bowl(6, 7.2)),
    ("mutton", food(2, 1.2)),
    ("poisonous_potato", food(2, 1.2)),
    ("porkchop", food(3, 1.8)),
    ("potato", food(1, 0.6)),
    ("pufferfish", food(1, 0.2)),
    ("pumpkin_pie", food(8, 4.8)),
    ("rabbit", food(3, 1.8)),
    ("rabbit_stew", bowl(10, 12.0)),
    ("rotten_flesh", food(4, 0.8)),
    ("salmon", food(2, 0.4)),
    ("spider_eye", food(2, 3.2)),
    (
        "suspicious_stew",
        Food {
            always: true,
            ..bowl(6, 7.2)
        },
    ),
    ("sweet_berries", food(2, 0.4)),
    ("tropical_fish", food(1, 0.2)),
];

pub fn food_of(name: &str) -> Option<Food> {
    let short = name.strip_prefix("minecraft:")?;
    FOODS.iter().find(|(n, _)| *n == short).map(|(_, f)| *f)
}

pub fn foods() -> impl Iterator<Item = (&'static str, Food)> {
    FOODS.iter().copied()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Eating {
    pub slot: u8,
    pub item: ItemId,
    pub since: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Use {
    Started,
    Ate(Food),
    TooSoon,
    Full,
}

pub fn use_food(
    state: &mut Option<Eating>,
    slot: u8,
    item: ItemId,
    food: Food,
    hunger_full: bool,
    creative: bool,
    tick: u64,
) -> Use {
    if hunger_full && !food.always && !creative {
        *state = None;
        return Use::Full;
    }
    match state {
        Some(e) if e.slot == slot && e.item == item => {
            let need = u64::from(food.ticks.saturating_sub(EAT_SLACK));
            if tick.saturating_sub(e.since) < need {
                return Use::TooSoon;
            }
            e.since = tick;
            Use::Ate(food)
        }
        _ => {
            *state = Some(Eating {
                slot,
                item,
                since: tick,
            });
            Use::Started
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipes::testkit::{id, table};

    #[test]
    fn every_food_is_a_known_item() {
        for (name, f) in foods() {
            assert!(
                table().by_name(&format!("minecraft:{name}")).is_some(),
                "{name}"
            );
            if let Some(r) = f.residue {
                assert!(table().by_name(r).is_some(), "{r}");
            }
            assert!(f.points > 0 && f.saturation >= 0.0 && f.ticks > EAT_SLACK);
        }
        assert!(food_of("bread").is_none());
        assert_eq!(food_of("minecraft:bread").map(|f| f.points), Some(5));
    }

    #[test]
    fn eating_takes_the_full_duration_and_restarts() {
        let bread = id("bread");
        let f = food_of("minecraft:bread").unwrap_or_else(|| unreachable!());
        let mut s = None;
        assert_eq!(
            use_food(&mut s, 0, bread, f, false, false, 100),
            Use::Started
        );
        assert_eq!(
            use_food(&mut s, 0, bread, f, false, false, 110),
            Use::TooSoon
        );
        assert_eq!(
            use_food(&mut s, 0, bread, f, false, false, 127),
            Use::TooSoon
        );
        assert_eq!(
            use_food(&mut s, 0, bread, f, false, false, 128),
            Use::Ate(f)
        );
        assert_eq!(
            use_food(&mut s, 0, bread, f, false, false, 129),
            Use::TooSoon
        );
        assert_eq!(
            use_food(&mut s, 1, bread, f, false, false, 200),
            Use::Started
        );
        assert_eq!(use_food(&mut s, 1, bread, f, true, false, 300), Use::Full);
        assert_eq!(s, None);
        assert_eq!(use_food(&mut s, 1, bread, f, true, true, 300), Use::Started);
        let apple = food_of("minecraft:golden_apple").unwrap_or_else(|| unreachable!());
        assert_eq!(
            use_food(&mut s, 2, id("golden_apple"), apple, true, false, 400),
            Use::Started
        );
    }
}
