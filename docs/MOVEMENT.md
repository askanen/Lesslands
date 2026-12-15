# Movement: what a real client showed

First real-client test, 2026-12-14: Bedrock 1.26.70 (protocol 2259) on Windows, flat world (surface y = -60), about four minutes of walking, sprinting, jumping and sneaking. The server logged the first 48 bytes of every PlayerAuthInput and the first 64 of every CorrectPlayerMovePrediction. Segments of that trace are kept verbatim in `tests/data/live/flat_1.26.70_2026-12-14.json` and replayed by `crates/sim/tests/live_client.rs`.

## Confirmed

- **PlayerAuthInput** follows gophertunnel v1.64.1 up to the tick: flags are a count then the flag ids, and the ids are right. Up, Down, Left and Right pair with the move vector (Left is x = +1), the raw pressed and released flags pair with key presses, VerticalCollision appears on landing ticks, StartJumping is set on the tick the client rises by 0.42.
- **The position is feet + 1.62001 in every pose.** Sneaking does not lower it: the client kept y = -58.37999 while sneaking on the ground. The sneaking eye height (1.27) is a camera height only and never goes on the wire. `Body::network_position` is used for the divergence, corrections, MovePlayer and StartGame.
- **CorrectPlayerMovePrediction** as gophertunnel writes it (rotation and the optional angular velocity always present) is applied by the client for the Player type, and its tick is the tick of the input whose result it carries: after the correction of tick 1718 the client's next inputs continue from the corrected position and delta.
- **Physics on the ground and at the start of a jump.** Stepping the simulator one tick from each logged client state reproduces the next logged position within 1e-4 block on about 5,000 ticks: walking, sprinting, strafing while turning, stopping, sneak walking (move vector × 0.3), the jump velocity 0.42 and the sprint-jump boost. The only misses are ticks disturbed by the corrections described below.

## Bugs found

The server sent 47 corrections: 20 from the sneak offset, 20 from the missing gravity, 7 from the client's reaction to earlier ones.

- **Sneak offset.** The server subtracted 1.27 from a sneaking client's position, so every sneak measured a 0.35 block divergence and was corrected every 5 ticks while it lasted. The correction placed the client's feet 0.35 inside the floor; the client pushed itself out sideways (z alternating 24.7 and 25.3 at each correction) or, over a block it had broken, sank. Fixed by using the 1.62001 offset in every pose.
- **No gravity on the client.** The client reports its own actor flags in ClientMovementPredictionSync (322): only HasCollision (48) was set, HasGravity (49) was not, because the server sent no SetActorData. Without it the client rises 0.42 every tick of a jump, keeps whatever vertical speed a correction gives it, and does not fall over a hole. The server simulates vanilla gravity and corrects the jump on its fourth tick (y + 1.1661, vy 0.08308). The player's SetActorData must set HasGravity; Dragonfly also sets HasCollision, Breathing and Climb.

## Not covered by this trace

Falling off an edge, stepping up, walking into walls and sneaking at a real edge (the world was flat) are covered only by the bedsim vectors, which reflect BDS up to 1.26.52. A jump with gravity, the landing and the client's resting delta (expected 0, -0.0784, 0 with VerticalCollision) need a second capture once SetActorData is sent.

## Fluids and climbing

The server simulates water, lava and climbable blocks itself (`crates/sim/src/movement/fluid.rs`, `pose.rs`, `physics.rs`). The model is a port of bedsim's liquid and climb travel, which is observed against BDS; it is checked tick by tick against bedsim at 1e-5 block on eighteen traces (`crates/sim/tests/differential_movement.rs`): walking into a pool and swimming across with jump held, sinking then rising, sprint swimming with a dive and a climb back, swimming sideways while turning, sneak and want-down sinking, wading a one-block pool, flowing water pushing an idle player and a player walking against it, a falling water column next to a wall, wading lava, a ladder (climb, sneak hold, slide) and vines, plus six random swim scripts.

