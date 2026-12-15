use crate::items::{Tool, ToolKind};

pub const TICKS_PER_SECOND: u32 = 20;
pub const HARVESTABLE_DIVISOR: f64 = 30.0;
pub const UNHARVESTABLE_DIVISOR: f64 = 100.0;
pub const UNDERWATER_PENALTY: f64 = 5.0;
pub const AIRBORNE_PENALTY: f64 = 5.0;
pub const PROGRESS_EPSILON: f64 = 1e-9;
pub const SHEARS_LEAVES_SPEED: f64 = 15.0;
pub const SHEARS_WOOL_SPEED: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BreakInfo {
    pub hardness: f64,
    pub hand_harvestable: bool,
    pub tool: Option<ToolKind>,
    pub level: u8,
    pub shears_speed: f64,
}

impl BreakInfo {
    pub fn harvestable_with(&self, held: Option<&Tool>) -> bool {
        self.hand_harvestable
            || held.is_some_and(|t| Some(t.kind) == self.tool && t.level >= self.level)
    }

    fn speed_with(&self, held: Option<&Tool>) -> f64 {
        let Some(t) = held else {
            return 1.0;
        };
        if t.kind == ToolKind::Shears && self.shears_speed > 0.0 {
            return self.shears_speed;
        }
        if Some(t.kind) != self.tool {
            return 1.0;
        }
        if self.harvestable_with(held) {
            t.speed
        } else {
            1.0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    Itself,
    Nothing,
    Item(&'static str, u8, u8),
    WithShears,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropSpec<'a> {
    pub item: &'a str,
    pub min: u8,
    pub max: u8,
}

const fn hand(hardness: f64, tool: Option<ToolKind>) -> BreakInfo {
    BreakInfo {
        hardness,
        hand_harvestable: true,
        tool,
        level: 0,
        shears_speed: 0.0,
    }
}

const fn needs(hardness: f64, tool: ToolKind, level: u8) -> BreakInfo {
    BreakInfo {
        hardness,
        hand_harvestable: false,
        tool: Some(tool),
        level,
        shears_speed: 0.0,
    }
}

const fn sheared(hardness: f64, tool: Option<ToolKind>, shears_speed: f64) -> BreakInfo {
    BreakInfo {
        hardness,
        hand_harvestable: true,
        tool,
        level: 0,
        shears_speed,
    }
}

const PICK: ToolKind = ToolKind::Pickaxe;
const AXE: Option<ToolKind> = Some(ToolKind::Axe);
const SHOVEL: Option<ToolKind> = Some(ToolKind::Shovel);
const HOE: Option<ToolKind> = Some(ToolKind::Hoe);

const TABLE: &[(&str, BreakInfo, Drop)] = &[
    ("minecraft:dirt", hand(0.5, SHOVEL), Drop::Itself),
    ("minecraft:coarse_dirt", hand(0.5, SHOVEL), Drop::Itself),
    ("minecraft:dirt_with_roots", hand(0.5, SHOVEL), Drop::Itself),
    ("minecraft:mud", hand(0.5, SHOVEL), Drop::Itself),
    (
        "minecraft:grass_block",
        hand(0.6, SHOVEL),
        Drop::Item("minecraft:dirt", 1, 1),
    ),
    (
        "minecraft:podzol",
        hand(0.5, SHOVEL),
        Drop::Item("minecraft:dirt", 1, 1),
    ),
    (
        "minecraft:mycelium",
        hand(0.6, SHOVEL),
        Drop::Item("minecraft:dirt", 1, 1),
    ),
    (
        "minecraft:farmland",
        hand(0.6, SHOVEL),
        Drop::Item("minecraft:dirt", 1, 1),
    ),
    (
        "minecraft:grass_path",
        hand(0.65, SHOVEL),
        Drop::Item("minecraft:dirt", 1, 1),
    ),
    ("minecraft:sand", hand(0.5, SHOVEL), Drop::Itself),
    ("minecraft:red_sand", hand(0.5, SHOVEL), Drop::Itself),
    ("minecraft:gravel", hand(0.6, SHOVEL), Drop::Itself),
    (
        "minecraft:clay",
        hand(0.6, SHOVEL),
        Drop::Item("minecraft:clay_ball", 4, 4),
    ),
    ("minecraft:soul_sand", hand(0.5, SHOVEL), Drop::Itself),
    (
        "minecraft:snow",
        needs(0.2, ToolKind::Shovel, 1),
        Drop::Item("minecraft:snowball", 4, 4),
    ),
    (
        "minecraft:snow_layer",
        needs(0.1, ToolKind::Shovel, 1),
        Drop::Item("minecraft:snowball", 1, 1),
    ),
    ("minecraft:glass", hand(0.3, None), Drop::Nothing),
    ("minecraft:glass_pane", hand(0.3, None), Drop::Nothing),
    ("minecraft:tinted_glass", hand(0.3, None), Drop::Itself),
    ("minecraft:ice", hand(0.5, Some(PICK)), Drop::Nothing),
    ("minecraft:packed_ice", hand(0.5, Some(PICK)), Drop::Nothing),
    ("minecraft:blue_ice", hand(2.8, Some(PICK)), Drop::Nothing),
    ("minecraft:oak_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:spruce_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:birch_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:jungle_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:acacia_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:dark_oak_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:mangrove_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:cherry_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:pale_oak_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:poplar_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:bamboo_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:crimson_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:warped_planks", hand(2.0, AXE), Drop::Itself),
    ("minecraft:oak_log", hand(2.0, AXE), Drop::Itself),
    ("minecraft:spruce_log", hand(2.0, AXE), Drop::Itself),
    ("minecraft:birch_log", hand(2.0, AXE), Drop::Itself),
    ("minecraft:jungle_log", hand(2.0, AXE), Drop::Itself),
    ("minecraft:acacia_log", hand(2.0, AXE), Drop::Itself),
    ("minecraft:dark_oak_log", hand(2.0, AXE), Drop::Itself),
    ("minecraft:mangrove_log", hand(2.0, AXE), Drop::Itself),
    ("minecraft:cherry_log", hand(2.0, AXE), Drop::Itself),
    ("minecraft:pale_oak_log", hand(2.0, AXE), Drop::Itself),
    ("minecraft:poplar_log", hand(2.0, AXE), Drop::Itself),
    ("minecraft:stripped_oak_log", hand(2.0, AXE), Drop::Itself),
    (
        "minecraft:stripped_spruce_log",
        hand(2.0, AXE),
        Drop::Itself,
    ),
    ("minecraft:stripped_birch_log", hand(2.0, AXE), Drop::Itself),
    (
        "minecraft:stripped_jungle_log",
        hand(2.0, AXE),
        Drop::Itself,
    ),
    (
        "minecraft:stripped_acacia_log",
        hand(2.0, AXE),
        Drop::Itself,
    ),
    (
        "minecraft:stripped_dark_oak_log",
        hand(2.0, AXE),
        Drop::Itself,
    ),
    (
        "minecraft:stripped_mangrove_log",
        hand(2.0, AXE),
        Drop::Itself,
    ),
    (
        "minecraft:stripped_cherry_log",
        hand(2.0, AXE),
        Drop::Itself,
    ),
    (
        "minecraft:stripped_pale_oak_log",
        hand(2.0, AXE),
        Drop::Itself,
    ),
    (
        "minecraft:stripped_poplar_log",
        hand(2.0, AXE),
        Drop::Itself,
    ),
    ("minecraft:pumpkin", hand(1.0, AXE), Drop::Itself),
    (
        "minecraft:melon_block",
        hand(1.0, AXE),
        Drop::Item("minecraft:melon_slice", 3, 7),
    ),
    (
        "minecraft:oak_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:spruce_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:birch_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:jungle_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:acacia_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:dark_oak_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:mangrove_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:cherry_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:pale_oak_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:azalea_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:azalea_leaves_flowered",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:orange_poplar_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:red_poplar_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:yellow_poplar_leaves",
        sheared(0.2, HOE, SHEARS_LEAVES_SPEED),
        Drop::WithShears,
    ),
    (
        "minecraft:white_wool",
        sheared(0.8, None, SHEARS_WOOL_SPEED),
        Drop::Itself,
    ),
    ("minecraft:moss_block", hand(0.1, HOE), Drop::Itself),
    ("minecraft:short_grass", hand(0.0, None), Drop::WithShears),
    ("minecraft:tall_grass", hand(0.0, None), Drop::Nothing),
    ("minecraft:fern", hand(0.0, None), Drop::WithShears),
    ("minecraft:deadbush", hand(0.0, None), Drop::WithShears),
    ("minecraft:dandelion", hand(0.0, None), Drop::Itself),
    ("minecraft:poppy", hand(0.0, None), Drop::Itself),
    ("minecraft:torch", hand(0.0, None), Drop::Itself),
    (
        "minecraft:stone",
        needs(1.5, PICK, 1),
        Drop::Item("minecraft:cobblestone", 1, 1),
    ),
    ("minecraft:cobblestone", needs(2.0, PICK, 1), Drop::Itself),
    (
        "minecraft:mossy_cobblestone",
        needs(2.0, PICK, 1),
        Drop::Itself,
    ),
    ("minecraft:granite", needs(1.5, PICK, 1), Drop::Itself),
    ("minecraft:diorite", needs(1.5, PICK, 1), Drop::Itself),
    ("minecraft:andesite", needs(1.5, PICK, 1), Drop::Itself),
    (
        "minecraft:deepslate",
        needs(3.0, PICK, 1),
        Drop::Item("minecraft:cobbled_deepslate", 1, 1),
    ),
    (
        "minecraft:cobbled_deepslate",
        needs(3.5, PICK, 1),
        Drop::Itself,
    ),
    ("minecraft:tuff", needs(1.5, PICK, 1), Drop::Itself),
    ("minecraft:calcite", needs(0.75, PICK, 1), Drop::Itself),
    ("minecraft:sandstone", needs(0.8, PICK, 1), Drop::Itself),
    ("minecraft:red_sandstone", needs(0.8, PICK, 1), Drop::Itself),
    ("minecraft:stone_bricks", needs(1.5, PICK, 1), Drop::Itself),
    ("minecraft:brick_block", needs(2.0, PICK, 1), Drop::Itself),
    (
        "minecraft:hardened_clay",
        needs(1.25, PICK, 1),
        Drop::Itself,
    ),
    ("minecraft:netherrack", needs(0.4, PICK, 1), Drop::Itself),
    ("minecraft:end_stone", needs(3.0, PICK, 1), Drop::Itself),
    ("minecraft:furnace", needs(3.5, PICK, 1), Drop::Itself),
    (
        "minecraft:lit_furnace",
        needs(3.5, PICK, 1),
        Drop::Item("minecraft:furnace", 1, 1),
    ),
    ("minecraft:blast_furnace", needs(3.5, PICK, 1), Drop::Itself),
    (
        "minecraft:lit_blast_furnace",
        needs(3.5, PICK, 1),
        Drop::Item("minecraft:blast_furnace", 1, 1),
    ),
    ("minecraft:smoker", needs(3.5, PICK, 1), Drop::Itself),
    (
        "minecraft:lit_smoker",
        needs(3.5, PICK, 1),
        Drop::Item("minecraft:smoker", 1, 1),
    ),
    ("minecraft:crafting_table", hand(2.5, AXE), Drop::Itself),
    ("minecraft:chest", hand(2.5, AXE), Drop::Itself),
    ("minecraft:trapped_chest", hand(2.5, AXE), Drop::Itself),
    ("minecraft:barrel", hand(2.5, AXE), Drop::Itself),
    (
        "minecraft:coal_ore",
        needs(3.0, PICK, 1),
        Drop::Item("minecraft:coal", 1, 1),
    ),
    (
        "minecraft:deepslate_coal_ore",
        needs(4.5, PICK, 1),
        Drop::Item("minecraft:coal", 1, 1),
    ),
    (
        "minecraft:iron_ore",
        needs(3.0, PICK, 2),
        Drop::Item("minecraft:raw_iron", 1, 1),
    ),
    (
        "minecraft:deepslate_iron_ore",
        needs(4.5, PICK, 2),
        Drop::Item("minecraft:raw_iron", 1, 1),
    ),
    (
        "minecraft:copper_ore",
        needs(3.0, PICK, 2),
        Drop::Item("minecraft:raw_copper", 2, 5),
    ),
    (
        "minecraft:deepslate_copper_ore",
        needs(4.5, PICK, 2),
        Drop::Item("minecraft:raw_copper", 2, 5),
    ),
    (
        "minecraft:lapis_ore",
        needs(3.0, PICK, 2),
        Drop::Item("minecraft:lapis_lazuli", 4, 9),
    ),
    (
        "minecraft:deepslate_lapis_ore",
        needs(4.5, PICK, 2),
        Drop::Item("minecraft:lapis_lazuli", 4, 9),
    ),
    (
        "minecraft:gold_ore",
        needs(3.0, PICK, 3),
        Drop::Item("minecraft:raw_gold", 1, 1),
    ),
    (
        "minecraft:deepslate_gold_ore",
        needs(4.5, PICK, 3),
        Drop::Item("minecraft:raw_gold", 1, 1),
    ),
    (
        "minecraft:redstone_ore",
        needs(3.0, PICK, 3),
        Drop::Item("minecraft:redstone", 4, 5),
    ),
    (
        "minecraft:lit_redstone_ore",
        needs(3.0, PICK, 3),
        Drop::Item("minecraft:redstone", 4, 5),
    ),
    (
        "minecraft:deepslate_redstone_ore",
        needs(4.5, PICK, 3),
        Drop::Item("minecraft:redstone", 4, 5),
    ),
    (
        "minecraft:lit_deepslate_redstone_ore",
        needs(4.5, PICK, 3),
        Drop::Item("minecraft:redstone", 4, 5),
    ),
    (
        "minecraft:diamond_ore",
        needs(3.0, PICK, 3),
        Drop::Item("minecraft:diamond", 1, 1),
    ),
    (
        "minecraft:deepslate_diamond_ore",
        needs(4.5, PICK, 3),
        Drop::Item("minecraft:diamond", 1, 1),
    ),
    (
        "minecraft:emerald_ore",
        needs(3.0, PICK, 3),
        Drop::Item("minecraft:emerald", 1, 1),
    ),
    (
        "minecraft:deepslate_emerald_ore",
        needs(4.5, PICK, 3),
        Drop::Item("minecraft:emerald", 1, 1),
    ),
    (
        "minecraft:nether_gold_ore",
        needs(3.0, PICK, 1),
        Drop::Item("minecraft:gold_nugget", 2, 6),
    ),
    (
        "minecraft:quartz_ore",
        needs(3.0, PICK, 1),
        Drop::Item("minecraft:quartz", 1, 1),
    ),
    (
        "minecraft:ancient_debris",
        needs(30.0, PICK, 4),
        Drop::Itself,
    ),
    ("minecraft:obsidian", needs(50.0, PICK, 4), Drop::Itself),
    (
        "minecraft:crying_obsidian",
        needs(50.0, PICK, 4),
        Drop::Itself,
    ),
    ("minecraft:coal_block", needs(5.0, PICK, 1), Drop::Itself),
    ("minecraft:iron_block", needs(5.0, PICK, 2), Drop::Itself),
    ("minecraft:copper_block", needs(3.0, PICK, 2), Drop::Itself),
    ("minecraft:lapis_block", needs(3.0, PICK, 2), Drop::Itself),
    ("minecraft:gold_block", needs(3.0, PICK, 3), Drop::Itself),
    ("minecraft:diamond_block", needs(5.0, PICK, 3), Drop::Itself),
    ("minecraft:emerald_block", needs(5.0, PICK, 3), Drop::Itself),
    (
        "minecraft:redstone_block",
        needs(5.0, PICK, 1),
        Drop::Itself,
    ),
    (
        "minecraft:raw_iron_block",
        needs(5.0, PICK, 2),
        Drop::Itself,
    ),
    (
        "minecraft:raw_copper_block",
        needs(5.0, PICK, 2),
        Drop::Itself,
    ),
    (
        "minecraft:raw_gold_block",
        needs(5.0, PICK, 3),
        Drop::Itself,
    ),
    (
        "minecraft:netherite_block",
        needs(50.0, PICK, 4),
        Drop::Itself,
    ),
];

const STAINED: &[&str] = &[
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

fn colored(name: &str) -> Option<(BreakInfo, Drop)> {
    let short = name.strip_prefix("minecraft:")?;
    let rest = STAINED.iter().find_map(|c| short.strip_prefix(c))?;
    match rest {
        "_stained_glass" | "_stained_glass_pane" => Some((hand(0.3, None), Drop::Nothing)),
        "_wool" => Some((sheared(0.8, None, SHEARS_WOOL_SPEED), Drop::Itself)),
        "_carpet" => Some((hand(0.1, None), Drop::Itself)),
        "_concrete" => Some((needs(1.8, PICK, 1), Drop::Itself)),
        "_concrete_powder" => Some((hand(0.5, SHOVEL), Drop::Itself)),
        "_terracotta" => Some((needs(1.25, PICK, 1), Drop::Itself)),
        _ => None,
    }
}

fn rule(name: &str) -> Option<(BreakInfo, Drop)> {
    TABLE
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, info, drop)| (*info, *drop))
        .or_else(|| colored(name))
}

pub fn break_info(name: &str) -> Option<BreakInfo> {
    rule(name).map(|(info, _)| info)
}

pub fn drop_rule(name: &str) -> Option<Drop> {
    rule(name).map(|(_, drop)| drop)
}

pub fn drops<'a>(name: &'a str, held: Option<&Tool>) -> Option<DropSpec<'a>> {
    let (info, drop) = rule(name)?;
    if !info.harvestable_with(held) {
        return None;
    }
    let sheared = held.is_some_and(|t| t.kind == ToolKind::Shears);
    match drop {
        Drop::Nothing => None,
        Drop::Itself => Some(DropSpec {
            item: name,
            min: 1,
            max: 1,
        }),
        Drop::WithShears => sheared.then_some(DropSpec {
            item: name,
            min: 1,
            max: 1,
        }),
        Drop::Item(item, min, max) => Some(DropSpec { item, min, max }),
    }
}

