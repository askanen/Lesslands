use lesslands_types::BlockPos;
use lesslands_world::{BlockStates, ItemId, ItemTable, PropertyValue, StateId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Face {
    pub const ALL: [Self; 6] = [
        Self::Down,
        Self::Up,
        Self::North,
        Self::South,
        Self::West,
        Self::East,
    ];

    pub fn from_wire(raw: u8) -> Option<Self> {
        Self::ALL.get(usize::from(raw)).copied()
    }

    pub const fn opposite(self) -> Self {
        match self {
            Self::Down => Self::Up,
            Self::Up => Self::Down,
            Self::North => Self::South,
            Self::South => Self::North,
            Self::West => Self::East,
            Self::East => Self::West,
        }
    }

    pub const fn delta(self) -> (i32, i32, i32) {
        match self {
            Self::Down => (0, -1, 0),
            Self::Up => (0, 1, 0),
            Self::North => (0, 0, -1),
            Self::South => (0, 0, 1),
            Self::West => (-1, 0, 0),
            Self::East => (1, 0, 0),
        }
    }

    pub fn offset(self, pos: BlockPos) -> Option<BlockPos> {
        let (dx, dy, dz) = self.delta();
        Some(BlockPos::new(
            pos.x.checked_add(dx)?,
            pos.y.checked_add(dy)?,
            pos.z.checked_add(dz)?,
        ))
    }

    pub const fn axis(self) -> &'static str {
        match self {
            Self::Down | Self::Up => "y",
            Self::North | Self::South => "z",
            Self::West | Self::East => "x",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Down => "down",
            Self::Up => "up",
            Self::North => "north",
            Self::South => "south",
            Self::West => "west",
            Self::East => "east",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    North,
    South,
    West,
    East,
}

impl Direction {
    pub fn from_yaw(yaw: f32) -> Self {
        if !yaw.is_finite() {
            return Self::South;
        }
        let mut y = yaw.rem_euclid(360.0);
        if y > 180.0 {
            y -= 360.0;
        }
        if y > 45.0 && y <= 135.0 {
            Self::West
        } else if y > -45.0 && y <= 45.0 {
            Self::South
        } else if y > -135.0 && y <= -45.0 {
            Self::East
        } else {
            Self::North
        }
    }

    pub const fn opposite(self) -> Self {
        match self {
            Self::North => Self::South,
            Self::South => Self::North,
            Self::West => Self::East,
            Self::East => Self::West,
        }
    }

    pub const fn rotate_left(self) -> Self {
        match self {
            Self::North => Self::West,
            Self::East => Self::North,
            Self::South => Self::East,
            Self::West => Self::South,
        }
    }

    pub const fn rotate_right(self) -> Self {
        match self {
            Self::North => Self::East,
            Self::East => Self::South,
            Self::South => Self::West,
            Self::West => Self::North,
        }
    }

    pub const fn face(self) -> Face {
        match self {
            Self::North => Face::North,
            Self::South => Face::South,
            Self::West => Face::West,
            Self::East => Face::East,
        }
    }

    pub const fn name(self) -> &'static str {
        self.face().name()
    }

    pub const fn weirdo(self) -> i32 {
        match self {
            Self::North => 3,
            Self::South => 2,
            Self::West => 1,
            Self::East => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Plain,
    Leaves,
    Pillar,
    Stairs,
    Slab,
    Door,
    Torch,
    FacingOut,
    FacingLeft,
    FacingAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    pub base: StateId,
    pub double: Option<StateId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    Bit(bool),
    Int(i32),
    Text(&'static str),
}

const ANVILS: [&str; 4] = [
    "minecraft:anvil",
    "minecraft:chipped_anvil",
    "minecraft:damaged_anvil",
    "minecraft:deprecated_anvil",
];

pub const LIQUIDS: [&str; 4] = [
    "minecraft:water",
    "minecraft:flowing_water",
    "minecraft:lava",
    "minecraft:flowing_lava",
];

pub const REPLACEABLE: [&str; 14] = [
    "minecraft:air",
    "minecraft:water",
    "minecraft:flowing_water",
    "minecraft:lava",
    "minecraft:flowing_lava",
    "minecraft:short_grass",
    "minecraft:fern",
    "minecraft:deadbush",
    "minecraft:fire",
    "minecraft:soul_fire",
    "minecraft:vine",
    "minecraft:seagrass",
    "minecraft:tall_grass",
    "minecraft:large_fern",
];

pub const DOUBLE_PLANTS: [&str; 2] = ["minecraft:tall_grass", "minecraft:large_fern"];

const INTERACTABLE: [&str; 26] = [
    "minecraft:crafting_table",
    "minecraft:furnace",
    "minecraft:lit_furnace",
    "minecraft:blast_furnace",
    "minecraft:lit_blast_furnace",
    "minecraft:smoker",
    "minecraft:lit_smoker",
    "minecraft:chest",
    "minecraft:trapped_chest",
    "minecraft:ender_chest",
    "minecraft:barrel",
    "minecraft:enchanting_table",
    "minecraft:brewing_stand",
    "minecraft:loom",
    "minecraft:stonecutter_block",
    "minecraft:grindstone",
    "minecraft:cartography_table",
    "minecraft:smithing_table",
    "minecraft:hopper",
    "minecraft:dispenser",
    "minecraft:dropper",
    "minecraft:beacon",
    "minecraft:lectern",
    "minecraft:lever",
    "minecraft:crafter",
    "minecraft:undyed_shulker_box",
];

const INTERACTABLE_SUFFIXES: [&str; 7] = [
    "_door",
    "_trapdoor",
    "_fence_gate",
    "_button",
    "_anvil",
    "_shulker_box",
    "copper_chest",
];

pub fn is_interactable(name: &str) -> bool {
    INTERACTABLE.contains(&name)
        || ANVILS.contains(&name)
        || name == "minecraft:trapdoor"
        || name == "minecraft:fence_gate"
        || INTERACTABLE_SUFFIXES.iter().any(|s| name.ends_with(s))
}

pub fn is_door(name: &str) -> bool {
    name.ends_with("_door")
}

fn keys(states: &BlockStates, base: StateId) -> Vec<&str> {
    let mut keys: Vec<&str> = states
        .state(base)
        .map(|s| s.properties.iter().map(|(k, _)| &**k).collect())
        .unwrap_or_default();
    keys.sort_unstable();
    keys
}

pub fn classify(states: &BlockStates, base: StateId) -> Option<Kind> {
    let name = &*states.state(base)?.name;
    if ANVILS.contains(&name) {
        return Some(Kind::FacingLeft);
    }
    let kind = match keys(states, base).as_slice() {
        [] | ["age_bit"] => Kind::Plain,
        ["persistent_bit", "update_bit"] => Kind::Leaves,
        ["pillar_axis"] | ["deprecated", "pillar_axis"] => Kind::Pillar,
        ["minecraft:corner", "upside_down_bit", "weirdo_direction"] => Kind::Stairs,
        ["minecraft:vertical_half"] if name.ends_with("_slab") && !name.contains("double") => {
            Kind::Slab
        }
        [
            "door_hinge_bit",
            "minecraft:cardinal_direction",
            "open_bit",
            "upper_block_bit",
        ] => Kind::Door,
        ["torch_facing_direction"] => Kind::Torch,
        ["minecraft:cardinal_direction"] => Kind::FacingOut,
        ["facing_direction", "open_bit"] => Kind::FacingAll,
        _ => return None,
    };
    Some(kind)
}

pub fn double_slab_name(name: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(2);
    if let Some(stem) = name.strip_suffix("_slab") {
        out.push(format!("{stem}_double_slab"));
    }
    if let Some(stem) = name.strip_suffix("cut_copper_slab") {
        out.push(format!("{stem}double_cut_copper_slab"));
    }
    out
}

pub fn prop<'a>(states: &'a BlockStates, id: StateId, key: &str) -> Option<&'a PropertyValue> {
    states
        .state(id)?
        .properties
        .iter()
        .find(|(k, _)| &**k == key)
        .map(|(_, v)| v)
}

fn convert(old: &PropertyValue, value: Value) -> Option<PropertyValue> {
    Some(match (old, value) {
        (PropertyValue::Byte(_), Value::Bit(b)) => PropertyValue::Byte(u8::from(b)),
        (PropertyValue::Byte(_), Value::Int(i)) => PropertyValue::Byte(u8::try_from(i).ok()?),
        (PropertyValue::Int(_), Value::Int(i)) => PropertyValue::Int(i),
        (PropertyValue::Int(_), Value::Bit(b)) => PropertyValue::Int(i32::from(b)),
        (PropertyValue::Short(_), Value::Int(i)) => PropertyValue::Short(i16::try_from(i).ok()?),
        (PropertyValue::String(_), Value::Text(s)) => PropertyValue::String(s.into()),
        _ => return None,
    })
}

pub fn with(states: &BlockStates, base: StateId, overrides: &[(&str, Value)]) -> Option<StateId> {
    let state = states.state(base)?;
    let mut props = Vec::with_capacity(state.properties.len());
    for (k, v) in &state.properties {
        let value = match overrides.iter().find(|(o, _)| *o == &**k) {
            Some((_, new)) => convert(v, *new)?,
            None => v.clone(),
        };
        props.push((&**k, value));
    }
    if overrides
        .iter()
        .any(|(o, _)| !state.properties.iter().any(|(k, _)| &**k == *o))
    {
        return None;
    }
    states.find(&state.name, &props)
}

#[derive(Debug, Clone, Default)]
pub struct Table {
    entries: Vec<Option<Entry>>,
}

impl Table {
    pub fn new(items: &ItemTable, states: &BlockStates) -> Self {
        let mut entries = vec![None; items.len()];
        for id in items.ids() {
            let Some(base) = items.get(id).and_then(|d| d.block) else {
                continue;
            };
            let Some(kind) = classify(states, base) else {
                continue;
            };
            let double = if kind == Kind::Slab {
                let name = states.state(base).map_or("", |s| &*s.name);
                double_slab_name(name)
                    .iter()
                    .find_map(|n| states.default_state(n))
            } else {
                None
            };
            if kind == Kind::Slab && double.is_none() {
                continue;
            }
            if let Some(slot) = entries.get_mut(id.index()) {
                *slot = Some(Entry { kind, base, double });
            }
        }
        Self { entries }
    }

    pub fn get(&self, item: ItemId) -> Option<Entry> {
        self.entries.get(item.index()).copied().flatten()
    }

    pub fn supported(&self) -> usize {
        self.entries.iter().flatten().count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_world::Vanilla;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn setup() -> Result<(BlockStates, ItemTable), Box<dyn std::error::Error>> {
        let states = BlockStates::vanilla()?;
        let items =
            ItemTable::new(&Vanilla::load()?.items, &states).map_err(|e| format!("{e:?}"))?;
        Ok((states, items))
    }

    #[test]
    fn yaw_maps_to_the_dragonfly_directions() {
        assert_eq!(Direction::from_yaw(0.0), Direction::South);
        assert_eq!(Direction::from_yaw(45.0), Direction::South);
        assert_eq!(Direction::from_yaw(46.0), Direction::West);
        assert_eq!(Direction::from_yaw(90.0), Direction::West);
        assert_eq!(Direction::from_yaw(180.0), Direction::North);
        assert_eq!(Direction::from_yaw(-180.0), Direction::North);
        assert_eq!(Direction::from_yaw(-90.0), Direction::East);
        assert_eq!(Direction::from_yaw(270.0), Direction::East);
        assert_eq!(Direction::from_yaw(-450.0), Direction::East);
        assert_eq!(Direction::from_yaw(f32::NAN), Direction::South);
        assert_eq!(Direction::North.weirdo(), 3);
        assert_eq!(Direction::East.weirdo(), 0);
        assert_eq!(Direction::North.rotate_right(), Direction::East);
        assert_eq!(Direction::North.rotate_left(), Direction::West);
    }

    #[test]
    fn faces_follow_the_wire_order() {
        assert_eq!(Face::from_wire(0), Some(Face::Down));
        assert_eq!(Face::from_wire(5), Some(Face::East));
        assert_eq!(Face::from_wire(6), None);
        assert_eq!(
            Face::North.offset(BlockPos::new(0, 0, 0)),
            Some(BlockPos::new(0, 0, -1))
        );
        assert_eq!(Face::Up.offset(BlockPos::new(0, i32::MAX, 0)), None);
        for f in Face::ALL {
            assert_eq!(f.opposite().opposite(), f);
        }
    }

    #[test]
    fn every_slab_has_a_double() -> TestResult {
        let (states, items) = setup()?;
        let mut slabs = 0;
        for id in items.ids() {
            let Some(base) = items.get(id).and_then(|d| d.block) else {
                continue;
            };
            if classify(&states, base) == Some(Kind::Slab) {
                slabs += 1;
                let name = states.state(base).map_or("", |s| &*s.name);
                let found = double_slab_name(name)
                    .iter()
                    .any(|n| states.default_state(n).is_some());
                assert!(found, "{name}");
            }
        }
        assert!(slabs > 100, "{slabs}");
        Ok(())
    }

    #[test]
    fn the_table_covers_the_common_building_blocks() -> TestResult {
        let (states, items) = setup()?;
        let table = Table::new(&items, &states);
        let kind = |name: &str| {
            items
                .by_name(name)
                .and_then(|id| table.get(id))
                .map(|e| e.kind)
        };
        assert_eq!(kind("minecraft:stone"), Some(Kind::Plain));
        assert_eq!(kind("minecraft:crafting_table"), Some(Kind::Plain));
        assert_eq!(kind("minecraft:oak_log"), Some(Kind::Pillar));
        assert_eq!(kind("minecraft:hay_block"), Some(Kind::Pillar));
        assert_eq!(kind("minecraft:oak_stairs"), Some(Kind::Stairs));
        assert_eq!(kind("minecraft:oak_slab"), Some(Kind::Slab));
        assert_eq!(kind("minecraft:cut_copper_slab"), Some(Kind::Slab));
        assert_eq!(kind("minecraft:wooden_door"), Some(Kind::Door));
        assert_eq!(kind("minecraft:iron_door"), Some(Kind::Door));
        assert_eq!(kind("minecraft:torch"), Some(Kind::Torch));
        assert_eq!(kind("minecraft:furnace"), Some(Kind::FacingOut));
        assert_eq!(kind("minecraft:chest"), Some(Kind::FacingOut));
        assert_eq!(kind("minecraft:trapped_chest"), Some(Kind::FacingOut));
        assert_eq!(kind("minecraft:barrel"), Some(Kind::FacingAll));
        assert_eq!(kind("minecraft:anvil"), Some(Kind::FacingLeft));
        assert_eq!(kind("minecraft:oak_leaves"), Some(Kind::Leaves));
        assert_eq!(kind("minecraft:oak_sapling"), Some(Kind::Plain));
        assert_eq!(kind("minecraft:oak_fence"), None);
        assert_eq!(kind("minecraft:stone_button"), None);
        assert_eq!(kind("minecraft:diamond_pickaxe"), None);
        assert!(table.supported() > 900, "{}", table.supported());
        Ok(())
    }

    #[test]
    fn overrides_keep_the_property_types() -> TestResult {
        let (states, _) = setup()?;
        let stairs = states
            .default_state("minecraft:oak_stairs")
            .ok_or("stairs")?;
        let turned = with(
            &states,
            stairs,
            &[
                ("weirdo_direction", Value::Int(2)),
                ("upside_down_bit", Value::Bit(true)),
            ],
        )
        .ok_or("no turned stairs")?;
        assert_eq!(
            prop(&states, turned, "weirdo_direction"),
            Some(&PropertyValue::Int(2))
        );
        assert_eq!(
            prop(&states, turned, "upside_down_bit"),
            Some(&PropertyValue::Byte(1))
        );
        assert_eq!(with(&states, stairs, &[("nope", Value::Int(1))]), None);
        assert_eq!(
            with(&states, stairs, &[("weirdo_direction", Value::Int(9))]),
            None
        );
        assert_eq!(
            with(&states, stairs, &[("weirdo_direction", Value::Text("x"))]),
            None
        );
        Ok(())
    }

    #[test]
    fn ui_blocks_and_doors_are_interactable() {
        for name in [
            "minecraft:crafting_table",
            "minecraft:furnace",
            "minecraft:chest",
            "minecraft:wooden_door",
            "minecraft:spruce_trapdoor",
            "minecraft:trapdoor",
            "minecraft:chipped_anvil",
            "minecraft:red_shulker_box",
            "minecraft:waxed_copper_chest",
        ] {
            assert!(is_interactable(name), "{name}");
        }
        for name in ["minecraft:stone", "minecraft:oak_log", "minecraft:oak_slab"] {
            assert!(!is_interactable(name), "{name}");
        }
    }
}
