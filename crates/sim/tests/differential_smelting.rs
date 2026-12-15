#![forbid(unsafe_code)]

use std::sync::LazyLock;

use lesslands_sim::eating::food_of;
use lesslands_sim::furnace::{Smelter, XP_SCALE, fuel_of, xp_of};
use lesslands_sim::recipes::Recipes;
use lesslands_world::{BlockStates, ItemTable, Vanilla};
use serde_json::Value;

const PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/differential/vanilla/smelting.json"
);

static ITEMS: LazyLock<ItemTable> = LazyLock::new(|| {
    let states = BlockStates::vanilla().expect("block states");
    ItemTable::new(&Vanilla::load().expect("vanilla").items, &states).expect("items")
});

static RECIPES: LazyLock<Recipes> = LazyLock::new(|| Recipes::vanilla(&ITEMS).expect("recipes"));

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let text = std::fs::read_to_string(PATH).unwrap_or_else(|e| panic!("{PATH}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{PATH}: {e}"))
});

fn entries(key: &str) -> Vec<&'static Value> {
    DATA[key].as_array().expect(key).iter().collect()
}

fn name(v: &Value) -> &str {
    v["name"].as_str().expect("name")
}

#[test]
fn food_values_match_dragonfly() {
    let list = entries("food");
    assert!(list.len() >= 35);
    for f in list {
        let food = food_of(name(f)).unwrap_or_else(|| panic!("{} is not food", name(f)));
        assert_eq!(
            u64::from(food.points),
            f["food"].as_u64().expect("food"),
            "{}",
            name(f)
        );
        let saturation = f["saturation"].as_f64().expect("saturation");
        assert!(
            (f64::from(food.saturation) - saturation).abs() < 1e-3,
            "{}",
            name(f)
        );
        assert_eq!(
            food.always,
            f["always"].as_bool().expect("always"),
            "{}",
            name(f)
        );
        assert_eq!(
            u64::from(food.ticks),
            f["ticks"].as_u64().expect("ticks"),
            "{}",
            name(f)
        );
    }
}

#[test]
fn fuel_values_match_dragonfly() {
    let list = entries("fuel");
    assert!(list.len() >= 150);
    let mut known = 0;
    for f in list {
        if ITEMS.by_name(name(f)).is_none() {
            continue;
        }
        known += 1;
        let fuel = fuel_of(name(f)).unwrap_or_else(|| panic!("{} is not fuel", name(f)));
        assert_eq!(
            u64::from(fuel.ticks),
            f["ticks"].as_u64().expect("ticks"),
            "{}",
            name(f)
        );
        assert_eq!(
            fuel.residue.unwrap_or(""),
            f["residue"].as_str().expect("residue")
        );
    }
    assert!(known >= 150);
}

#[test]
fn smelting_matches_dragonfly_where_both_know_the_input() {
    let mut compared = 0;
    for s in entries("smelt") {
        let Some(input) = ITEMS.by_name(name(s)) else {
            continue;
        };
        let product = s["product"].as_str().expect("product");
        let Some(ours) = RECIPES.smelt_result(Smelter::Furnace, input) else {
            continue;
        };
        compared += 1;
        let ours_name = ITEMS.get(ours.item).map(|d| &*d.name).unwrap_or_default();
        assert_eq!(ours_name, product, "{}", name(s));
        let xp = (s["xp"].as_f64().expect("xp") * f64::from(XP_SCALE)).round();
        assert_eq!(f64::from(xp_of(product)), xp, "{}", name(s));
        let food = s["food"].as_bool().expect("food");
        let ores = s["ores"].as_bool().expect("ores");
        assert_eq!(
            RECIPES.smelt_result(Smelter::Smoker, input).is_some(),
            food,
            "{}",
            name(s)
        );
        if ores {
            assert!(
                RECIPES.smelt_result(Smelter::BlastFurnace, input).is_some(),
                "{}",
                name(s)
            );
        }
    }
    assert!(compared >= 120, "{compared}");
}
