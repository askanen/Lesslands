# Survival: health, hunger, damage, death

Everything here is computed by the server (D9). The client never sends its own health, hunger or fall distance; it only receives `UpdateAttributes`. Code: `crates/sim/src/survival/` (rules, no I/O) and `crates/server/src/game/health.rs` (packets, per-tick wiring).

Sources: Bedrock facts from the Minecraft Wiki (Hunger, Void pages, read 2026-12-14), Dragonfly v0.11.7 (MIT) and gophertunnel v1.64.1 (MIT) as references. No decompiled code.

## Rules

| Rule | Value | Source |
|---|---|---|
| Fall damage | `ceil(distance − 3)`, nothing below 3.5 blocks; a 0.001 tolerance absorbs float noise | Dragonfly `fall` |
| Fall distance | highest point since the last ground contact minus the landing height, from the server's own simulated body | Dragonfly `updateFallState` |
| Fall reset | travelling in water or lava, a climbable feet cell (ladder, vines), landing on scaffolding; flying; teleport; respawn. Landing in water deals nothing, even in one block of it | wiki, D35, bedsim |
| Air supply | 300 ticks. Lost 1 a tick while the eye is below a water surface (`docs/MOVEMENT.md`); creative players never lose it | Dragonfly `tickAirSupply` |
| Drowning | at −20 the air resets to 0 and deals 2 damage: 2 health a second once empty | Dragonfly `tickAirSupply` |
| Breathing again | above the surface the air refills 5 a tick; the player breathes (BREATHING flag) once it is full | Dragonfly `tickAirSupply` |
| Void | below y = −80 (16 blocks under the floor; the wiki's "at Y=−81"), 4 damage every 10 ticks, ignores invulnerability, hits creative players too | wiki (Void, Bedrock) |
| Invulnerability | 10 ticks after a hit; a stronger hit inside the window deals only the difference | Dragonfly `Hurt` |
| Exhaustion | sprinting 0.1 per block on the ground, jump 0.05, sprint-jump 0.2, block broken 0.005, health regenerated 6.0, attack received 0.1 (later) | wiki |
| Drain | every 4.0 exhaustion removes 1 saturation, or 1 food when saturation is 0; exhaustion is capped at 40 per call | wiki |
| Regeneration | food ≥ 18 and hurt: 1 health every 80 ticks; food 20 and saturation > 0: 1 health every 10 ticks (see below) | wiki, Dragonfly |
| Starvation | food 0: 1 damage every 80 ticks while health is above 10 (easy), 1 (normal), always (hard) | wiki |
| Peaceful | no drain, food +1 every 10 ticks, health +1 every 20 ticks | Dragonfly |
| Creative | no hunger, no damage except the void | D35 |
| Eating | the item's food points and saturation (`eat`), after its eat time; refused with a full bar unless the food is always edible | `docs/CRAFTING.md` |

The wiki lists the fast saturated regeneration as Java only; Dragonfly implements it for Bedrock. Lesslands follows Dragonfly until a capture against BDS says otherwise (`SATURATED_REGEN_INTERVAL` in `vitals.rs`).

## Death and respawn

1. Health reaches 0: the player is frozen (no physics, no autonomous steps), `ActorEvent` death, `UpdateAttributes` health 0, `Respawn` state SearchingForSpawn with the spawn position, and a chat line (`Text`, raw) to every player: "X fell from a high place" (fall over 5 blocks), "hit the ground too hard", "fell out of the world", "starved to death", "drowned".
2. The client asks with `Respawn` state ClientReadyToSpawn or `PlayerAction` action 7. The server resets health, hunger and the timers, moves the body to the world spawn (`Player::respawn`: history cleared, pending teleport), sends `MovePlayer` (teleport), `Respawn` ReadyToSpawn and the attributes.
3. A second request within 40 ticks of a respawn (the client may send both packets) is ignored.

`Game::on_death` is the hook for the inventory work (drops, keep inventory).

## Guard

While dead, block actions and item interactions in `PlayerAuthInput`, and every `PlayerAction` except respawn, are refused. A respawn request from a living player (outside the grace above), with another runtime id or another state, is refused. Each refusal costs a budget strike (`Budgets::on_refused_action`, reason `LifeState`); five within the budget window kick (D11).

## Air and bubbles

Every change of the shown air (clamped at 0) or of the breathing state sends a partial `SetActorData` to the player: the full flag word (HasGravity, Climb, HasCollision, ShowName, AlwaysShowName, Breathing when breathing, and Sneaking, Sprinting, Swimming from the simulated body) and `AIR_SUPPLY`. On land with full air nothing is sent, so the spawn metadata (Breathing, air 300) keeps the bubbles hidden. Respawn restores a full breath. Air is not saved with the player data. Respiration, Water Breathing and Conduit Power are not implemented (no enchantment or effect system yet); suffocation in solid blocks and lava damage are not either.

## To check against a real client

- Whether the death screen's button waits for ReadyToSpawn (we send only SearchingForSpawn at death).
- Whether the client needs `SetHealth` (Dragonfly never sends it; we do not either).
- The hurt sound: the client is expected to play it from `ActorEvent` hurt.
- The bubble bar under water and while refilling, and the refill rate (5 a tick, from Dragonfly).
