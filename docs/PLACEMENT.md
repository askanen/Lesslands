# Block placement and the creative menu

Placement is decided by the server (D9). The client predicts the block; the server either places it and tells every viewer, or sends the true block back. Code: `crates/sim/src/placement/` (rules, no I/O), `crates/sim/src/creative.rs` (creative menu), `crates/server/src/game/placing.rs` (packets).

Sources: Dragonfly (MIT, `server/session/handler_inventory_transaction.go`, `server/player/player.go` `UseItemOnBlock` and `placeBlock`, `server/block/*.go` at `a17770d8eb50`) and gophertunnel v1.64.1 (MIT) as references. No decompiled code.

## Packets

Protocol 2259 sends a placement as `InventoryTransaction` with `UseItem` action `ClickBlock` (clicked block, face 0 to 5 in the order down, up, north, south, west, east, click position inside the block, hotbar slot, held item). The client sends it before the `PlayerAuthInput` of the same tick, and the server handles packets in arrival order, so the block is in the server's world when the simulation runs the movement that may bump into it. A `ClickBlock` carried in `PlayerAuthInput.item_interaction` is applied before the movement of that input for the same reason.

On success: `Region::set_block` for each block (marks the chunk dirty for saving), item entities around woken, `UpdateBlock` to every player that has the chunk, `LevelSoundEvent` `place` with the block's network id, and one item taken from the held stack in survival. On refusal: `UpdateBlock` with the true state of the clicked block, the block beside it and the one above (the client's prediction is rolled back), and the held slot is resent.

## Checks, in order

| Check | Refusal | Strike |
|---|---|---|
| face 0 to 5, finite click position within the block (0.01 slack), hand 0 or 1, hotbar slot 0 to 8 | `Malformed` | yes |
| clicked block loaded | `NotLoaded` | no |
| clicked block centre within `[guard.blocks] reach` (survival, 8) or `creative_reach` (14) of the eyes | `TooFar`; beyond reach + 4, `FarTooFar` | `FarTooFar` only |
| clicked block not air nor liquid | `ClickedAir` | no |
| clicked block with a UI (see below) and the player not sneaking or empty-handed | interaction, no placement | no |
| held item matches the server's held slot | `Desync` | no |
| item has placement rules (`data/README.md`) | `Unsupported`, logged once per item | no |
| target replaceable (air, water, lava, short and tall grass, fern, dead bush, fire, vines, seagrass); the clicked block itself when replaceable, else the block on the clicked face | `NotReplaceable` | no |
| support: doors on top of a solid block with room above, torches on a solid face (not below) | `NeedsSupport` | no |
| every placed block within reach | as above | as above |
| the block's box does not intersect any living player's box, the placing player included (torches and non-solid blocks have no box, slabs their half) | `Obstructed` | no |
| 20 placements per second, burst 20, per player | rate | yes |

A strike is `Budgets::on_malformed` (D11): five within the window kick. Refusals are logged once every 10 s per player. Replacing the half of a tall grass or large fern also removes its other half. Creative players place without using up the item.

## Blocks with a UI

Crafting tables, furnaces, smokers, blast furnaces, chests, barrels, ender chests, shulker boxes, enchanting tables, brewing stands, anvils, looms, stonecutters, grindstones, cartography and smithing tables, hoppers, dispensers, droppers, beacons, lecterns, crafters, doors, trapdoors, fence gates, buttons and levers take the click instead of a placement unless the player sneaks with an item in hand. `Game::on_interact(pos, state) -> Handled` in `placing.rs` is the hook: it opens the crafting table, furnace, chest, trapped chest and barrel windows (`containers.rs`, `docs/CRAFTING.md`) and returns `Handled(true)` for every listed block (the click is consumed; the other blocks open nothing yet). `Handled(false)` lets the click fall through to a placement.

## Creative menu

`CreativeContent` carries Dragonfly's creative list (`data/creative_items.nbt`): its 124 groups and, in menu order, the 1,613 entries the server can represent (an item without metadata or NBT, once per item). It is encoded once at startup. The creative network id of an entry is its index + 1.

Taking an item from the menu is an `ItemStackRequest` with `CraftCreative` (creative network id) followed by `Take` or `Place` from the created output (container 60, slot 50) with the request id as stack id. The server checks the game mode (a survival player's `CraftCreative` is malformed) and the id, puts a full stack in the created output for that request only, and the following actions move it like any other slot. The created output cannot be a destination.

## Known gaps

- Movement treats every solid block as a full cube, so walking on placed slabs, stairs and doors may draw corrections until block shapes reach the simulation.
- Stair corners, fences, walls, panes, buttons, levers, rails, signs, beds and the other blocks with neighbour-dependent or extra properties are refused.
- Creative entries with metadata or NBT (potions, enchanted books, banners, fireworks, goat horns, suspicious stew...) are not in the menu.
- Item entities are not an obstruction (vanilla ignores them too).
- A chest opens even with a solid block above it, and an ender chest opens nothing.
