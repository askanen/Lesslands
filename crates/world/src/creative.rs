use crate::block_states::PropertyValue;
use crate::nbt::{self, Encoding, TAG_COMPOUND, Tag};
use crate::vanilla::{MAX_NAME_LEN, VanillaError};

pub const CREATIVE_ITEMS: &[u8] = include_bytes!("../../../data/creative_items.nbt");

pub const MAX_GROUPS: usize = 1024;
pub const MAX_ENTRIES: usize = 8192;
pub const MAX_BLOCK_PROPERTIES: usize = 32;

const FILE: &str = "creative_items.nbt";

pub type Properties = Vec<(Box<str>, PropertyValue)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreativeEntry {
    pub name: Box<str>,
    pub meta: i16,
    pub block: Option<Properties>,
    pub has_nbt: bool,
    pub group: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreativeGroupDef {
    pub category: u8,
    pub name: Box<str>,
    pub icon: Option<CreativeEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CreativeData {
    pub groups: Vec<CreativeGroupDef>,
    pub items: Vec<CreativeEntry>,
}

impl CreativeData {
    pub fn vanilla() -> Result<Self, VanillaError> {
        parse(CREATIVE_ITEMS)
    }
}

fn list<'a>(tag: &'a Tag, key: &'static str, max: usize) -> Result<&'a [Tag], VanillaError> {
    match tag.get(key) {
        Some(Tag::List(t, items)) if items.is_empty() || *t == TAG_COMPOUND => {
            if items.len() > max {
                return Err(VanillaError::TooMany(FILE));
            }
            Ok(items)
        }
        _ => Err(VanillaError::Field(FILE, key)),
    }
}

fn text(tag: &Tag, key: &'static str, allow_empty: bool) -> Result<Box<str>, VanillaError> {
    match tag.get(key) {
        Some(Tag::String(v)) if v.len() <= MAX_NAME_LEN && (allow_empty || !v.is_empty()) => {
            Ok(v.clone())
        }
        Some(Tag::String(_)) => Err(VanillaError::OutOfRange(FILE, key)),
        _ => Err(VanillaError::Field(FILE, key)),
    }
}

fn properties(tag: &Tag) -> Result<Option<Properties>, VanillaError> {
    let Some(block) = tag.get("block_properties") else {
        return Ok(None);
    };
    let entries = block
        .entries()
        .ok_or(VanillaError::Field(FILE, "block_properties"))?;
    if entries.len() > MAX_BLOCK_PROPERTIES {
        return Err(VanillaError::TooMany(FILE));
    }
    entries
        .iter()
        .map(|(k, v)| {
            let value = match v {
                Tag::Byte(b) => PropertyValue::Byte(*b),
                Tag::Short(s) => PropertyValue::Short(*s),
                Tag::Int(i) => PropertyValue::Int(*i),
                Tag::String(s) if s.len() <= MAX_NAME_LEN => PropertyValue::String(s.clone()),
                _ => return Err(VanillaError::Field(FILE, "block_properties")),
            };
            Ok((k.clone(), value))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn entry(tag: &Tag, groups: usize) -> Result<CreativeEntry, VanillaError> {
    let meta = match tag.get("meta") {
        None => 0,
        Some(Tag::Short(m)) => *m,
        Some(_) => return Err(VanillaError::Field(FILE, "meta")),
    };
    let group = match tag.get("group_index") {
        None => 0,
        Some(Tag::Int(g)) => {
            u32::try_from(*g).map_err(|_| VanillaError::OutOfRange(FILE, "group_index"))?
        }
        Some(_) => return Err(VanillaError::Field(FILE, "group_index")),
    };
    if usize::try_from(group).map_or(true, |g| g >= groups) {
        return Err(VanillaError::OutOfRange(FILE, "group_index"));
    }
    Ok(CreativeEntry {
        name: text(tag, "name", false)?,
        meta,
        block: properties(tag)?,
        has_nbt: tag.get("nbt").is_some(),
        group,
    })
}

pub fn parse(data: &[u8]) -> Result<CreativeData, VanillaError> {
    let (_, root) =
        nbt::read(data, Encoding::NetworkLittleEndian).map_err(|e| VanillaError::Nbt(FILE, e))?;
    let raw_groups = list(&root, "groups", MAX_GROUPS)?;
    let mut groups = Vec::with_capacity(raw_groups.len());
    for g in raw_groups {
        let category = match g.get("category") {
            Some(Tag::Int(c)) => {
                u8::try_from(*c).map_err(|_| VanillaError::OutOfRange(FILE, "category"))?
            }
            _ => return Err(VanillaError::Field(FILE, "category")),
        };
        let icon_tag = g.get("icon").ok_or(VanillaError::Field(FILE, "icon"))?;
        let icon = match text(icon_tag, "name", true)? {
            name if name.is_empty() => None,
            _ => Some(entry(icon_tag, usize::MAX)?),
        };
        groups.push(CreativeGroupDef {
            category,
            name: text(g, "name", true)?,
            icon,
        });
    }
    let items = list(&root, "items", MAX_ENTRIES)?
        .iter()
        .map(|t| entry(t, groups.len()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CreativeData { groups, items })
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn vanilla_creative_items_parse() -> TestResult {
        let data = CreativeData::vanilla()?;
        assert_eq!(data.groups.len(), 124);
        assert_eq!(data.items.len(), 2015);
        let first = data.items.first().ok_or("no items")?;
        assert_eq!(&*first.name, "minecraft:oak_planks");
        assert_eq!(first.block.as_deref(), Some(&[][..]));
        assert_eq!(data.items.iter().filter(|i| i.meta != 0).count(), 258);
        assert_eq!(data.items.iter().filter(|i| i.has_nbt).count(), 175);
        assert!(
            data.groups
                .iter()
                .any(|g| g.name.is_empty() && g.icon.is_none())
        );
        assert_eq!(
            data.groups.first().map(|g| (g.category, &*g.name)),
            Some((1, "itemGroup.name.planks"))
        );
        Ok(())
    }

    #[test]
    fn hostile_creative_data_is_refused() {
        let write = |root: Tag| nbt::write("", &root, Encoding::NetworkLittleEndian);
        let group = Tag::Compound(vec![
            ("category".into(), Tag::Int(1)),
            ("name".into(), Tag::String("".into())),
            (
                "icon".into(),
                Tag::Compound(vec![("name".into(), Tag::String("".into()))]),
            ),
        ]);
        let item = |group: i32| {
            Tag::Compound(vec![
                ("name".into(), Tag::String("minecraft:dirt".into())),
                ("group_index".into(), Tag::Int(group)),
            ])
        };
        let doc = |items: Vec<Tag>| {
            Tag::Compound(vec![
                (
                    "groups".into(),
                    Tag::List(TAG_COMPOUND, vec![group.clone()]),
                ),
                ("items".into(), Tag::List(TAG_COMPOUND, items)),
            ])
        };
        let ok = write(doc(vec![item(0)])).map(|b| parse(&b));
        assert!(matches!(ok, Ok(Ok(ref d)) if d.items.len() == 1));
        for bad in [doc(vec![item(1)]), doc(vec![item(-1)])] {
            let parsed = write(bad).map(|b| parse(&b));
            assert!(matches!(parsed, Ok(Err(VanillaError::OutOfRange(..)))));
        }
        assert!(parse(&[]).is_err());
        assert!(parse(&[10, 0, 0]).is_err());
    }
}
