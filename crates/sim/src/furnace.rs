use lesslands_types::BlockPos;
use lesslands_world::{BlockEntity, ItemTable, NamedStack, Stack};

use crate::recipes::Recipes;

pub const INPUT: usize = 0;
pub const FUEL: usize = 1;
pub const OUTPUT: usize = 2;
pub const SLOTS: usize = 3;
pub const FURNACE_COOK_TICKS: u16 = 200;
pub const FAST_COOK_TICKS: u16 = 100;
pub const XP_SCALE: u32 = 1000;

const KEY_BURN: &str = "burn";
const KEY_BURN_MAX: &str = "burn_max";
const KEY_COOK: &str = "cook";
const KEY_XP: &str = "xp";

const WOODS: &[&str] = &[
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
    "poplar", "bamboo",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Smelter {
    Furnace,
    BlastFurnace,
    Smoker,
}

impl Smelter {
    pub const ALL: [Self; 3] = [Self::Furnace, Self::BlastFurnace, Self::Smoker];

    pub fn of_block(name: &str) -> Option<Self> {
        match name {
            "minecraft:furnace" | "minecraft:lit_furnace" => Some(Self::Furnace),
            "minecraft:blast_furnace" | "minecraft:lit_blast_furnace" => Some(Self::BlastFurnace),
            "minecraft:smoker" | "minecraft:lit_smoker" => Some(Self::Smoker),
            _ => None,
        }
    }

    pub const fn block(self) -> &'static str {
        match self {
            Self::Furnace => "minecraft:furnace",
            Self::BlastFurnace => "minecraft:blast_furnace",
            Self::Smoker => "minecraft:smoker",
        }
    }

    pub const fn lit_block(self) -> &'static str {
        match self {
            Self::Furnace => "minecraft:lit_furnace",
            Self::BlastFurnace => "minecraft:lit_blast_furnace",
            Self::Smoker => "minecraft:lit_smoker",
        }
    }

    pub const fn cook_ticks(self) -> u16 {
        match self {
            Self::Furnace => FURNACE_COOK_TICKS,
            Self::BlastFurnace | Self::Smoker => FAST_COOK_TICKS,
        }
    }

    const fn cooling(self) -> u16 {
        match self {
            Self::Furnace => 2,
            Self::BlastFurnace | Self::Smoker => 4,
        }
    }

    pub const fn fuel_ticks(self, ticks: u16) -> u16 {
        match self {
            Self::Furnace => ticks,
            Self::BlastFurnace | Self::Smoker => ticks / 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fuel {
    pub ticks: u16,
    pub residue: Option<&'static str>,
}

const fn fuel(ticks: u16) -> Option<Fuel> {
    Some(Fuel {
        ticks,
        residue: None,
    })
}

fn wooden(short: &str, suffix: &str) -> bool {
    let short = short.strip_prefix("stripped_").unwrap_or(short);
    short
        .strip_suffix(suffix)
        .is_some_and(|w| WOODS.contains(&w) || w == "bamboo_mosaic")
}

pub fn fuel_of(name: &str) -> Option<Fuel> {
    let short = name.strip_prefix("minecraft:")?;
    match short {
        "lava_bucket" => {
            return Some(Fuel {
                ticks: 20_000,
                residue: Some("minecraft:bucket"),
            });
        }
        "coal_block" => return fuel(16_000),
        "dried_kelp_block" => return fuel(4_000),
        "blaze_rod" => return fuel(2_400),
        "coal" | "charcoal" => return fuel(1_600),
        "bamboo" | "scaffolding" => return fuel(50),
        "stick" => return fuel(100),
        "bow" | "bowl" | "wooden_door" | "wooden_axe" | "wooden_hoe" | "wooden_pickaxe"
        | "wooden_shovel" | "wooden_sword" => return fuel(200),
        "crossbow"
        | "banner"
        | "barrel"
        | "bookshelf"
        | "chest"
        | "trapped_chest"
        | "composter"
        | "crafting_table"
        | "fletching_table"
        | "cartography_table"
        | "smithing_table"
        | "jukebox"
        | "ladder"
        | "lectern"
        | "loom"
        | "noteblock"
        | "daylight_detector"
        | "trapdoor"
        | "fence_gate"
        | "bamboo_block"
        | "stripped_bamboo_block"
        | "bamboo_mosaic"
        | "wooden_pressure_plate" => {
            return fuel(300);
        }
        "moss_carpet" | "pale_moss_carpet" => return None,
        _ => {}
    }
    if short.ends_with("_sapling") || short.ends_with("_wool") || wooden(short, "_button") {
        return fuel(100);
    }
    if short.ends_with("_carpet") {
        return fuel(67);
    }
    if short.ends_with("_boat") || short.ends_with("_raft") {
        return fuel(1_200);
    }
    if wooden(short, "_door") || (wooden(short, "_sign") && !short.ends_with("_hanging_sign")) {
        return fuel(200);
    }
    if [
        "_log",
        "_wood",
        "_planks",
        "_slab",
        "_stairs",
        "_fence",
        "_fence_gate",
        "_trapdoor",
        "_pressure_plate",
    ]
    .iter()
    .any(|s| wooden(short, s))
    {
        return fuel(300);
    }
    None
}

pub fn xp_of(product: &str) -> u32 {
    let short = product.strip_prefix("minecraft:").unwrap_or(product);
    match short {
        "netherite_scrap" => 2000,
        "gold_ingot" | "diamond" | "emerald" => 1000,
        "iron_ingot" | "copper_ingot" | "redstone" => 700,
        "hardened_clay" => 350,
        "brick" => 300,
        "lapis_lazuli" | "quartz" => 200,
        "charcoal" | "sponge" => 150,
        _ if short.starts_with("cooked_") || short == "baked_potato" => 350,
        _ => 100,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ticked {
    pub slots: bool,
    pub progress: bool,
    pub lit: Option<bool>,
}

impl Ticked {
    pub const fn changed(self) -> bool {
        self.slots || self.progress || self.lit.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Furnace {
    pub kind: Smelter,
    pub slots: [Option<Stack>; SLOTS],
    pub burn: u16,
    pub burn_max: u16,
    pub cook: u16,
    pub xp: u32,
}

impl Furnace {
    pub const fn new(kind: Smelter) -> Self {
        Self {
            kind,
            slots: [None; SLOTS],
            burn: 0,
            burn_max: 0,
            cook: 0,
            xp: 0,
        }
    }

    pub const fn lit(&self) -> bool {
        self.burn > 0
    }

    pub fn idle(&self) -> bool {
        self.burn == 0
            && self.cook == 0
            && (self.slots[INPUT].is_none() || self.slots[FUEL].is_none())
    }

    pub fn contents(&self) -> impl Iterator<Item = Stack> + '_ {
        self.slots.iter().flatten().copied()
    }

    fn product(&self, items: &ItemTable, recipes: &Recipes) -> Option<Stack> {
        let input = self.slots[INPUT]?;
        let product = recipes.smelt_result(self.kind, input.item)?;
        match self.slots[OUTPUT] {
            None => Some(product),
            Some(out)
                if out.comparable(&product)
                    && u16::from(out.count) + u16::from(product.count)
                        <= u16::from(items.max_stack(out.item)) =>
            {
                Some(product)
            }
            Some(_) => None,
        }
    }

    pub fn tick(&mut self, items: &ItemTable, recipes: &Recipes) -> Ticked {
        let mut out = Ticked::default();
        let was_lit = self.lit();
        let before = (self.burn, self.burn_max, self.cook);
        let product = self.product(items, recipes);
        if self.burn == 0
            && product.is_some()
            && let Some(fuel_stack) = self.slots[FUEL]
            && let Some(f) = items.get(fuel_stack.item).and_then(|d| fuel_of(&d.name))
        {
            let ticks = self.kind.fuel_ticks(f.ticks).max(1);
            self.burn = ticks;
            self.burn_max = ticks;
            let residue = f.residue.and_then(|r| items.by_name(r));
            self.slots[FUEL] = match (fuel_stack.count, residue) {
                (1, Some(r)) => Some(Stack::new(r, 1)),
                (1, None) => None,
                (n, _) => Some(Stack {
                    count: n - 1,
                    ..fuel_stack
                }),
            };
            out.slots = true;
        }
        if self.burn > 0 {
            self.burn -= 1;
            match product {
                Some(product) => {
                    self.cook = self.cook.saturating_add(1);
                    if self.cook >= self.kind.cook_ticks() {
                        self.cook = 0;
                        self.finish(items, product);
                        out.slots = true;
                    }
                }
                None => self.cook = 0,
            }
            if self.burn == 0 {
                self.burn_max = 0;
            }
        } else {
            self.burn_max = 0;
            self.cook = self.cook.saturating_sub(self.kind.cooling());
        }
        out.progress = before != (self.burn, self.burn_max, self.cook);
        if was_lit != self.lit() {
            out.lit = Some(self.lit());
        }
        out
    }

    fn finish(&mut self, items: &ItemTable, product: Stack) {
        if let Some(input) = self.slots[INPUT] {
            self.slots[INPUT] = (input.count > 1).then_some(Stack {
                count: input.count - 1,
                ..input
            });
        }
        self.slots[OUTPUT] = Some(match self.slots[OUTPUT] {
            Some(out) => Stack {
                count: out.count + product.count,
                ..out
            },
            None => product,
        });
        let name = items
            .get(product.item)
            .map(|d| &*d.name)
            .unwrap_or_default();
        self.xp = self
            .xp
            .saturating_add(xp_of(name).saturating_mul(u32::from(product.count)));
    }

    pub fn take_xp(&mut self) -> u32 {
        std::mem::take(&mut self.xp)
    }

    pub fn to_record(&self, pos: BlockPos, items: &ItemTable) -> BlockEntity {
        let mut e = BlockEntity::new(pos, self.kind.block());
        for (slot, stack) in self.slots.iter().enumerate() {
            if let (Some(stack), Some(def), Ok(slot)) = (
                stack,
                stack.and_then(|s| items.get(s.item)),
                u8::try_from(slot),
            ) {
                e.items.push((
                    slot,
                    NamedStack {
                        name: def.name.clone(),
                        count: stack.count,
                        damage: stack.damage,
                    },
                ));
            }
        }
        e.values = vec![
            (KEY_BURN.into(), i64::from(self.burn)),
            (KEY_BURN_MAX.into(), i64::from(self.burn_max)),
            (KEY_COOK.into(), i64::from(self.cook)),
            (KEY_XP.into(), i64::from(self.xp)),
        ];
        e
    }

    pub fn from_record(record: &BlockEntity, items: &ItemTable) -> Option<Self> {
        let kind = Smelter::of_block(&record.kind)?;
        let mut f = Self::new(kind);
        for (slot, stack) in &record.items {
            let Some(cell) = f.slots.get_mut(usize::from(*slot)) else {
                continue;
            };
            let Some(item) = items.by_name(&stack.name) else {
                continue;
            };
            let count = stack.count.min(items.max_stack(item));
            if count > 0 {
                *cell = Some(Stack {
                    item,
                    count,
                    damage: stack.damage,
                });
            }
        }
        let value = |key, max: i64| record.value(key).unwrap_or(0).clamp(0, max);
        f.burn_max = u16::try_from(value(KEY_BURN_MAX, i64::from(u16::MAX))).unwrap_or(0);
        f.burn = u16::try_from(value(KEY_BURN, i64::from(f.burn_max))).unwrap_or(0);
        f.cook = u16::try_from(value(KEY_COOK, i64::from(kind.cook_ticks()))).unwrap_or(0);
        f.xp = u32::try_from(value(KEY_XP, i64::from(u32::MAX))).unwrap_or(0);
        Some(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipes::testkit::{id, recipes, table};
    use proptest::prelude::*;

    fn stack(name: &str, count: u8) -> Stack {
        Stack::new(id(name), count)
    }

    fn total(f: &Furnace) -> u32 {
        f.contents().map(|s| u32::from(s.count)).sum()
    }

    #[test]
    fn coal_smelts_eight_raw_iron() {
        let mut f = Furnace::new(Smelter::Furnace);
        f.slots[INPUT] = Some(stack("raw_iron", 10));
        f.slots[FUEL] = Some(stack("coal", 1));
        let mut lit_changes = Vec::new();
        for t in 0..2000 {
            let r = f.tick(table(), recipes());
            if let Some(lit) = r.lit {
                lit_changes.push((t, lit));
            }
        }
        assert_eq!(f.slots[OUTPUT], Some(stack("iron_ingot", 8)));
        assert_eq!(f.slots[INPUT], Some(stack("raw_iron", 2)));
        assert_eq!(f.slots[FUEL], None);
        assert_eq!(f.xp, 8 * 700);
        assert_eq!(lit_changes, vec![(0, true), (1599, false)]);
        assert_eq!(f.take_xp(), 5600);
        assert_eq!(f.xp, 0);
        assert!(f.idle());
    }

    #[test]
    fn a_blast_furnace_is_twice_as_fast_and_refuses_food() {
        let mut f = Furnace::new(Smelter::BlastFurnace);
        f.slots[INPUT] = Some(stack("raw_gold", 3));
        f.slots[FUEL] = Some(stack("coal", 1));
        for _ in 0..800 {
            f.tick(table(), recipes());
        }
        assert_eq!(f.slots[OUTPUT], Some(stack("gold_ingot", 3)));
        let mut food = Furnace::new(Smelter::BlastFurnace);
        food.slots[INPUT] = Some(stack("beef", 1));
        food.slots[FUEL] = Some(stack("coal", 1));
        food.tick(table(), recipes());
        assert!(!food.lit());
        assert_eq!(food.slots[FUEL], Some(stack("coal", 1)));
    }

    #[test]
    fn lava_leaves_a_bucket_and_a_full_output_stops_the_furnace() {
        let mut f = Furnace::new(Smelter::Furnace);
        f.slots[INPUT] = Some(stack("sand", 5));
        f.slots[FUEL] = Some(stack("lava_bucket", 1));
        f.slots[OUTPUT] = Some(stack("glass", 63));
        for _ in 0..1000 {
            f.tick(table(), recipes());
        }
        assert_eq!(f.slots[FUEL], Some(stack("bucket", 1)));
        assert_eq!(f.slots[OUTPUT], Some(stack("glass", 64)));
        assert_eq!(f.slots[INPUT], Some(stack("sand", 4)));
        assert_eq!(f.cook, 0);
        f.slots[OUTPUT] = Some(stack("stone", 1));
        let before = f.clone();
        f.tick(table(), recipes());
        assert_eq!(f.slots, before.slots);
    }

    #[test]
    fn records_round_trip_and_hostile_values_are_clamped() {
        let mut f = Furnace::new(Smelter::Smoker);
        f.slots = [
            Some(stack("beef", 3)),
            Some(stack("oak_log", 2)),
            Some(stack("cooked_beef", 9)),
        ];
        f.burn = 120;
        f.burn_max = 150;
        f.cook = 40;
        f.xp = 1050;
        let pos = BlockPos::new(1, 2, 3);
        let record = f.to_record(pos, table());
        assert_eq!(record.validate(), Ok(()));
        assert_eq!(Furnace::from_record(&record, table()), Some(f));
        let mut hostile = record.clone();
        hostile.values = vec![
            ("burn".into(), i64::MAX),
            ("burn_max".into(), -5),
            ("cook".into(), 9999),
            ("xp".into(), i64::MIN),
        ];
        hostile.items[0].1.count = 200;
        hostile.items[1].1.name = "minecraft:not_an_item".into();
        hostile.items.push((9, hostile.items[2].1.clone()));
        let g = Furnace::from_record(&hostile, table()).unwrap_or_else(|| unreachable!());
        assert_eq!((g.burn, g.burn_max, g.cook, g.xp), (0, 0, 100, 0));
        assert_eq!(g.slots[INPUT].map(|s| s.count), Some(64));
        assert_eq!(g.slots[FUEL], None);
        hostile.kind = "minecraft:chest".into();
        assert!(Furnace::from_record(&hostile, table()).is_none());
    }

    #[test]
    fn fuel_table_spot_checks() {
        let t = |n: &str| fuel_of(&format!("minecraft:{n}")).map(|f| f.ticks);
        assert_eq!(t("oak_planks"), Some(300));
        assert_eq!(t("stripped_cherry_log"), Some(300));
        assert_eq!(t("crimson_planks"), None);
        assert_eq!(t("stone_slab"), None);
        assert_eq!(t("iron_door"), None);
        assert_eq!(t("oak_hanging_sign"), None);
        assert_eq!(t("white_carpet"), Some(67));
        assert_eq!(t("moss_carpet"), None);
        assert_eq!(t("coal_block"), Some(16_000));
        assert_eq!(fuel_of("oak_planks"), None);
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn progress_is_deterministic_and_conserves_input(
            kind in 0usize..3,
            input in 0usize..6,
            fuel in 0usize..5,
            n_in in 1u8..=64,
            n_fuel in 1u8..=64,
            ticks in 0usize..3000,
        ) {
            let inputs = ["raw_iron", "beef", "sand", "cobblestone", "dirt", "oak_log"];
            let fuels = ["coal", "oak_planks", "stick", "lava_bucket", "dirt"];
            let fuel_name = fuels[fuel];
            let n_fuel = n_fuel.min(table().max_stack(id(fuel_name)));
            let make = || {
                let mut f = Furnace::new(Smelter::ALL[kind]);
                f.slots[INPUT] = Some(stack(inputs[input], n_in));
                f.slots[FUEL] = Some(stack(fuel_name, n_fuel));
                f
            };
            let (mut a, mut b) = (make(), make());
            for _ in 0..ticks {
                let ra = a.tick(table(), recipes());
                let rb = b.tick(table(), recipes());
                prop_assert_eq!(ra, rb);
                prop_assert!(a.cook < a.kind.cook_ticks());
                prop_assert!(a.burn <= a.burn_max || a.burn_max == 0 && a.burn == 0);
            }
            prop_assert_eq!(&a, &b);
            let smelted = a.slots[OUTPUT].map_or(0, |s| u32::from(s.count));
            let left = a.slots[INPUT].map_or(0, |s| u32::from(s.count));
            prop_assert_eq!(smelted + left, u32::from(n_in));
            prop_assert!(total(&a) <= u32::from(n_in) + u32::from(n_fuel));
            let record = a.to_record(BlockPos::new(0, 0, 0), table());
            prop_assert_eq!(Furnace::from_record(&record, table()), Some(a));
        }
    }
}
