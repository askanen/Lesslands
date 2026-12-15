use lesslands_proto::packets::crafting::furnace_container;
use lesslands_proto::packets::inventory::container;
use lesslands_proto::packets::sound::sound_event;
use lesslands_types::BlockPos;
use lesslands_world::nbt::{self, Encoding, NbtError, Tag};
use lesslands_world::{BlockEntity, ItemTable, NamedStack, Stack};

use crate::placement::Direction;

pub const SLOTS: usize = 27;
pub const DOUBLE_SLOTS: usize = 2 * SLOTS;
pub const FACING: &str = "minecraft:cardinal_direction";
pub const OPEN_BIT: &str = "open_bit";

const KEY_PAIR_X: &str = "pair_x";
const KEY_PAIR_Z: &str = "pair_z";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Chest,
    TrappedChest,
    Barrel,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Chest, Self::TrappedChest, Self::Barrel];

    pub fn of_block(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.block() == name)
    }

    pub const fn block(self) -> &'static str {
        match self {
            Self::Chest => "minecraft:chest",
            Self::TrappedChest => "minecraft:trapped_chest",
            Self::Barrel => "minecraft:barrel",
        }
    }

    pub const fn pairs(self) -> bool {
        !matches!(self, Self::Barrel)
    }

    pub const fn entity_id(self) -> &'static str {
        match self {
            Self::Chest | Self::TrappedChest => "Chest",
            Self::Barrel => "Barrel",
        }
    }

    pub const fn container(self) -> u8 {
        match self {
            Self::Chest | Self::TrappedChest => container::LEVEL_ENTITY,
            Self::Barrel => container::BARREL,
        }
    }

    pub const fn accepts_container(self, id: u8) -> bool {
        id == container::LEVEL_ENTITY || id == self.container()
    }

    pub const fn open_sound(self) -> &'static str {
        match self {
            Self::Chest | Self::TrappedChest => sound_event::CHEST_OPEN,
            Self::Barrel => sound_event::BARREL_OPEN,
        }
    }

    pub const fn close_sound(self) -> &'static str {
        match self {
            Self::Chest | Self::TrappedChest => sound_event::CHEST_CLOSED,
            Self::Barrel => sound_event::BARREL_CLOSE,
        }
    }
}

pub const fn is_block_container(id: u8) -> bool {
    matches!(
        id,
        container::LEVEL_ENTITY
            | container::BARREL
            | furnace_container::FUEL
            | furnace_container::INGREDIENT
            | furnace_container::RESULT
            | furnace_container::BLAST_FURNACE_INGREDIENT
            | furnace_container::SMOKER_INGREDIENT
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chest {
    pub kind: Kind,
    pub slots: [Option<Stack>; SLOTS],
    pub pair: Option<BlockPos>,
}

pub fn stack_from(named: &NamedStack, items: &ItemTable) -> Option<Stack> {
    let item = items.by_name(&named.name)?;
    let count = named.count.min(items.max_stack(item));
    if count == 0 {
        return None;
    }
    let damage = match items.tool(item) {
        Some(tool) if tool.durability > 0 => named.damage.min(tool.durability - 1),
        _ => 0,
    };
    Some(Stack {
        item,
        count,
        damage,
    })
}

pub fn adjacent(a: BlockPos, b: BlockPos) -> bool {
    a.y == b.y
        && (i64::from(a.x) - i64::from(b.x)).abs() + (i64::from(a.z) - i64::from(b.z)).abs() == 1
}

pub fn facing(value: &str) -> Option<Direction> {
    [
        Direction::North,
        Direction::South,
        Direction::West,
        Direction::East,
    ]
    .into_iter()
    .find(|d| d.name() == value)
}

pub fn neighbours(pos: BlockPos, facing: Direction) -> [Option<BlockPos>; 2] {
    [
        facing.rotate_left().face().offset(pos),
        facing.rotate_right().face().offset(pos),
    ]
}

pub fn leads(pos: BlockPos, facing: Direction, partner: BlockPos) -> bool {
    facing.rotate_right().face().offset(pos) != Some(partner)
}

impl Chest {
    pub const fn new(kind: Kind) -> Self {
        Self {
            kind,
            slots: [None; SLOTS],
            pair: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(Option::is_none)
    }

    pub fn contents(&self) -> impl Iterator<Item = Stack> + '_ {
        self.slots.iter().filter_map(|s| *s)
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
        if let Some(pair) = self.pair {
            e.values = vec![
                (KEY_PAIR_X.into(), i64::from(pair.x)),
                (KEY_PAIR_Z.into(), i64::from(pair.z)),
            ];
        }
        e
    }

    pub fn from_record(record: &BlockEntity, items: &ItemTable) -> Option<Self> {
        let kind = Kind::of_block(&record.kind)?;
        let mut chest = Self::new(kind);
        for (slot, named) in &record.items {
            if let Some(cell) = chest.slots.get_mut(usize::from(*slot)) {
                *cell = stack_from(named, items);
            }
        }
        chest.pair = stored_pair(record);
        Some(chest)
    }
}

pub fn stored_pair(record: &BlockEntity) -> Option<BlockPos> {
    if !Kind::of_block(&record.kind)?.pairs() {
        return None;
    }
    let coord = |key| record.value(key).and_then(|v| i32::try_from(v).ok());
    let pair = BlockPos::new(coord(KEY_PAIR_X)?, record.pos.y, coord(KEY_PAIR_Z)?);
    adjacent(record.pos, pair).then_some(pair)
}

pub fn network_nbt(kind: Kind, pos: BlockPos, pair: Option<BlockPos>) -> Result<Vec<u8>, NbtError> {
    nbt::write("", &tag(kind, pos, pair), Encoding::NetworkLittleEndian)
}

pub fn tag(kind: Kind, pos: BlockPos, pair: Option<BlockPos>) -> Tag {
    let mut fields: Vec<(Box<str>, Tag)> = vec![
        ("id".into(), Tag::String(kind.entity_id().into())),
        ("x".into(), Tag::Int(pos.x)),
        ("y".into(), Tag::Int(pos.y)),
        ("z".into(), Tag::Int(pos.z)),
    ];
    if let Some(pair) = pair.filter(|_| kind.pairs()) {
        fields.push(("pairx".into(), Tag::Int(pair.x)));
        fields.push(("pairz".into(), Tag::Int(pair.z)));
    }
    Tag::Compound(fields)
}

#[cfg(test)]
mod tests;
