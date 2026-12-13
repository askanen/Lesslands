# Lesslands

A Minecraft Bedrock server written from scratch in Rust, built for security first and performance second.

> Status: early design. Nothing playable yet. See the [roadmap](docs/ROADMAP.md).

## What it aims to do

- **Memory-safe all the way down.** Every Lesslands crate forbids `unsafe`. The few dependencies that need it are listed in [UNSAFE.md](UNSAFE.md).
- **Hostile input stays harmless.** Malformed packets are dropped silently; an IP that keeps sending them is ignored for a few minutes. Players who flood the server with requests are rolled back, then kicked.
- **Server-authoritative gameplay.** Movement, combat, inventory and block breaking are decided by the server. Built-in checks catch excessive reach, anti-knockback, forged items and crash payloads.
- **Lag-proof by design.** Worlds are split into regions that tick in parallel on all cores. Redstone and entity counts are budgeted per chunk, so lag machines hit a ceiling instead of the whole server.
- **Steady connections.** Players with repeated latency spikes above 500 ms are disconnected instead of dragging everyone else.
- **Sandboxed plugins.** Plugins are WebAssembly components with memory and CPU limits. A buggy or malicious plugin cannot stall the tick or touch the disk.
- **Plugin migration.** A translator for Altay and PowerNukkitX plugins is planned.
- **Easy hosting.** Official Pterodactyl and Pelican egg, plus an optional built-in web panel (console, files, plugins, resource usage).

Supported clients: the latest Bedrock release (currently 1.26.70), over RakNet, and later NetherNet. Linux and Windows.

## Building

```sh
git clone https://github.com/askanen/Lesslands.git
cd Lesslands
cargo build --release
```

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) and the [design decisions](docs/DECISIONS.md). Report vulnerabilities privately, as described in [SECURITY.md](SECURITY.md).

## License

Lesslands is free software: you can redistribute it and/or modify it under the terms of the [GNU Affero General Public License](LICENSE) as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version.

Plugins are separate works and keep their own license.