Liquid is read from both block layers of a sub-chunk (`Chunk::liquid` for the second, waterlogging layer): `water` and `flowing_water` with their `liquid_depth`, `lava` and `flowing_lava`, and `seagrass`, `kelp` and `bubble_column` as water sources. Movement never changes liquid; spreading belongs to the fluid engine (D41).

Input flags read from PlayerAuthInput (bits checked against gophertunnel v1.64.1): StartSwimming 29, StopSwimming 30, StartCrawling 40, StopCrawling 41, Jumping 6 and JumpDown 3 (held jump), AutoJumpingInWater 7, AscendBlock 21, DescendBlock 22, SneakDown 9, WantDown 17, WantDownSlow 18, and the pitch.

| Rule | Value | Source |
|---|---|---|
| Water contact | box inset by 0.001, 0.401, 0.001; a cell counts when the inset box reaches below its surface | bedsim `touchingLiquidBlocks` |
| Lava contact | box inset by 0.1, 0.4, 0.1 | bedsim `touchingLiquidBlocks` |
| Surface height | `(9 − (liquid_depth & 7)) / 9` of the cell, 1 when falling (`liquid_depth & 8`) | bedsim `liquidHeight`, Dragonfly `EncodeBlock` |
| Flow | per side: same liquid → its decay minus ours; open side over the same liquid → decay below minus ours plus 8; full blocks close a side; falling liquid next to a collidable block or under one adds −6 down; normalised | bedsim `liquidFlow` |
| Flow push | sum of the touched cells' flows, scaled to 0.014 (water) or 0.0035 (lava) | bedsim `applyLiquidFlow` |
| Acceleration | 0.02 in water and lava (no Depth Strider) | bedsim `DefaultUnderwaterMovementSpeed`, `DefaultLavaMovementSpeed` |
| Drag | water 0.8 horizontal (0.9 sprinting or the tick swimming stops), 0.8 vertical; lava 0.5 | bedsim `simulateLiquidTravel` |
| Gravity | water 0.005 (0 while swimming), lava 0.02, after drag | bedsim `liquidGravity` |
| Rising | jump held, AutoJumpingInWater or AscendBlock: +0.04 a tick; 0 while the swim amount is between 0 and 1, or swimming out of water | bedsim |
| Sinking | WantDown, WantDownSlow, DescendBlock or SneakDown in water: −0.04 a tick | bedsim |
| Swim pitch | target −sin(pitch) (Minecraft sine table), rate 0.06, 0.085 below −0.2; held at 0 at the surface when the cell at feet + 0.52 is air and feet + 0.42 has no liquid | bedsim `updateSwimTravel` |
| Swim pose | box 0.6 × 0.6, eye 0.4; only with water contact or within 10 ticks of it; leaving it restores standing, sneaking or crawling, whichever fits | bedsim `SwimPose`, `restoreUprightPose` |
| Swim amount | +0.1 a tick while swimming, −0.1 otherwise, in [0, 1] | bedsim `applyInput` |
| Leaving the liquid | after a horizontal collision, the box raised by 0.6 (from the tick's start height) free of blocks and liquid gives 0.3 up | bedsim |
| Climbable blocks | ladder, vine, twisting and weeping vines, cave vines; a climbable feet cell caps descent at 0.2, holds a sneaking player, jump or a wall gives 0.2 up | bedsim `climb.go` |
| Ladder box | 3/16 block thick on the side it hangs from | Dragonfly `model.Ladder` |
| Head in liquid | eye (feet + eye height of the pose) below the eye cell's surface | bedsim `ObserveHeadLiquid` |

The network position stays feet + 1.62001 in the swimming pose too (assumed from the sneaking capture, not observed).

Missing: scaffolding climbing (it is a full block for movement; landing on it still breaks a fall), bubble columns, powder snow, Depth Strider, Dolphin's Grace, Riptide, boats, honey and soul sand speed, item entities floating, swim exhaustion, and other players seeing the swim or sneak pose (no metadata is broadcast to viewers).

To check with a real client: no corrections while swimming, diving, leaving the water and climbing ladders; the position offset while swimming; the client honouring the SWIMMING flag we echo in air updates; the bubble bar emptying under water and refilling on the surface.