pub fn table_names() -> impl Iterator<Item = &'static str> {
    TABLE.iter().map(|(n, _, _)| *n)
}

pub fn colored_names() -> impl Iterator<Item = String> {
    STAINED.iter().flat_map(|c| {
        [
            "_stained_glass",
            "_stained_glass_pane",
            "_wool",
            "_carpet",
            "_concrete",
            "_concrete_powder",
            "_terracotta",
        ]
        .into_iter()
        .map(move |s| format!("minecraft:{c}{s}"))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BreakConditions {
    pub on_ground: bool,
    pub underwater: bool,
    pub flying: bool,
}

pub fn damage_per_tick(info: BreakInfo, conditions: BreakConditions) -> f64 {
    damage_per_tick_with(info, conditions, None)
}

pub fn damage_per_tick_with(
    info: BreakInfo,
    conditions: BreakConditions,
    held: Option<&Tool>,
) -> f64 {
    if info.hardness.is_nan() || info.hardness <= 0.0 {
        return 1.0;
    }
    let mut speed = info.speed_with(held);
    if conditions.underwater {
        speed /= UNDERWATER_PENALTY;
    }
    if !conditions.on_ground && !conditions.flying {
        speed /= AIRBORNE_PENALTY;
    }
    let divisor = if info.harvestable_with(held) {
        HARVESTABLE_DIVISOR
    } else {
        UNHARVESTABLE_DIVISOR
    };
    speed / (info.hardness * divisor)
}

pub fn break_ticks(info: BreakInfo, conditions: BreakConditions) -> u32 {
    break_ticks_with(info, conditions, None)
}

pub fn break_ticks_with(info: BreakInfo, conditions: BreakConditions, held: Option<&Tool>) -> u32 {
    let damage = damage_per_tick_with(info, conditions, held);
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
        assert_eq!(ticks("minecraft:chest", GROUND), Some(75));
        assert_eq!(ticks("minecraft:barrel", GROUND), Some(75));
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
            let info = break_info(name).unwrap_or(hand(1.0, None));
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
        let flower = hand(0.0, None);
        assert_eq!(damage_per_tick(flower, GROUND), 1.0);
        assert_eq!(break_ticks(flower, GROUND), 0);
        assert_eq!(damage_per_tick(hand(f64::NAN, None), GROUND), 1.0);
        assert_eq!(crack_speed(0), 0);
    }

    #[test]
    fn crack_speed_matches_dragonfly() {
        assert_eq!(crack_speed(15), 4369);
        assert_eq!(crack_speed(18), 3640);
        assert_eq!(crack_speed(1), 65535);
        assert_eq!(crack_speed(u32::MAX), 0);
    }

    fn held(name: &str) -> Option<Tool> {
        crate::items::tool(name)
    }

    fn with(name: &str, tool: &str) -> Option<u32> {
        let t = held(tool);
        break_info(name).map(|i| break_ticks_with(i, GROUND, t.as_ref()))
    }

    #[test]
    fn tools_speed_up_their_blocks() {
        assert_eq!(
            with("minecraft:stone", "minecraft:wooden_pickaxe"),
            Some(23)
        );
        assert_eq!(with("minecraft:stone", "minecraft:stone_pickaxe"), Some(12));
        assert_eq!(with("minecraft:stone", "minecraft:iron_pickaxe"), Some(8));
        assert_eq!(
            with("minecraft:stone", "minecraft:diamond_pickaxe"),
            Some(6)
        );
        assert_eq!(
            with("minecraft:stone", "minecraft:netherite_pickaxe"),
            Some(5)
        );
        assert_eq!(with("minecraft:stone", "minecraft:golden_pickaxe"), Some(4));
        assert_eq!(with("minecraft:dirt", "minecraft:wooden_shovel"), Some(8));
        assert_eq!(with("minecraft:oak_log", "minecraft:stone_axe"), Some(15));
        assert_eq!(with("minecraft:stone", "minecraft:wooden_axe"), Some(150));
        assert_eq!(
            with("minecraft:dirt", "minecraft:diamond_pickaxe"),
            Some(15)
        );
        assert_eq!(with("minecraft:oak_leaves", "minecraft:shears"), Some(0));
        assert_eq!(
            with("minecraft:oak_leaves", "minecraft:wooden_hoe"),
            Some(3)
        );
    }

    #[test]
    fn effective_tool_below_the_tier_breaks_at_hand_speed() {
        assert_eq!(
            with("minecraft:iron_ore", "minecraft:wooden_pickaxe"),
            Some(300)
        );
        assert_eq!(
            with("minecraft:iron_ore", "minecraft:stone_pickaxe"),
            Some(23)
        );
        assert_eq!(
            with("minecraft:diamond_ore", "minecraft:stone_pickaxe"),
            Some(300)
        );
        assert_eq!(
            with("minecraft:obsidian", "minecraft:iron_pickaxe"),
            Some(5000)
        );
        assert_eq!(
            with("minecraft:obsidian", "minecraft:diamond_pickaxe"),
            Some(188)
        );
    }

    fn drop_of<'a>(name: &'a str, tool: &str) -> Option<(&'a str, u8, u8)> {
        let t = held(tool);
        drops(name, t.as_ref()).map(|d| (d.item, d.min, d.max))
    }

    #[test]
    fn drops_follow_the_harvest_rules() {
        for name in [
            "minecraft:chest",
            "minecraft:trapped_chest",
            "minecraft:barrel",
        ] {
            assert_eq!(drop_of(name, "minecraft:stick"), Some((name, 1, 1)));
        }
        assert_eq!(drop_of("minecraft:stone", "minecraft:stick"), None);
        assert_eq!(drop_of("minecraft:stone", "minecraft:wooden_axe"), None);
        assert_eq!(
            drop_of("minecraft:stone", "minecraft:wooden_pickaxe"),
            Some(("minecraft:cobblestone", 1, 1))
        );
        assert_eq!(
            drop_of("minecraft:grass_block", "minecraft:stick"),
            Some(("minecraft:dirt", 1, 1))
        );
        assert_eq!(
            drop_of("minecraft:glass", "minecraft:diamond_pickaxe"),
            None
        );
        assert_eq!(
            drop_of("minecraft:red_stained_glass", "minecraft:stick"),
            None
        );
        assert_eq!(drop_of("minecraft:oak_leaves", "minecraft:stick"), None);
        assert_eq!(
            drop_of("minecraft:oak_leaves", "minecraft:shears"),
            Some(("minecraft:oak_leaves", 1, 1))
        );
        assert_eq!(
            drop_of("minecraft:iron_ore", "minecraft:wooden_pickaxe"),
            None
        );
        assert_eq!(
            drop_of("minecraft:iron_ore", "minecraft:stone_pickaxe"),
            Some(("minecraft:raw_iron", 1, 1))
        );
        assert_eq!(
            drop_of("minecraft:diamond_ore", "minecraft:stone_pickaxe"),
            None
        );
        assert_eq!(
            drop_of("minecraft:diamond_ore", "minecraft:iron_pickaxe"),
            Some(("minecraft:diamond", 1, 1))
        );
        assert_eq!(
            drop_of("minecraft:lapis_ore", "minecraft:stone_pickaxe"),
            Some(("minecraft:lapis_lazuli", 4, 9))
        );
        assert_eq!(
            drop_of("minecraft:obsidian", "minecraft:diamond_pickaxe"),
            Some(("minecraft:obsidian", 1, 1))
        );
        assert_eq!(
            drop_of("minecraft:obsidian", "minecraft:iron_pickaxe"),
            None
        );
        assert_eq!(
            drop_of("minecraft:gold_ore", "minecraft:golden_pickaxe"),
            None
        );
        assert_eq!(
            drop_of("minecraft:oak_log", "minecraft:stick"),
            Some(("minecraft:oak_log", 1, 1))
        );
        assert_eq!(drop_of("minecraft:snow_layer", "minecraft:stick"), None);
        assert_eq!(
            drop_of("minecraft:snow_layer", "minecraft:wooden_shovel"),
            Some(("minecraft:snowball", 1, 1))
        );
        assert_eq!(
            drop_of("minecraft:bedrock", "minecraft:netherite_pickaxe"),
            None
        );
        assert_eq!(drop_of("minecraft:short_grass", "minecraft:stick"), None);
    }

    #[test]
    fn table_names_exist_in_vanilla_data() -> Result<(), Box<dyn std::error::Error>> {
        let blocks = crate::block_states::BlockStates::vanilla()?;
        let vanilla = crate::vanilla::Vanilla::load()?;
        let items: std::collections::HashSet<&str> =
            vanilla.items.iter().map(|i| &*i.name).collect();
        let mut names: Vec<String> = table_names().map(str::to_owned).collect();
        names.extend(colored_names());
        for name in &names {
            assert!(blocks.default_state(name).is_some(), "block {name}");
            let (_, drop) = rule(name).ok_or("rule")?;
            match drop {
                Drop::Item(item, min, max) => {
                    assert!(items.contains(item), "item {item}");
                    assert!(min >= 1 && min <= max, "{name}");
                }
                Drop::Itself | Drop::WithShears => {
                    assert!(items.contains(name.as_str()), "item {name}")
                }
                Drop::Nothing => {}
            }
        }
        Ok(())
    }
}
