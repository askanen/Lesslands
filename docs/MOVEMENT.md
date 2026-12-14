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
