use std::collections::HashSet;

use lesslands_proto::packets::CreativeContent;
use lesslands_proto::packets::item::ItemStack;
use lesslands_proto::packets::registries::{CreativeCategory, CreativeGroup, CreativeItem};
use lesslands_world::creative::{CreativeData, CreativeEntry};
use lesslands_world::{BlockIdMode, BlockStates, ItemId, ItemTable, Stack};

use crate::items::user_data;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
    category: u8,
    name: Box<str>,
    icon: Option<ItemId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    items: Vec<(ItemId, u32)>,
    groups: Vec<Group>,
    skipped: usize,
}

fn representable(entry: &CreativeEntry, table: &ItemTable) -> Option<ItemId> {
    if entry.meta != 0 || entry.has_nbt {
        return None;
    }
    table.by_name(&entry.name)
}

impl Catalog {
    pub fn new(data: &CreativeData, table: &ItemTable) -> Self {
        let groups = data
            .groups
            .iter()
            .map(|g| Group {
                category: g.category,
                name: g.name.clone(),
                icon: g.icon.as_ref().and_then(|i| representable(i, table)),
            })
            .collect();
        let mut seen = HashSet::new();
        let mut items = Vec::with_capacity(data.items.len());
        let mut skipped = 0;
        for entry in &data.items {
            match representable(entry, table) {
                Some(id) if seen.insert(id) => items.push((id, entry.group)),
                _ => skipped += 1,
            }
        }
        Self {
            items,
            groups,
            skipped,
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn skipped(&self) -> usize {
        self.skipped
    }

    pub fn item(&self, creative_network_id: u32) -> Option<ItemId> {
        let index = usize::try_from(creative_network_id.checked_sub(1)?).ok()?;
        self.items.get(index).map(|(id, _)| *id)
    }

    pub fn stack(&self, table: &ItemTable, creative_network_id: u32) -> Option<Stack> {
        let item = self.item(creative_network_id)?;
        Some(Stack::new(item, table.max_stack(item)))
    }

    fn wire(table: &ItemTable, states: &BlockStates, mode: BlockIdMode, id: ItemId) -> ItemStack {
        let Some(def) = table.get(id) else {
            return ItemStack::default();
        };
        ItemStack {
            network_id: i32::from(def.network_id),
            count: 1,
            metadata: 0,
            block_runtime_id: def
                .block
                .and_then(|b| states.network_id(b, mode))
                .map_or(0, |n| i32::from_ne_bytes(n.to_ne_bytes())),
            user_data: user_data(table, &Stack::new(id, 1)),
        }
    }

    pub fn content(
        &self,
        table: &ItemTable,
        states: &BlockStates,
        mode: BlockIdMode,
    ) -> CreativeContent {
        let groups = self
            .groups
            .iter()
            .map(|g| CreativeGroup {
                category: CreativeCategory::from_raw(g.category).unwrap_or(CreativeCategory::All),
                name: g.name.to_string(),
                icon: g
                    .icon
                    .map(|id| Self::wire(table, states, mode, id))
                    .unwrap_or_default(),
            })
            .collect();
        let items = self
            .items
            .iter()
            .zip(1u32..)
            .map(|(&(id, group), n)| CreativeItem {
                creative_network_id: n,
                item: Self::wire(table, states, mode, id),
                group_index: group,
            })
            .collect();
        CreativeContent { groups, items }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::{Books, Context, Inventory, Place};
    use lesslands_proto::Writer;
    use lesslands_proto::packet::{Packet, decode_body};
    use lesslands_proto::packets::inventory::{FullContainerName, container};
    use lesslands_proto::packets::stack_request::{SlotRef, StackAction, StackRequest, status};
    use lesslands_world::Vanilla;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn the_vanilla_catalog_keeps_groups_and_order() -> TestResult {
        let states = BlockStates::vanilla()?;
        let table =
            ItemTable::new(&Vanilla::load()?.items, &states).map_err(|e| format!("{e:?}"))?;
        let catalog = Catalog::new(&CreativeData::vanilla()?, &table);
        assert!(catalog.len() > 1600, "{}", catalog.len());
        assert_eq!(catalog.len() + catalog.skipped(), 2015);
        assert_eq!(catalog.item(1), table.by_name("minecraft:oak_planks"));
        assert_eq!(catalog.item(0), None);
        assert_eq!(catalog.item(u32::MAX), None);
        let stone = table.by_name("minecraft:stone").ok_or("stone")?;
        let n = (1..=catalog.len() as u32)
            .find(|&n| catalog.item(n) == Some(stone))
            .ok_or("stone is not creative")?;
        assert_eq!(catalog.stack(&table, n), Some(Stack::new(stone, 64)));
        let content = catalog.content(&table, &states, BlockIdMode::Hashes);
        assert_eq!(content.groups.len(), 124);
        assert_eq!(content.items.len(), catalog.len());
        assert!(
            content
                .items
                .iter()
                .all(|i| i.item.network_id != 0 && i.item.count == 1)
        );
        assert!(
            content
                .items
                .iter()
                .all(|i| (i.group_index as usize) < content.groups.len())
        );
        let mut w = Writer::new();
        content.encode(&mut w)?;
        assert_eq!(decode_body::<CreativeContent>(w.as_slice())?, content);
        Ok(())
    }

    fn slot(container_id: u8, slot: u8, stack_network_id: i32) -> SlotRef {
        SlotRef {
            container: FullContainerName::of(container_id),
            slot,
            stack_network_id,
        }
    }

    fn take(request_id: i32, creative_id: u32, count: u8, to: SlotRef) -> StackRequest {
        StackRequest {
            request_id,
            actions: vec![
                StackAction::CraftCreative {
                    creative_item_network_id: creative_id,
                    crafts: 1,
                },
                StackAction::Take {
                    count,
                    source: slot(container::CREATED_OUTPUT, 50, request_id),
                    destination: to,
                },
            ],
            filter_strings: Vec::new(),
            filter_cause: 0,
        }
    }

    #[test]
    fn creative_players_take_items_from_the_catalog() -> TestResult {
        let states = BlockStates::vanilla()?;
        let table =
            ItemTable::new(&Vanilla::load()?.items, &states).map_err(|e| format!("{e:?}"))?;
        let catalog = Catalog::new(&CreativeData::vanilla()?, &table);
        let stone = table.by_name("minecraft:stone").ok_or("stone")?;
        let n = (1..=catalog.len() as u32)
            .find(|&n| catalog.item(n) == Some(stone))
            .ok_or("stone is not creative")?;
        let creative = Context {
            creative: true,
            tick: 1,
            drop_room: 4,
        };
        let mut inv = Inventory::new();
        let out = inv.handle_with(
            &table,
            &take(-1, n, 64, slot(container::HOTBAR, 0, 0)),
            creative,
            Books {
                creative: Some(&catalog),
                recipes: None,
            },
        );
        assert_eq!(out.problem, None);
        assert_eq!(out.response.status, status::OK);
        assert_eq!(
            inv.get(Place::Main(0)).map(|s| s.stack),
            Some(Stack::new(stone, 64))
        );
        assert_eq!(inv.get(Place::Created), None);
        assert_eq!(inv.total(), 64);

        let mut partial = Inventory::new();
        let out = partial.handle_with(
            &table,
            &take(-3, n, 5, slot(container::CURSOR, 0, 0)),
            creative,
            Books {
                creative: Some(&catalog),
                recipes: None,
            },
        );
        assert_eq!(out.problem, None);
        assert_eq!(partial.total(), 5);
        assert_eq!(partial.get(Place::Created), None);

        let survival = Context {
            creative: false,
            ..creative
        };
        let before = inv.clone();
        for (ctx, request, catalog) in [
            (
                survival,
                take(-5, n, 1, slot(container::HOTBAR, 1, 0)),
                Some(&catalog),
            ),
            (
                creative,
                take(-7, 0, 1, slot(container::HOTBAR, 1, 0)),
                Some(&catalog),
            ),
            (
                creative,
                take(-9, u32::MAX, 1, slot(container::HOTBAR, 1, 0)),
                Some(&catalog),
            ),
            (
                creative,
                take(-11, n, 1, slot(container::HOTBAR, 1, 0)),
                None,
            ),
            (
                creative,
                take(-13, n, 65, slot(container::HOTBAR, 1, 0)),
                Some(&catalog),
            ),
            (
                creative,
                take(-15, n, 1, slot(container::HOTBAR, 1, 7)),
                Some(&catalog),
            ),
        ] {
            let out = inv.handle_with(
                &table,
                &request,
                ctx,
                Books {
                    creative: catalog,
                    recipes: None,
                },
            );
            assert!(out.problem.is_some(), "{request:?}");
            assert_eq!(inv, before);
        }
        let into_output = StackRequest {
            request_id: -17,
            actions: vec![StackAction::Place {
                count: 1,
                source: slot(
                    container::HOTBAR,
                    0,
                    inv.get(Place::Main(0)).map_or(0, |s| s.net_id),
                ),
                destination: slot(container::CREATED_OUTPUT, 50, 0),
            }],
            filter_strings: Vec::new(),
            filter_cause: 0,
        };
        assert!(
            inv.handle_with(
                &table,
                &into_output,
                creative,
                Books {
                    creative: Some(&catalog),
                    recipes: None,
                }
            )
            .problem
            .is_some()
        );
        assert_eq!(inv, before);
        Ok(())
    }
}
