# Game data

Data files shipped with the server. They are data, not code.

| File | Content | Source | License |
|---|---|---|---|
| `block_states.nbt` | The 25,047 canonical block states of Bedrock 1.26.70: a stream of network little-endian NBT compounds `{name, states, version}` | [df-mc/dragonfly](https://github.com/df-mc/dragonfly), commit `9e625a7cfffd3c8046bbd39d47f2918509ecb27c` ("Support 1.26.70"), file `server/world/block_states.nbt`, copied unchanged | MIT, see `LICENSE-dragonfly` |

SHA-256 of `block_states.nbt`: `51dd86845922794a3973aeed9b84a88be596b048255757dd9f880112aac9c9d6`.

## Cross-check

On 13/12/2026 the states were compared one by one with `block_palette.nbt` of [CloudburstMC/Data](https://github.com/CloudburstMC/Data) (Apache-2.0, commit `1e0c2ffd2b6dc5f3c246dc2bd95733d5e06a75e3`), which is not embedded: same 25,047 states, same sequential order, and its `network_id` equals the block hash computed by `lesslands-world` for every state.

## Network ids

`lesslands-world` derives both network id forms from this file at startup:

- sequential: the index after a stable sort by the FNV-1 64-bit hash of the block name (the file is already in that order);
- hash: FNV-1a 32-bit over the little-endian NBT of `{name, states}` with state keys sorted, no version; `minecraft:unknown` is `0xfffffffe`.

## Updating

On a new Bedrock release, replace the file from the matching Dragonfly commit, update the commit and SHA-256 above, and run the tests of `lesslands-world`: the known ids in its tests must still match the new data or be updated from CloudburstMC/Data.

The data originates from Mojang's game; the license of the wrapper does not settle the copyright question for the underlying data, which stays open.
