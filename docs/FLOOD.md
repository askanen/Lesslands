# Flood test

Checks the phase 0 exit criterion: a malformed-packet flood leaves the tick under budget. `lesslands-flood` is a separate binary, never shipped with the server. It refuses targets that are not loopback addresses unless `--i-own-this-target` is given, and more than 50,000 datagrams, requests or messages per second. Only flood servers you run.

## Pass criterion

During each scenario:

- `busy p99` in the server's `tick` line stays at or under 35 ms;
- the tool prints `legitimate client served during the flood: yes`.

The server logs one line every 60 s, and the `tps` console command prints it on demand:

```
tick p50 0.01 ms p99 0.08 ms max 0.20 ms over 1200 ticks; busy p50 0.03 ms p99 0.12 ms max 0.42 ms; late p99 2.06 ms max 2.47 ms
```

All figures cover the last 1200 ticks (60 s). `tick` is the time of the tick itself. `busy` is all the work of the simulation thread during one 50 ms tick period: network events (decompression, decoding, packet handling), the tick and the outgoing flush. Packets are handled on the simulation thread between ticks, so `busy` is the figure held against the 35 ms budget. `late` is how long after its due time a tick started.

## Setup

```sh
cargo build --release -p lesslands-server -p lesslands-flood
mkdir -p target/flood && cd target/flood
../release/lesslands-flood write-jwks jwks.json
../release/lesslands --config lesslands.toml   # writes the default configuration, stop it with `stop`
```

Edit `target/flood/lesslands.toml`: under `[network]` set `bind = "127.0.0.1"`, `allow_loopback = true`, and pick a free port for `udp_port` and `signaling_port` (29132 below). Leave `[paths] jwks = "jwks.json"`: the server then trusts the tool's test key, so the tool's clients can log in. Never use that key set on a real server.

Start the server in its own terminal and keep the console open:

```sh
../release/lesslands --config lesslands.toml
```

## Running a scenario

```sh
../release/lesslands-flood <scenario> --port 29132 --duration 60 --rate <n> [--sources <n>] [--clients <n>]
```

The attack comes from `127.0.0.2` upward (`--source`, `--sources`), the legitimate client from `127.0.0.1`. Linux routes all of `127.0.0.0/8` to loopback, so the server sees distinct addresses and per-address limits apply as they would on the internet. The legitimate client joins first, stands still, answers latency probes, asks for its chunk radius every second (round-trip time), and its address queries `GET /v1/join` every 2 s. `--no-legit` turns it off.

Type `tps` in the server console as soon as the tool prints `flood finished`, and also keep the periodic line logged during the run. Both cover only the last 60 s, and most game attacks burn out in their first seconds, once kicks and blocks set in: take the worse of the two.

