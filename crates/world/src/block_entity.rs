use std::fmt;

use lesslands_types::BlockPos;

use crate::chunk::{MAX_Y, MIN_Y};

pub const MAX_BLOCK_ENTITIES: usize = 4096;
pub const MAX_ENTITY_ITEMS: usize = 64;
pub const MAX_ENTITY_VALUES: usize = 32;
pub const MAX_ENTITY_NAME_LEN: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedStack {
    pub name: Box<str>,
    pub count: u8,
    pub damage: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntity {
    pub pos: BlockPos,
    pub kind: Box<str>,
    pub items: Vec<(u8, NamedStack)>,
    pub values: Vec<(Box<str>, i64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockEntityError {
    OutsideChunk,
    Height(i32),
    TooMany,
    TooManyItems(usize),
    TooManyValues(usize),
    NameTooLong(usize),
    DuplicateSlot(u8),
    DuplicateValue,
    EmptyStack,
}

impl fmt::Display for BlockEntityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideChunk => f.write_str("block entity outside its chunk"),
            Self::Height(y) => write!(f, "block entity at y {y} outside {MIN_Y}..={MAX_Y}"),
            Self::TooMany => write!(f, "more than {MAX_BLOCK_ENTITIES} block entities"),
            Self::TooManyItems(n) => write!(f, "{n} items exceed {MAX_ENTITY_ITEMS}"),
            Self::TooManyValues(n) => write!(f, "{n} values exceed {MAX_ENTITY_VALUES}"),
            Self::NameTooLong(n) => write!(f, "name of {n} bytes exceeds {MAX_ENTITY_NAME_LEN}"),
            Self::DuplicateSlot(s) => write!(f, "slot {s} appears twice"),
            Self::DuplicateValue => f.write_str("a value appears twice"),
            Self::EmptyStack => f.write_str("empty item stack"),
        }
    }
}

impl std::error::Error for BlockEntityError {}

impl BlockEntity {
    pub fn new(pos: BlockPos, kind: &str) -> Self {
        Self {
            pos,
            kind: kind.into(),
            items: Vec::new(),
            values: Vec::new(),
        }
    }

    pub fn value(&self, key: &str) -> Option<i64> {
        self.values
            .iter()
            .find(|(k, _)| &**k == key)
            .map(|(_, v)| *v)
    }

    pub fn item(&self, slot: u8) -> Option<&NamedStack> {
        self.items.iter().find(|(s, _)| *s == slot).map(|(_, i)| i)
    }

    pub fn validate(&self) -> Result<(), BlockEntityError> {
        if !(MIN_Y..=MAX_Y).contains(&self.pos.y) {
            return Err(BlockEntityError::Height(self.pos.y));
        }
        if self.kind.len() > MAX_ENTITY_NAME_LEN {
            return Err(BlockEntityError::NameTooLong(self.kind.len()));
        }
        if self.items.len() > MAX_ENTITY_ITEMS {
            return Err(BlockEntityError::TooManyItems(self.items.len()));
        }
        if self.values.len() > MAX_ENTITY_VALUES {
            return Err(BlockEntityError::TooManyValues(self.values.len()));
        }
        for (i, (slot, stack)) in self.items.iter().enumerate() {
            if stack.name.len() > MAX_ENTITY_NAME_LEN {
                return Err(BlockEntityError::NameTooLong(stack.name.len()));
            }
            if stack.count == 0 {
                return Err(BlockEntityError::EmptyStack);
            }
            if self.items.iter().skip(i + 1).any(|(s, _)| s == slot) {
                return Err(BlockEntityError::DuplicateSlot(*slot));
            }
        }
        for (i, (key, _)) in self.values.iter().enumerate() {
            if key.len() > MAX_ENTITY_NAME_LEN {
                return Err(BlockEntityError::NameTooLong(key.len()));
            }
            if self.values.iter().skip(i + 1).any(|(k, _)| k == key) {
                return Err(BlockEntityError::DuplicateValue);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn furnace() -> BlockEntity {
        let mut e = BlockEntity::new(BlockPos::new(3, 64, -2), "minecraft:furnace");
        e.items.push((
            0,
            NamedStack {
                name: "minecraft:raw_iron".into(),
                count: 3,
                damage: 0,
            },
        ));
        e.values.push(("cook".into(), 40));
        e
    }

    #[test]
    fn records_are_validated() {
        let ok = furnace();
        assert_eq!(ok.validate(), Ok(()));
        assert_eq!(ok.value("cook"), Some(40));
        assert_eq!(ok.item(0).map(|s| s.count), Some(3));
        let mut high = furnace();
        high.pos.y = MAX_Y + 1;
        assert_eq!(high.validate(), Err(BlockEntityError::Height(MAX_Y + 1)));
        let mut dup = furnace();
        dup.items.extend(dup.items.first().cloned());
        assert_eq!(dup.validate(), Err(BlockEntityError::DuplicateSlot(0)));
        let mut empty = furnace();
        if let Some(item) = empty.items.first_mut() {
            item.1.count = 0;
        }
        assert_eq!(empty.validate(), Err(BlockEntityError::EmptyStack));
        let mut values = furnace();
        values.values.push(("cook".into(), 1));
        assert_eq!(values.validate(), Err(BlockEntityError::DuplicateValue));
        let mut long = furnace();
        long.kind = "x".repeat(MAX_ENTITY_NAME_LEN + 1).into();
        assert!(long.validate().is_err());
    }
}
