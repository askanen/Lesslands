use std::collections::HashMap;

use crate::block_states::{BlockStates, StateId};
use crate::vanilla::ItemEntry;

pub const MAX_STACK: u8 = 64;
pub const SHEARS_DURABILITY: u16 = 238;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolKind {
    Pickaxe,
    Axe,
    Shovel,
    Hoe,
    Sword,
    Shears,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolTier {
    Wood,
    Gold,
    Stone,
    Copper,
    Iron,
    Diamond,
    Netherite,
}

impl ToolTier {
    pub const ALL: [Self; 7] = [
        Self::Wood,
        Self::Gold,
        Self::Stone,
        Self::Copper,
        Self::Iron,
        Self::Diamond,
        Self::Netherite,
    ];

    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Wood => "wooden",
            Self::Gold => "golden",
            Self::Stone => "stone",
            Self::Copper => "copper",
            Self::Iron => "iron",
            Self::Diamond => "diamond",
            Self::Netherite => "netherite",
        }
    }

    pub const fn harvest_level(self) -> u8 {
        match self {
            Self::Wood | Self::Gold => 1,
            Self::Stone | Self::Copper => 2,
            Self::Iron => 3,
            Self::Diamond | Self::Netherite => 4,
        }
    }

    pub const fn durability(self) -> u16 {
        match self {
            Self::Wood => 59,
            Self::Gold => 32,
            Self::Stone => 131,
            Self::Copper => 190,
            Self::Iron => 250,
            Self::Diamond => 1561,
            Self::Netherite => 2031,
        }
    }

    pub const fn speed(self) -> f64 {
        match self {
            Self::Wood => 2.0,
            Self::Gold => 12.0,
            Self::Stone => 4.0,
            Self::Copper => 5.0,
            Self::Iron => 6.0,
            Self::Diamond => 8.0,
            Self::Netherite => 9.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tool {
    pub kind: ToolKind,
    pub level: u8,
    pub speed: f64,
    pub durability: u16,
    pub wear_per_block: u16,
}

const TOOL_SUFFIXES: [(&str, ToolKind); 5] = [
    ("_pickaxe", ToolKind::Pickaxe),
    ("_axe", ToolKind::Axe),
    ("_shovel", ToolKind::Shovel),
    ("_hoe", ToolKind::Hoe),
    ("_sword", ToolKind::Sword),
];

pub fn tool(name: &str) -> Option<Tool> {
    let short = name.strip_prefix("minecraft:")?;
    if short == "shears" {
        return Some(Tool {
            kind: ToolKind::Shears,
            level: 1,
            speed: 1.0,
            durability: SHEARS_DURABILITY,
            wear_per_block: 1,
        });
    }
    let (kind, prefix) = TOOL_SUFFIXES
        .iter()
        .find_map(|(suffix, kind)| short.strip_suffix(suffix).map(|p| (*kind, p)))?;
    let tier = ToolTier::ALL.into_iter().find(|t| t.prefix() == prefix)?;
    Some(Tool {
        kind,
        level: tier.harvest_level(),
        speed: tier.speed(),
        durability: tier.durability(),
        wear_per_block: if kind == ToolKind::Sword { 2 } else { 1 },
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArmorSlot {
    Head,
    Chest,
    Legs,
    Feet,
}

impl ArmorSlot {
    pub const fn index(self) -> usize {
        match self {
            Self::Head => 0,
            Self::Chest => 1,
            Self::Legs => 2,
            Self::Feet => 3,
        }
    }
}

pub fn armor_slot(name: &str) -> Option<ArmorSlot> {
    let short = name.strip_prefix("minecraft:")?;
    if short == "elytra" {
        return Some(ArmorSlot::Chest);
    }
    if matches!(short, "carved_pumpkin" | "turtle_helmet")
        || short.ends_with("_skull")
        || short.ends_with("_head")
    {
        return Some(ArmorSlot::Head);
    }
    [
        ("_helmet", ArmorSlot::Head),
        ("_chestplate", ArmorSlot::Chest),
        ("_leggings", ArmorSlot::Legs),
        ("_boots", ArmorSlot::Feet),
    ]
    .into_iter()
    .find_map(|(suffix, slot)| short.ends_with(suffix).then_some(slot))
}

const SINGLE_SUFFIXES: &[&str] = &[
    "_pickaxe",
    "_axe",
    "_shovel",
    "_hoe",
    "_sword",
    "_helmet",
    "_chestplate",
    "_leggings",
    "_boots",
    "_boat",
    "_bucket",
    "_horse_armor",
    "_bundle",
    "_bed",
    "_stew",
    "_soup",
    "potion",
];

const SINGLE_NAMES: &[&str] = &[
    "shears",
    "bow",
    "crossbow",
    "trident",
    "mace",
    "shield",
    "elytra",
    "fishing_rod",
    "flint_and_steel",
    "carrot_on_a_stick",
    "warped_fungus_on_a_stick",
    "saddle",
    "minecart",
    "chest_minecart",
    "hopper_minecart",
    "tnt_minecart",
    "command_block_minecart",
    "enchanted_book",
    "writable_book",
    "written_book",
    "totem_of_undying",
    "cake",
    "spyglass",
    "brush",
    "goat_horn",
    "bundle",
    "debug_stick",
    "wolf_armor",
    "turtle_helmet",
];

const SIXTEEN_SUFFIXES: &[&str] = &["_sign", "_banner"];

const SIXTEEN_NAMES: &[&str] = &[
    "ender_pearl",
    "snowball",
    "egg",
    "blue_egg",
    "brown_egg",
    "bucket",
    "banner",
    "armor_stand",
    "honey_bottle",
    "wind_charge",
];

pub fn max_stack(name: &str) -> u8 {
    let Some(short) = name.strip_prefix("minecraft:") else {
        return MAX_STACK;
    };
    if SIXTEEN_NAMES.contains(&short) {
        return 16;
    }
    if SINGLE_NAMES.contains(&short)
        || short.starts_with("music_disc_")
        || SINGLE_SUFFIXES.iter().any(|s| short.ends_with(s))
    {
        return 1;
    }
    if SIXTEEN_SUFFIXES.iter().any(|s| short.ends_with(s)) {
        return 16;
    }
    MAX_STACK
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId(u16);

impl ItemId {
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemDef {
    pub name: Box<str>,
    pub network_id: i16,
    pub max_stack: u8,
    pub tool: Option<Tool>,
    pub armor: Option<ArmorSlot>,
    pub block: Option<StateId>,
}

impl ItemDef {
    pub fn durability(&self) -> u16 {
        self.tool.map_or(0, |t| t.durability)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Stack {
    pub item: ItemId,
    pub count: u8,
    pub damage: u16,
}

impl Stack {
    pub const fn new(item: ItemId, count: u8) -> Self {
        Self {
            item,
            count,
            damage: 0,
        }
    }

    pub fn comparable(&self, other: &Self) -> bool {
        self.item == other.item && self.damage == other.damage
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemTableError {
    TooMany,
}

#[derive(Debug)]
pub struct ItemTable {
    defs: Vec<ItemDef>,
    by_name: HashMap<Box<str>, ItemId>,
    by_network: HashMap<i16, ItemId>,
}

impl ItemTable {
    pub fn new(items: &[ItemEntry], blocks: &BlockStates) -> Result<Self, ItemTableError> {
        let mut defs = Vec::with_capacity(items.len());
        let mut by_name = HashMap::with_capacity(items.len());
        let mut by_network = HashMap::with_capacity(items.len());
        for entry in items {
            if entry.runtime_id == 0
                || &*entry.name == "minecraft:air"
                || by_name.contains_key(&entry.name)
            {
                continue;
            }
            let id = ItemId(u16::try_from(defs.len()).map_err(|_| ItemTableError::TooMany)?);
            defs.push(ItemDef {
                name: entry.name.clone(),
                network_id: entry.runtime_id,
                max_stack: max_stack(&entry.name),
                tool: tool(&entry.name),
                armor: armor_slot(&entry.name),
                block: blocks.default_state(&entry.name),
            });
            by_name.insert(entry.name.clone(), id);
            by_network.insert(entry.runtime_id, id);
        }
        Ok(Self {
            defs,
            by_name,
            by_network,
        })
    }

    pub fn len(&self) -> usize {
        self.defs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    pub fn get(&self, id: ItemId) -> Option<&ItemDef> {
        self.defs.get(id.index())
    }

    pub fn by_name(&self, name: &str) -> Option<ItemId> {
        self.by_name.get(name).copied()
    }

    pub fn by_network_id(&self, network_id: i16) -> Option<ItemId> {
        self.by_network.get(&network_id).copied()
    }

    pub fn ids(&self) -> impl Iterator<Item = ItemId> + '_ {
        (0..self.defs.len()).filter_map(|i| u16::try_from(i).ok().map(ItemId))
    }

    pub fn max_stack(&self, id: ItemId) -> u8 {
        self.get(id).map_or(1, |d| d.max_stack)
    }

    pub fn tool(&self, id: ItemId) -> Option<Tool> {
        self.get(id).and_then(|d| d.tool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vanilla::Vanilla;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn table() -> Result<ItemTable, Box<dyn std::error::Error>> {
        let vanilla = Vanilla::load()?;
        let blocks = BlockStates::vanilla()?;
        ItemTable::new(&vanilla.items, &blocks).map_err(|e| format!("{e:?}").into())
    }

    #[test]
    fn tools_follow_their_tier() {
        let pick = tool("minecraft:wooden_pickaxe");
        assert_eq!(
            pick,
            Some(Tool {
                kind: ToolKind::Pickaxe,
                level: 1,
                speed: 2.0,
                durability: 59,
                wear_per_block: 1,
            })
        );
        assert_eq!(
            tool("minecraft:netherite_sword").map(|t| (t.level, t.wear_per_block)),
            Some((4, 2))
        );
        assert_eq!(
            tool("minecraft:golden_axe").map(|t| (t.speed, t.durability)),
            Some((12.0, 32))
        );
        assert_eq!(
            tool("minecraft:shears").map(|t| t.durability),
            Some(SHEARS_DURABILITY)
        );
        assert_eq!(tool("minecraft:stick"), None);
        assert_eq!(tool("minecraft:pickaxe"), None);
        assert_eq!(tool("minecraft:leather_pickaxe"), None);
        assert_eq!(tool("wooden_pickaxe"), None);
    }

    #[test]
    fn stack_sizes() {
        assert_eq!(max_stack("minecraft:dirt"), 64);
        assert_eq!(max_stack("minecraft:iron_pickaxe"), 1);
        assert_eq!(max_stack("minecraft:water_bucket"), 1);
        assert_eq!(max_stack("minecraft:bucket"), 16);
        assert_eq!(max_stack("minecraft:oak_sign"), 16);
        assert_eq!(max_stack("minecraft:ender_pearl"), 16);
        assert_eq!(max_stack("minecraft:diamond_chestplate"), 1);
        assert_eq!(max_stack("minecraft:music_disc_cat"), 1);
        assert_eq!(max_stack("minecraft:splash_potion"), 1);
        assert_eq!(max_stack("minecraft:oak_boat"), 1);
        assert_eq!(max_stack("minecraft:stick"), 64);
        assert_eq!(max_stack("minecraft:axe_handle_not_an_item"), 64);
    }

    #[test]
    fn armor_slots() {
        assert_eq!(armor_slot("minecraft:iron_helmet"), Some(ArmorSlot::Head));
        assert_eq!(armor_slot("minecraft:elytra"), Some(ArmorSlot::Chest));
        assert_eq!(
            armor_slot("minecraft:copper_leggings"),
            Some(ArmorSlot::Legs)
        );
        assert_eq!(
            armor_slot("minecraft:netherite_boots"),
            Some(ArmorSlot::Feet)
        );
        assert_eq!(armor_slot("minecraft:dirt"), None);
    }

    #[test]
    fn vanilla_table_resolves_names_and_blocks() -> TestResult {
        let items = table()?;
        assert!(items.len() > 1500);
        let dirt = items.by_name("minecraft:dirt").ok_or("dirt")?;
        let def = items.get(dirt).ok_or("dirt def")?;
        assert!(def.block.is_some());
        assert_eq!(items.by_network_id(def.network_id), Some(dirt));
        let pick = items.by_name("minecraft:wooden_pickaxe").ok_or("pick")?;
        assert_eq!(items.max_stack(pick), 1);
        assert_eq!(items.get(pick).map(ItemDef::durability), Some(59));
        assert!(items.get(pick).is_some_and(|d| d.block.is_none()));
        assert_eq!(items.by_name("minecraft:air"), None);
        for tier in ToolTier::ALL {
            for kind in ["pickaxe", "axe", "shovel", "hoe", "sword"] {
                let name = format!("minecraft:{}_{kind}", tier.prefix());
                let id = items.by_name(&name).ok_or(name.clone())?;
                assert!(items.tool(id).is_some(), "{name}");
            }
        }
        Ok(())
    }

    #[test]
    fn network_ids_are_unique() -> TestResult {
        let items = table()?;
        let mut seen = std::collections::HashSet::new();
        for id in items.ids() {
            let def = items.get(id).ok_or("def")?;
            assert!(seen.insert(def.network_id), "{}", def.name);
        }
        Ok(())
    }
}
