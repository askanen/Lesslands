use std::collections::HashMap;
use std::fmt;

use lesslands_proto::packets::common::Uuid;
use lesslands_proto::packets::crafting::{
    ANY_METADATA, CraftingData, RecipeDescriptor, RecipeInput, ShapedRecipe, ShapelessRecipe,
};
use lesslands_proto::packets::item::ItemStack;
use lesslands_world::nbt::{self, Encoding, NbtError, Tag};
use lesslands_world::{BlockIdMode, BlockStates, ItemId, ItemTable, Stack};

use crate::furnace::Smelter;
use crate::items::user_data;

pub const CRAFTING_DATA: &[u8] = include_bytes!("../../../data/crafting_data.nbt");
pub const ITEM_TAGS: &[u8] = include_bytes!("../../../data/item_tags.json");

pub const MAX_RECIPES: usize = 8192;
pub const MAX_TAGS: usize = 1024;
pub const MAX_TAG_ITEMS: usize = 4096;
pub const MAX_NAME_LEN: usize = 256;
pub const MAX_GRID_SIDE: usize = 3;
pub const MAX_OUTPUTS: usize = 4;
pub const CRAFTING_TABLE: &str = "crafting_table";

const ANY: i64 = 32_767;
const AIR: &str = "minecraft:air";
const MAX_INGREDIENTS: usize = MAX_GRID_SIDE * MAX_GRID_SIDE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeError {
    Nbt(NbtError),
    Tags(&'static str),
    Shape(&'static str),
    TooMany(&'static str),
}

impl fmt::Display for RecipeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nbt(e) => write!(f, "recipe data: {e}"),
            Self::Tags(what) => write!(f, "item tags: {what}"),
            Self::Shape(what) => write!(f, "recipe data: {what}"),
            Self::TooMany(what) => write!(f, "recipe data: too many {what}"),
        }
    }
}

