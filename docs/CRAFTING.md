# Crafting, furnaces and eating

The server owns every craft, every smelted item and every bite (D9). The client's predicted results are never trusted: requests are checked against the recipe book and the real inventory, on a copy, all or nothing (lot 23). Code: `crates/sim/src/recipes.rs` (recipe book), `crates/sim/src/inventory/crafting.rs` (crafting actions), `crates/sim/src/furnace.rs`, `crates/sim/src/eating.rs` (rules, no I/O); `crates/server/src/game/containers.rs` and `eating.rs` (windows, ticking, packets).

## Recipe book

`data/crafting_data.nbt` and `data/item_tags.json` come from Dragonfly (MIT, commit `a17770d8eb50`), see `data/README.md`. At start the server parses them against the item table: 2,241 crafting recipes (1,130 shaped, 1,111 shapeless) for the crafting table and the inventory grid, and 234 smelting recipes (163 furnace, 62 blast furnace, 9 smoker). Recipes for other stations (stonecutter, smithing table, cartography table, ...) and item variants the item table cannot express are skipped and counted at start.

A recipe's network id is its index in the book plus one. `CraftingData` (protocol 2259 layout, checked against gophertunnel v1.64.1 vectors) is encoded once at start, 484 KB raw and 138 KB deflated, and sent at spawn after `CreativeContent`. Its compressed message is built at start for the server's compression threshold and reused, so a join costs a copy instead of about 8 ms of deflate on the simulation thread (a join's busy time in the e2e harness went from 10.8 to 3.7 ms in release).

## Crafting

| Action | Server check |
|---|---|
| `CraftRecipe` | known recipe, 1 to 64 crafts, a 3×3 recipe only in an open crafting table, the grid (2×2 of the inventory, or the table's 3×3) matches the recipe shape or ingredient list (tags included), each used cell holds at least `crafts` items |
| `CraftRecipeAuto` (recipe book) | same, except the ingredients may come from the grid and the 36 main slots; the server picks them (a max-flow matching of ingredients, tags included, to the items held) |
| `CraftResultsDeprecated` | ignored: the client's predicted results are never read |
| `Consume` | must follow a craft and take only ingredients of that recipe; by the end of the request the consumed items must be exactly `ingredients × crafts` from the planned grid cells (or, for the recipe book, any set the matching accepts). With no `Consume` at all the server takes the ingredients itself |
| `Create { results_slot }` | multi-output recipes: one of the recipe's outputs, once each |
| `Take`, `Place`, `Drop`, `Destroy` from `CREATED_OUTPUT` (slot 50, stack id = request id) | only what was crafted in this request; whatever is left at the end goes to the inventory, or is thrown if it is full |

A request that breaks any rule changes nothing and answers `ERROR`. Malformed shapes (unknown recipe, craft count 0 or above 64, `Create` out of range or twice, consume without a craft) count as a budget strike (D11), so a client that sends them is kicked after five within the window; a well-formed request that does not fit the inventory (missing items, wrong grid) is only refused. Property tests check that any request sequence changes the inventory by exactly the recipe's outputs minus its inputs, and that a craft never succeeds with missing inputs; the `sim_crafting` fuzz target checks the same against the whole book.

The crafting table opens with `ContainerOpen` (type 1) when a player clicks it without sneaking (`Game::on_interact`, lot 27). Grid items go back to the inventory when the window closes, when the player walks more than reach + 2 blocks away, when the table is broken, and when the player leaves (before the player data is saved; autosave snapshots count them in the inventory too). What does not fit is thrown at the player's feet.

## Furnaces

Furnaces, blast furnaces and smokers are block entities held by the game while their chunk is loaded and stored with the chunk (section 4, `docs/STORAGE.md`). Opening one sends `ContainerOpen` (types 2, 27, 28), the three slots (input, fuel, output) and the progress bars through `ContainerSetData` (0 cook ticks, 1 burn ticks left, 2 burn duration), sent only when a value changes.

| Rule | Value |
|---|---|
| Cook time | furnace 200 ticks, blast furnace and smoker 100 |
| Fuel | burn ticks per item from Dragonfly's fuel list (coal 1,600, coal block 16,000, lava bucket 20,000 leaving a bucket, planks and wooden items 300, sticks 100, ...); blast furnaces and smokers burn fuel twice as fast, so one coal still smelts 8 items |
| Lit | a new fuel item is taken only when the current one is spent and something can cook; the block swaps to its lit variant and back, keeping its facing |
| Cooling | with no fuel, cook progress falls back 2 ticks per tick (4 for the fast ones) |
| Output | filled only with the recipe's result up to the stack size; the player may only take from it, never place into it |
| Experience | summed per smelted item (thousandths of a point) and stored; not given to the player yet |

Furnaces tick only while active (lit or cooling down). A furnace with an open window keeps its viewers in sync: every change rewrites the player's copy of the three slots, and the player's request is written back to the furnace when it succeeds, so two viewers can never take the same item. Breaking a furnace drops its contents. A furnace state is written into the chunk on every change, so a stop, an autosave or an unload carries it. At most 65,536 live furnaces are held.

## Eating

The 2259 client eats with `InventoryTransaction` use-item `ClickAir` (or the same action inside `PlayerAuthInput`): the first one starts, a second one after the item's eat time finishes, and `ReleaseItem` cancels. The server checks the held item is a food, that the eat time has passed (32 ticks, 16 for dried kelp, minus 4 ticks of slack), and that the hunger bar is not full unless the food is always edible (golden apples, enchanted golden apple, honey bottle, suspicious stew). It then calls `eat(points, saturation)` from the survival rules, takes one item (not in creative) and gives back the bowl or bottle. Food values are the public ones of the game, cross-checked with Dragonfly's food items by `crates/sim/tests/differential_smelting.rs`.

## Not done yet

Golden apple and suspicious stew effects, chorus fruit teleport, eating particles (`ActorEvent` 57) and sounds, furnace experience given to the player, hoppers, the crafter, the stonecutter and other stations, chests (opened by lot 27's hook but not handled here).