| Scenario | What it sends | Suggested rate |
|---|---|---|
| `udp-random` | random datagrams | 20000, `--sources 4` |
| `udp-stun` | STUN binding requests for unknown peers | 20000, `--sources 4` |
| `udp-dtls` | fake DTLS records, some with false lengths | 20000, `--sources 4` |
| `udp-oversized` | datagrams of 1.5 to 64 KiB | 2000, `--sources 4` |
| `udp-ports` | garbage from a new source port each time | 5000 |
| `http-connections` | idle TCP connections | 200, `--sources 64` |
| `http-slowloris` | request headers one byte every 0.5 s | 200, `--sources 16` |
| `http-headers` | oversized request lines and headers, too many headers, huge `Content-Length` | 200, `--sources 16` |
| `http-json` | malformed JSON bodies, assertions and identities | 200, `--sources 16` |
| `http-join` | bursts of valid `POST /v1/join` | 100, `--sources 16` |
| `game-batches` | joined clients sending broken compression, lengths and packet headers | 400, `--clients 8 --sources 8` |
| `game-unknown` | batches of unknown packet ids | 2000, `--clients 8 --sources 8` |
| `game-oversized` | packets and batches on both sides of the size and count limits | 100, `--clients 4 --sources 4` |
| `game-bomb` | 1 KiB messages that inflate to 1 MiB, then a 64 MiB bomb after 10 s | 2000, `--clients 8 --sources 8` |
| `game-inflate` | messages of a few KiB holding a period-2 byte pattern, slow to inflate, up to 1 MiB each | 1000, `--clients 8 --sources 8` |
| `game-login-inflate` | the same pattern up to 2 MiB, sent instead of `Login` right after `RequestNetworkSettings` | 1000, `--clients 8 --sources 8` |
| `game-input` | `PlayerAuthInput` with teleports, ticks far ahead, out-of-range values, NaN | 2000, `--clients 8 --sources 8` |
| `game-clients` | as many joined clients as the limits allow | `--clients 30 --sources 8` |
| `game-elytra` | joined clients flying at 60 blocks/s, each in its own direction, chunk radius 12; needs `game_mode = "creative"` and `view_distance = 12` on the server | `--clients 8 --sources 8`, then `--clients 32 --sources 32` (`max_players` ≥ 33) |
| `game-items` | each client breaks the blocks of its own columns around the spawn (item drops every second), throws one item of its hotbar on each input and sends `ItemStackRequest` packets: mostly well-formed requests the server refuses (stale stack ids, closed containers, crafting), one in 500 hostile (random containers, slots, counts, chained negative ids, 64 requests in one packet); needs `game_mode = "survival"` | 2000, `--clients 8 --sources 8` |
| `game-place` | each client takes a block from the creative menu, then stacks it on its own columns around the spawn at `--rate` clicks per second (twelve levels, then the next column), one click in ten hostile (face out of range, NaN click position, far out of reach, inside the player, an item it does not hold); needs `game_mode = "creative"` | 160, `--clients 8 --sources 8` (20 per client, the per-player limit), then 2000 |
| `game-craft` | each client crafts oak logs from the creative menu into planks in its 2×2 grid, four requests per packet (take a log, place it in the grid, craft, consume, destroy the planks), one request in 200 hostile (unknown recipe, consume before the craft, results slot out of range, too many crafts, consume more than the grid holds); needs `game_mode = "creative"` | 160, `--clients 8 --sources 8`, then 2000 |
| `udp`, `http`, `game` | the scenarios of the group mixed (`game` gives one kind per client) | |
| `legit` | only the legitimate client, as a baseline | |

For joined-client scenarios `--rate` is the total over all clients. Attacking clients rejoin when the server ends their session, as long as it lets them.

## Reading the output

The tool prints what the attack saw: HTTP status codes, connections closed without a reply, how long the server held slow connections, how each game session ended (`kicked`, `refused`, `silenced`, closed without a Disconnect packet), and join failures. It then asks `GET /v1/join` from each attacking address: `blocked` means the network layer ignores that address (strikes, D10). A protocol error before login, or a message the inflate budget cannot cover, ends the session without a reply and strikes its address, so it shows as closed. A block after repeated kicks targets the Xbox account (D32): later joins of that account are closed without a Disconnect packet while its address can still join. In `[guard] movement = "log"` mode (the default, D34) `game-input` sees corrections instead of movement kicks. The legitimate client's section must show `still connected`, no unanswered chunk radius request and no failed status request.

`game-elytra` prints one line per client: distance flown, chunks received and their rate, and the distance (in chunks) to the nearest chunk of its radius it still lacks, sampled every second. Generation is capped per player (`[worldgen] per_player_rate`, 32 chunks/s by default), so a flier outruns its radius: the nearest missing chunk should stay a few chunks away (nearest first), never at 0 or 1. A client can receive more than the cap when another player already generated the chunks it needs.

`game-place` prints the placements and block updates it saw. Up to 20 placements per second per player are applied; above that, and for malformed or far clicks, the server strikes (D11), so at 2000 per second the clients are kicked and rejoin, and the flood measures join churn plus placement.

`game-craft` prints the craft requests sent, accepted and refused. Hostile crafts are malformed requests (D11): their senders are kicked after five, so the clients rejoin a few times before their accounts are blocked. On 24 cores (load 4), 15/12/2026: at 160 per second 21,105 crafts accepted, busy p99 4.28 ms, max 11.9 ms; at 2000 per second 37,473 accepted before the packet-rate kicks, busy p99 4.39 ms, max 12.3 ms; the legitimate client was served in both.

`game-items` prints the stack requests accepted and refused, the item entities it saw and the items it picked up. Refused requests that are well-formed are answered with an error and cost nothing; hostile requests count as malformed packets toward the guard budget (D11), so their senders are kicked after a while, as they should be. The server caps item entities per chunk (`[entities]`), so item entities seen stays bounded however long the flood runs.

In the server log, look for `blocked for`, `kicked`, `dropped`, `malformed packet` and `would be kicked` lines, and for the `tick` line.

Numbers depend on the machine: note its core count and load next to any result.