impl std::error::Error for RecipeError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ingredient {
    Item(ItemId),
    Tag(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    Shaped {
        width: u8,
        height: u8,
        cells: Vec<Option<Ingredient>>,
    },
    Shapeless(Vec<Ingredient>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    pub network_id: u32,
    pub shape: Shape,
    pub outputs: Vec<Stack>,
    pub priority: i32,
}

impl Recipe {
    pub fn ingredients(&self) -> Vec<Ingredient> {
        match &self.shape {
            Shape::Shaped { cells, .. } => cells.iter().flatten().copied().collect(),
            Shape::Shapeless(list) => list.clone(),
        }
    }

    pub fn needs_table(&self) -> bool {
        match &self.shape {
            Shape::Shaped { width, height, .. } => *width > 2 || *height > 2,
            Shape::Shapeless(list) => list.len() > 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Skipped {
    pub unknown_items: usize,
    pub variants: usize,
    pub other_stations: usize,
}

#[derive(Debug, Default)]
pub struct Recipes {
    crafting: Vec<Recipe>,
    tags: Vec<(Box<str>, Vec<ItemId>)>,
    smelting: HashMap<(Smelter, ItemId), Stack>,
    skipped: Skipped,
}

fn int(tag: Option<&Tag>) -> Option<i64> {
    match tag? {
        Tag::Byte(v) => Some(i64::from(*v)),
        Tag::Short(v) => Some(i64::from(*v)),
        Tag::Int(v) => Some(i64::from(*v)),
        Tag::Long(v) => Some(*v),
        _ => None,
    }
}

fn string(tag: Option<&Tag>) -> Option<&str> {
    match tag? {
        Tag::String(s) => Some(s),
        _ => None,
    }
}

fn list(tag: Option<&Tag>) -> &[Tag] {
    tag.and_then(Tag::elements).unwrap_or_default()
}

type Crafted = (Shape, Vec<Stack>, i64);
type Listed = (Vec<Ingredient>, Vec<Stack>, i64);

enum Parsed<T> {
    Ok(T),
    Unknown,
    Variant,
}

struct Json<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Json<'a> {
    fn skip(&mut self) {
        while self
            .data
            .get(self.at)
            .is_some_and(|b| b.is_ascii_whitespace())
        {
            self.at += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip();
        self.data.get(self.at).copied()
    }

    fn eat(&mut self, byte: u8) -> Result<(), RecipeError> {
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(RecipeError::Tags("unexpected character"))
        }
    }

    fn string(&mut self) -> Result<&'a str, RecipeError> {
        self.eat(b'"')?;
        let start = self.at;
        loop {
            match self.data.get(self.at) {
                Some(b'"') => break,
                Some(b'\\') | None => return Err(RecipeError::Tags("unsupported string")),
                Some(_) => self.at += 1,
            }
            if self.at - start > MAX_NAME_LEN {
                return Err(RecipeError::Tags("string too long"));
            }
        }
        let bytes = self.data.get(start..self.at).unwrap_or_default();
        self.at += 1;
        std::str::from_utf8(bytes).map_err(|_| RecipeError::Tags("invalid utf-8"))
    }
}

pub fn parse_tags(data: &[u8]) -> Result<Vec<(&str, Vec<&str>)>, RecipeError> {
    let mut j = Json { data, at: 0 };
    let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
    j.eat(b'{')?;
    if j.peek() == Some(b'}') {
        j.at += 1;
    } else {
        loop {
            let name = j.string()?;
            j.eat(b':')?;
            j.eat(b'[')?;
            let mut items = Vec::new();
            if j.peek() == Some(b']') {
                j.at += 1;
            } else {
                loop {
                    if items.len() >= MAX_TAG_ITEMS {
                        return Err(RecipeError::TooMany("tag items"));
                    }
                    items.push(j.string()?);
                    match j.peek() {
                        Some(b',') => j.at += 1,
                        Some(b']') => {
                            j.at += 1;
                            break;
                        }
                        _ => return Err(RecipeError::Tags("unexpected character")),
                    }
                }
            }
            if out.len() >= MAX_TAGS {
                return Err(RecipeError::TooMany("tags"));
            }
            if out.iter().any(|(n, _)| *n == name) {
                return Err(RecipeError::Tags("duplicate tag"));
            }
            out.push((name, items));
            match j.peek() {
                Some(b',') => j.at += 1,
                Some(b'}') => {
                    j.at += 1;
                    break;
                }
                _ => return Err(RecipeError::Tags("unexpected character")),
            }
        }
    }
    if j.peek().is_some() {
        return Err(RecipeError::Tags("trailing data"));
    }
    Ok(out)
}

fn uuid_for(network_id: u32) -> Uuid {
    let mut x = u64::from(network_id) ^ 0x4c65_7373_6c61_6e64;
    let mut next = || {
        x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let raw = (u128::from(next()) << 64) | u128::from(next());
    let versioned = (raw & !(0xF << 76) & !(0x3 << 62)) | (0x4 << 76) | (0x2 << 62);
    Uuid(versioned)
}

fn uuid_string(uuid: Uuid) -> String {
    let h = format!("{:032x}", uuid.0);
    format!(
        "{}-{}-{}-{}-{}",
        h.get(0..8).unwrap_or_default(),
        h.get(8..12).unwrap_or_default(),
        h.get(12..16).unwrap_or_default(),
        h.get(16..20).unwrap_or_default(),
        h.get(20..32).unwrap_or_default()
    )
}

impl Recipes {
    pub fn vanilla(items: &ItemTable) -> Result<Self, RecipeError> {
        Self::parse(CRAFTING_DATA, ITEM_TAGS, items)
    }

    pub fn parse(data: &[u8], tags: &[u8], items: &ItemTable) -> Result<Self, RecipeError> {
        let mut out = Self::default();
        for (name, members) in parse_tags(tags)? {
            let mut ids: Vec<ItemId> = members.iter().filter_map(|m| items.by_name(m)).collect();
            ids.sort_unstable();
            ids.dedup();
            out.tags.push((name.into(), ids));
        }
        let (_, root) = nbt::read(data, Encoding::NetworkLittleEndian).map_err(RecipeError::Nbt)?;
        for entry in list(root.get("shaped")) {
            if string(entry.get("block")) != Some(CRAFTING_TABLE) {
                out.skipped.other_stations += 1;
                continue;
            }
            match out.shaped(entry, items)? {
                Parsed::Ok((shape, outputs, priority)) => out.push(shape, outputs, priority)?,
                Parsed::Unknown => out.skipped.unknown_items += 1,
                Parsed::Variant => out.skipped.variants += 1,
            }
        }
        for entry in list(root.get("shapeless")) {
            let station = string(entry.get("block")).unwrap_or_default();
            let smelter = match station {
                CRAFTING_TABLE => None,
                "furnace" => Some(Smelter::Furnace),
                "blast_furnace" => Some(Smelter::BlastFurnace),
                "smoker" => Some(Smelter::Smoker),
                _ => {
                    out.skipped.other_stations += 1;
                    continue;
                }
            };
            let parsed = out.shapeless(entry, items)?;
            match (parsed, smelter) {
                (Parsed::Ok((inputs, outputs, priority)), None) => {
                    out.push(Shape::Shapeless(inputs), outputs, priority)?;
                }
                (Parsed::Ok((inputs, outputs, _)), Some(kind)) => {
                    out.smelt(kind, &inputs, &outputs);
                }
                (Parsed::Unknown, _) => out.skipped.unknown_items += 1,
                (Parsed::Variant, _) => out.skipped.variants += 1,
            }
        }
        Ok(out)
    }

    fn push(
        &mut self,
        shape: Shape,
        outputs: Vec<Stack>,
        priority: i64,
    ) -> Result<(), RecipeError> {
        if self.crafting.len() >= MAX_RECIPES {
            return Err(RecipeError::TooMany("recipes"));
        }
        let network_id =
            u32::try_from(self.crafting.len() + 1).map_err(|_| RecipeError::TooMany("recipes"))?;
        self.crafting.push(Recipe {
            network_id,
            shape,
            outputs,
            priority: i32::try_from(priority).unwrap_or(0),
        });
        Ok(())
    }

    fn smelt(&mut self, kind: Smelter, inputs: &[Ingredient], outputs: &[Stack]) {
        let ([input], [output]) = (inputs, outputs) else {
            return;
        };
        let members: Vec<ItemId> = match input {
            Ingredient::Item(id) => vec![*id],
            Ingredient::Tag(t) => self
                .tags
                .get(usize::from(*t))
                .map(|(_, ids)| ids.clone())
                .unwrap_or_default(),
        };
        for id in members {
            self.smelting.entry((kind, id)).or_insert(*output);
        }
    }

    fn tag_index(&self, name: &str) -> Option<u16> {
        self.tags
            .iter()
            .position(|(n, _)| &**n == name)
            .and_then(|i| u16::try_from(i).ok())
    }

    fn ingredient(&self, entry: &Tag, items: &ItemTable) -> Parsed<Option<Ingredient>> {
        if int(entry.get("count")) == Some(0) {
            return Parsed::Ok(None);
        }
        if int(entry.get("count")) != Some(1) {
            return Parsed::Variant;
        }
        if let Some(tag) = string(entry.get("tag")) {
            return match self.tag_index(tag) {
                Some(i) => Parsed::Ok(Some(Ingredient::Tag(i))),
                None => Parsed::Unknown,
            };
        }
        let Some(raw) = string(entry.get("name")) else {
            return Parsed::Unknown;
        };
        let (name, meta) = match raw.rsplit_once(':') {
            Some((name, meta)) if name.contains(':') => match meta.parse::<i64>() {
                Ok(meta) => (name, Some(meta)),
                Err(_) => return Parsed::Variant,
            },
            _ => (raw, int(entry.get("meta"))),
        };
        if name == AIR {
            return Parsed::Ok(None);
        }
        if !matches!(meta, None | Some(0) | Some(ANY)) {
            return Parsed::Variant;
        }
        match items.by_name(name) {
            Some(id) => Parsed::Ok(Some(Ingredient::Item(id))),
            None => Parsed::Unknown,
        }
    }

    fn outputs(entry: &Tag, items: &ItemTable) -> Result<Parsed<Vec<Stack>>, RecipeError> {
        let list = list(entry.get("output"));
        if list.is_empty() || list.len() > MAX_OUTPUTS {
            return Err(RecipeError::Shape("output count"));
        }
        let mut out = Vec::with_capacity(list.len());
        for o in list {
            if !matches!(int(o.get("meta")), None | Some(0)) || o.get("data").is_some() {
                return Ok(Parsed::Variant);
            }
            let Some(id) = string(o.get("name")).and_then(|n| items.by_name(n)) else {
                return Ok(Parsed::Unknown);
            };
            let Some(count) = int(o.get("count"))
                .and_then(|c| u8::try_from(c).ok())
                .filter(|c| (1..=items.max_stack(id)).contains(c))
            else {
                return Ok(Parsed::Variant);
            };
            out.push(Stack::new(id, count));
        }
        Ok(Parsed::Ok(out))
    }

    fn shaped(&self, entry: &Tag, items: &ItemTable) -> Result<Parsed<Crafted>, RecipeError> {
        let side = |key| {
            int(entry.get(key))
                .and_then(|v| u8::try_from(v).ok())
                .filter(|v| (1..=MAX_GRID_SIDE as u8).contains(v))
                .ok_or(RecipeError::Shape("shape size"))
        };
        let (width, height) = (side("width")?, side("height")?);
        let inputs = list(entry.get("input"));
        if inputs.len() != usize::from(width) * usize::from(height) {
            return Err(RecipeError::Shape("shape does not match its inputs"));
        }
        let mut cells = Vec::with_capacity(inputs.len());
        for i in inputs {
            match self.ingredient(i, items) {
                Parsed::Ok(cell) => cells.push(cell),
                Parsed::Unknown => return Ok(Parsed::Unknown),
                Parsed::Variant => return Ok(Parsed::Variant),
            }
        }
        if cells.iter().all(Option::is_none) {
            return Err(RecipeError::Shape("empty recipe"));
        }
        let outputs = match Self::outputs(entry, items)? {
            Parsed::Ok(o) => o,
            Parsed::Unknown => return Ok(Parsed::Unknown),
            Parsed::Variant => return Ok(Parsed::Variant),
        };
        let priority = int(entry.get("priority")).unwrap_or(0);
        Ok(Parsed::Ok((
            Shape::Shaped {
                width,
                height,
                cells,
            },
            outputs,
            priority,
        )))
    }

    fn shapeless(&self, entry: &Tag, items: &ItemTable) -> Result<Parsed<Listed>, RecipeError> {
        let inputs = list(entry.get("input"));
        if inputs.is_empty() || inputs.len() > MAX_INGREDIENTS {
            return Err(RecipeError::Shape("shapeless input count"));
        }
        let mut list = Vec::with_capacity(inputs.len());
        for i in inputs {
            match self.ingredient(i, items) {
                Parsed::Ok(Some(ing)) => list.push(ing),
                Parsed::Ok(None) => {}
                Parsed::Unknown => return Ok(Parsed::Unknown),
                Parsed::Variant => return Ok(Parsed::Variant),
            }
        }
        if list.is_empty() {
            return Err(RecipeError::Shape("empty recipe"));
        }
        let outputs = match Self::outputs(entry, items)? {
            Parsed::Ok(o) => o,
            Parsed::Unknown => return Ok(Parsed::Unknown),
            Parsed::Variant => return Ok(Parsed::Variant),
        };
        let priority = int(entry.get("priority")).unwrap_or(0);
        Ok(Parsed::Ok((list, outputs, priority)))
    }

    pub fn len(&self) -> usize {
        self.crafting.len()
    }

    pub fn is_empty(&self) -> bool {
        self.crafting.is_empty()
    }

    pub fn smelting_len(&self) -> usize {
        self.smelting.len()
    }

    pub fn skipped(&self) -> Skipped {
        self.skipped
    }

    pub fn iter(&self) -> impl Iterator<Item = &Recipe> {
        self.crafting.iter()
    }

    pub fn get(&self, network_id: u32) -> Option<&Recipe> {
        let index = usize::try_from(network_id).ok()?.checked_sub(1)?;
        self.crafting.get(index)
    }

    pub fn smelt_result(&self, kind: Smelter, input: ItemId) -> Option<Stack> {
        self.smelting.get(&(kind, input)).copied()
    }

    pub fn tag(&self, name: &str) -> Option<&[ItemId]> {
        let i = self.tag_index(name)?;
        self.tags.get(usize::from(i)).map(|(_, ids)| ids.as_slice())
    }

    pub fn example(&self, ingredient: Ingredient) -> Option<ItemId> {
        match ingredient {
            Ingredient::Item(id) => Some(id),
            Ingredient::Tag(t) => self
                .tags
                .get(usize::from(t))
                .and_then(|(_, ids)| ids.first().copied()),
        }
    }

    pub fn matches(&self, ingredient: Ingredient, item: ItemId) -> bool {
        match ingredient {
            Ingredient::Item(id) => id == item,
            Ingredient::Tag(t) => self
                .tags
                .get(usize::from(t))
                .is_some_and(|(_, ids)| ids.binary_search(&item).is_ok()),
        }
    }

    pub fn match_grid(
        &self,
        recipe: &Recipe,
        grid: &[Option<ItemId>],
        side: usize,
    ) -> Option<Vec<usize>> {
        if side == 0 || grid.len() != side * side {
            return None;
        }
        let used: Vec<usize> = (0..grid.len())
            .filter(|i| grid.get(*i).copied().flatten().is_some())
            .collect();
        match &recipe.shape {
            Shape::Shaped { width, cells, .. } => {
                let w = usize::from(*width);
                let filled: Vec<usize> = (0..cells.len())
                    .filter(|i| cells.get(*i).copied().flatten().is_some())
                    .collect();
                if used.is_empty() || w == 0 {
                    return None;
                }
                let (top, bottom) = (
                    filled.iter().map(|i| i / w).min()?,
                    filled.iter().map(|i| i / w).max()?,
                );
                let (left, right) = (
                    filled.iter().map(|i| i % w).min()?,
                    filled.iter().map(|i| i % w).max()?,
                );
                let (tw, th) = (right - left + 1, bottom - top + 1);
                if tw > side || th > side {
                    return None;
                }
                let fits = |ox: usize, oy: usize, mirror: bool| {
                    (0..side).all(|r| {
                        (0..side).all(|c| {
                            let inside = (oy..oy + th).contains(&r) && (ox..ox + tw).contains(&c);
                            let want = if inside {
                                let pc = c - ox;
                                let pc = if mirror { tw - 1 - pc } else { pc };
                                cells.get((top + r - oy) * w + left + pc).copied().flatten()
                            } else {
                                None
                            };
                            let have = grid.get(r * side + c).copied().flatten();
                            match (want, have) {
                                (None, None) => true,
                                (Some(ing), Some(item)) => self.matches(ing, item),
                                _ => false,
                            }
                        })
                    })
                };
                let found = (0..=side - th)
                    .any(|oy| (0..=side - tw).any(|ox| fits(ox, oy, false) || fits(ox, oy, true)));
                found.then_some(used)
            }
            Shape::Shapeless(list) => {
                if list.len() != used.len() {
                    return None;
                }
                let items: Vec<ItemId> = used
                    .iter()
                    .filter_map(|i| grid.get(*i).copied().flatten())
                    .collect();
                self.assign(list, &items).then_some(used)
            }
        }
    }

    fn assign(&self, ingredients: &[Ingredient], items: &[ItemId]) -> bool {
        if ingredients.len() != items.len() {
            return false;
        }
        let mut owner: Vec<Option<usize>> = vec![None; ingredients.len()];
        for item in 0..items.len() {
            let mut seen = vec![false; ingredients.len()];
            if !self.augment(item, ingredients, items, &mut owner, &mut seen) {
                return false;
            }
        }
        true
    }

    fn augment(
        &self,
        item: usize,
        ingredients: &[Ingredient],
        items: &[ItemId],
        owner: &mut [Option<usize>],
        seen: &mut [bool],
    ) -> bool {
        let Some(&id) = items.get(item) else {
            return false;
        };
        for (slot, ing) in ingredients.iter().enumerate() {
            if !self.matches(*ing, id) || seen.get(slot).copied().unwrap_or(true) {
                continue;
            }
            if let Some(s) = seen.get_mut(slot) {
                *s = true;
            }
            let current = owner.get(slot).copied().flatten();
            let free = match current {
                None => true,
                Some(other) => self.augment(other, ingredients, items, owner, seen),
            };
            if free {
                if let Some(o) = owner.get_mut(slot) {
                    *o = Some(item);
                }
                return true;
            }
        }
        false
    }

    fn descriptor(&self, items: &ItemTable, ingredient: Option<Ingredient>) -> RecipeInput {
        let descriptor = match ingredient {
            None => {
                return RecipeInput {
                    descriptor: RecipeDescriptor::Invalid,
                    count: 0,
                };
            }
            Some(Ingredient::Item(id)) => RecipeDescriptor::Default {
                name: items
                    .get(id)
                    .map(|d| d.name.to_string())
                    .unwrap_or_default(),
                metadata: ANY_METADATA,
            },
            Some(Ingredient::Tag(t)) => RecipeDescriptor::ItemTag {
                tag: self
                    .tags
                    .get(usize::from(t))
                    .map(|(n, _)| n.to_string())
                    .unwrap_or_default(),
            },
        };
        RecipeInput {
            descriptor,
            count: 1,
        }
    }

    fn wire_output(
        items: &ItemTable,
        states: &BlockStates,
        mode: BlockIdMode,
        stack: &Stack,
    ) -> ItemStack {
        let def = items.get(stack.item);
        ItemStack {
            network_id: def.map_or(0, |d| i32::from(d.network_id)),
            count: u16::from(stack.count),
            metadata: 0,
            block_runtime_id: def
                .and_then(|d| d.block)
                .and_then(|b| states.network_id(b, mode))
                .and_then(|id| i32::try_from(id).ok())
                .unwrap_or(0),
            user_data: user_data(items, stack),
        }
    }

    pub fn packet(
        &self,
        items: &ItemTable,
        states: &BlockStates,
        mode: BlockIdMode,
    ) -> CraftingData {
        let mut data = CraftingData {
            clear_recipes: true,
            ..CraftingData::default()
        };
        for recipe in &self.crafting {
            let uuid = uuid_for(recipe.network_id);
            let output = recipe
                .outputs
                .iter()
                .map(|s| Self::wire_output(items, states, mode, s))
                .collect();
            match &recipe.shape {
                Shape::Shaped {
                    width,
                    height,
                    cells,
                } => data.shaped.push(ShapedRecipe {
                    recipe_id: uuid_string(uuid),
                    width: i32::from(*width),
                    height: i32::from(*height),
                    input: cells.iter().map(|c| self.descriptor(items, *c)).collect(),
                    output,
                    uuid,
                    block: CRAFTING_TABLE.into(),
                    priority: recipe.priority,
                    assume_symmetry: true,
                    unlock: None,
                    network_id: recipe.network_id,
                }),
                Shape::Shapeless(list) => data.shapeless.push(ShapelessRecipe {
                    recipe_id: uuid_string(uuid),
                    input: list
                        .iter()
                        .map(|c| self.descriptor(items, Some(*c)))
                        .collect(),
                    output,
                    uuid,
                    block: CRAFTING_TABLE.into(),
                    priority: recipe.priority,
                    unlock: None,
                    network_id: recipe.network_id,
                }),
            }
        }
        data
    }
}

#[cfg(test)]
pub(crate) mod testkit {
    use super::*;
    use lesslands_world::Vanilla;
    use std::sync::LazyLock;

    pub static WORLD: LazyLock<Option<(ItemTable, BlockStates)>> = LazyLock::new(|| {
        let states = BlockStates::vanilla().ok()?;
        let table = ItemTable::new(&Vanilla::load().ok()?.items, &states).ok()?;
        Some((table, states))
    });

    pub static RECIPES: LazyLock<Option<Recipes>> =
        LazyLock::new(|| Recipes::vanilla(&WORLD.as_ref()?.0).ok());

    pub fn table() -> &'static ItemTable {
        &WORLD.as_ref().unwrap_or_else(|| unreachable!()).0
    }

    pub fn states() -> &'static BlockStates {
        &WORLD.as_ref().unwrap_or_else(|| unreachable!()).1
    }

    pub fn recipes() -> &'static Recipes {
        RECIPES.as_ref().unwrap_or_else(|| unreachable!())
    }

    pub fn id(name: &str) -> ItemId {
        table()
            .by_name(&format!("minecraft:{name}"))
            .unwrap_or_else(|| unreachable!("{name}"))
    }

    pub fn find(output: &str, count: u8) -> &'static Recipe {
        let want = id(output);
        recipes()
            .iter()
            .find(|r| {
                r.outputs
                    .first()
                    .is_some_and(|o| o.item == want && o.count == count)
            })
            .unwrap_or_else(|| unreachable!("{output}"))
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::*;
    use super::*;
    use crate::furnace::Smelter;
    use lesslands_proto::Writer;
    use lesslands_proto::packet::{Packet, decode_body};

    fn grid(names: &[Option<&str>]) -> Vec<Option<ItemId>> {
        names.iter().map(|n| n.map(id)).collect()
    }

    #[test]
    fn the_vanilla_book_loads_with_the_survival_basics() {
        let r = recipes();
        assert!(
            r.len() > 2200,
            "{} recipes, skipped {:?}",
            r.len(),
            r.skipped()
        );
        for (output, count) in [
            ("oak_planks", 4),
            ("cherry_planks", 4),
            ("crimson_planks", 4),
            ("stick", 4),
            ("crafting_table", 1),
            ("wooden_pickaxe", 1),
            ("stone_pickaxe", 1),
            ("iron_pickaxe", 1),
            ("golden_sword", 1),
            ("diamond_axe", 1),
            ("furnace", 1),
            ("chest", 1),
            ("torch", 4),
            ("ladder", 3),
            ("wooden_door", 3),
            ("oak_slab", 6),
            ("cobblestone_slab", 6),
            ("oak_stairs", 4),
            ("stone_stairs", 4),
            ("bread", 1),
        ] {
            find(output, count);
        }
        for (input, output) in [
            ("raw_iron", "iron_ingot"),
            ("iron_ore", "iron_ingot"),
            ("raw_gold", "gold_ingot"),
            ("raw_copper", "copper_ingot"),
            ("sand", "glass"),
            ("oak_log", "charcoal"),
            ("beef", "cooked_beef"),
            ("chicken", "cooked_chicken"),
            ("cobblestone", "stone"),
        ] {
            assert_eq!(
                r.smelt_result(Smelter::Furnace, id(input)).map(|s| s.item),
                Some(id(output)),
                "{input}"
            );
        }
        assert_eq!(
            r.smelt_result(Smelter::BlastFurnace, id("raw_iron"))
                .map(|s| s.item),
            Some(id("iron_ingot"))
        );
        assert!(r.smelt_result(Smelter::BlastFurnace, id("beef")).is_none());
        assert_eq!(
            r.smelt_result(Smelter::Smoker, id("porkchop"))
                .map(|s| s.item),
            Some(id("cooked_porkchop"))
        );
        assert!(r.smelt_result(Smelter::Smoker, id("raw_iron")).is_none());
        assert!(r.get(0).is_none());
        assert!(r.get(u32::MAX).is_none());
        assert_eq!(r.get(1).map(|x| x.network_id), Some(1));
    }

    #[test]
    fn planks_come_from_every_log() {
        let r = recipes();
        for wood in [
            "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry",
            "pale_oak",
        ] {
            let log = id(&format!("{wood}_log"));
            let planks = id(&format!("{wood}_planks"));
            let found = r.iter().any(|x| {
                x.outputs
                    .first()
                    .is_some_and(|o| o.item == planks && o.count == 4)
                    && r.match_grid(x, &[Some(log), None, None, None], 2).is_some()
            });
            assert!(found, "{wood}");
        }
    }

    #[test]
    fn shaped_recipes_match_anywhere_and_mirrored() {
        let r = recipes();
        let pick = find("wooden_pickaxe", 1);
        let full = grid(&[
            Some("oak_planks"),
            Some("birch_planks"),
            Some("oak_planks"),
            None,
            Some("stick"),
            None,
            None,
            Some("stick"),
            None,
        ]);
        assert_eq!(r.match_grid(pick, &full, 3).map(|u| u.len()), Some(5));
        assert!(r.match_grid(pick, &full, 2).is_none());
        let stick = find("stick", 4);
        let low = grid(&[
            None,
            None,
            None,
            None,
            None,
            Some("oak_planks"),
            None,
            None,
            Some("oak_planks"),
        ]);
        assert_eq!(r.match_grid(stick, &low, 3), Some(vec![5, 8]));
        let wrong = grid(&[
            None,
            None,
            None,
            None,
            None,
            Some("oak_planks"),
            None,
            None,
            Some("stick"),
        ]);
        assert!(r.match_grid(stick, &wrong, 3).is_none());
        let hoe = find("wooden_hoe", 1);
        let left = grid(&[
            Some("oak_planks"),
            Some("oak_planks"),
            None,
            None,
            Some("stick"),
            None,
            None,
            Some("stick"),
            None,
        ]);
        let right = grid(&[
            Some("oak_planks"),
            Some("oak_planks"),
            None,
            Some("stick"),
            None,
            None,
            Some("stick"),
            None,
            None,
        ]);
        assert!(r.match_grid(hoe, &left, 3).is_some());
        assert!(r.match_grid(hoe, &right, 3).is_some());
        let crimson = grid(&[
            Some("crimson_planks"),
            Some("crimson_planks"),
            None,
            None,
            Some("stick"),
            None,
            None,
            Some("stick"),
            None,
        ]);
        let wide: Vec<&Recipe> = r
            .iter()
            .filter(|x| {
                matches!(&x.shape, Shape::Shaped { width: 3, cells, .. }
                    if x.outputs.first().map(|o| o.item) == Some(id("wooden_hoe"))
                        && cells.contains(&Some(Ingredient::Item(id("crimson_planks")))))
            })
            .collect();
        assert!(!wide.is_empty());
        for recipe in wide {
            assert!(r.match_grid(recipe, &crimson, 3).is_some());
            let shifted: Vec<Option<ItemId>> = [None]
                .into_iter()
                .chain(crimson.iter().take(8).copied())
                .collect();
            assert!(r.match_grid(recipe, &shifted, 3).is_some());
        }
        let table = find("crafting_table", 1);
        assert!(!table.needs_table());
        assert!(pick.needs_table());
        let extra = grid(&[
            Some("oak_planks"),
            Some("oak_planks"),
            Some("oak_planks"),
            Some("oak_planks"),
        ]);
        assert!(r.match_grid(table, &extra, 2).is_some());
        let missing = grid(&[
            Some("oak_planks"),
            Some("oak_planks"),
            Some("oak_planks"),
            None,
        ]);
        assert!(r.match_grid(table, &missing, 2).is_none());
        assert!(r.match_grid(table, &extra, 3).is_none());
    }

    #[test]
    fn shapeless_recipes_assign_tags_and_items() {
        let r = recipes();
        let shapeless: Vec<&Recipe> = r
            .iter()
            .filter(|x| matches!(&x.shape, Shape::Shapeless(l) if l.len() >= 2))
            .collect();
        assert!(!shapeless.is_empty());
        for recipe in shapeless.iter().take(200) {
            let Shape::Shapeless(list) = &recipe.shape else {
                continue;
            };
            let mut cells: Vec<Option<ItemId>> = list
                .iter()
                .map(|ing| match ing {
                    Ingredient::Item(id) => Some(*id),
                    Ingredient::Tag(t) => r
                        .tags
                        .get(usize::from(*t))
                        .and_then(|(_, ids)| ids.first().copied()),
                })
                .collect();
            if cells.iter().any(Option::is_none) {
                continue;
            }
            cells.reverse();
            cells.resize(9, None);
            assert!(
                r.match_grid(recipe, &cells, 3).is_some(),
                "{:?}",
                recipe.outputs
            );
            let first = cells.iter().position(Option::is_some).unwrap_or(0);
            cells[first] = None;
            assert!(r.match_grid(recipe, &cells, 3).is_none());
        }
    }

    #[test]
    fn the_packet_carries_every_recipe_and_decodes() {
        let r = recipes();
        let data = r.packet(table(), states(), BlockIdMode::Hashes);
        assert_eq!(data.shaped.len() + data.shapeless.len(), r.len());
        let mut w = Writer::new();
        assert!(data.encode(&mut w).is_ok());
        let bytes = w.into_inner();
        assert!(bytes.len() < 1024 * 1024, "{} bytes", bytes.len());
        assert_eq!(decode_body::<CraftingData>(&bytes).ok(), Some(data.clone()));
        let mut ids: Vec<u32> = data
            .shaped
            .iter()
            .map(|s| s.network_id)
            .chain(data.shapeless.iter().map(|s| s.network_id))
            .collect();
        ids.sort_unstable();
        assert!(ids.iter().enumerate().all(|(i, id)| *id as usize == i + 1));
        let mut uuids: Vec<u128> = data.shaped.iter().map(|s| s.uuid.0).collect();
        uuids.sort_unstable();
        uuids.dedup();
        assert_eq!(uuids.len(), data.shaped.len());
        let table_recipe = data
            .shaped
            .iter()
            .find(|s| {
                s.output.first().is_some_and(|o| {
                    o.network_id
                        == i32::from(
                            table()
                                .get(id("crafting_table"))
                                .map_or(0, |d| d.network_id),
                        )
                })
            })
            .map(|s| s.output[0].block_runtime_id);
        assert!(table_recipe.is_some_and(|b| b != 0));
    }

    #[test]
    fn hostile_tag_files_are_refused() {
        for bad in [
            &b""[..],
            b"{",
            b"{\"a\":[\"b\"]",
            b"{\"a\":[\"b\",]}",
            b"{\"a\":[\"b\"]}x",
            b"{\"a\":[\"\\u0041\"]}",
            b"{\"a\":[],\"a\":[]}",
            b"[1]",
        ] {
            assert!(
                parse_tags(bad).is_err(),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
        assert_eq!(parse_tags(b" { } ").map(|t| t.len()), Ok(0));
        assert_eq!(
            parse_tags(b"{\"t\":[\"x\",\"y\"],\"u\":[]}"),
            Ok(vec![("t", vec!["x", "y"]), ("u", vec![])])
        );
        let long = format!("{{\"{}\":[]}}", "a".repeat(MAX_NAME_LEN + 1));
        assert!(parse_tags(long.as_bytes()).is_err());
        assert!(Recipes::parse(b"", ITEM_TAGS, table()).is_err());
    }

    #[test]
    fn recipe_uuids_are_version_four() {
        for id in [1, 2, 3000] {
            let u = uuid_for(id);
            assert_eq!((u.0 >> 76) & 0xF, 4);
            assert_eq!((u.0 >> 62) & 0x3, 2);
            assert_eq!(uuid_string(u).len(), 36);
        }
    }
}
