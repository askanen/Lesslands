# Contributing to Lesslands

Lesslands is a Minecraft Bedrock server written in Rust. Its priorities, in order: security, performance, vanilla fidelity. When two of them conflict, the higher one wins. The binding design decisions live in [docs/DECISIONS.md](docs/DECISIONS.md); read it before proposing a structural change.

## Before you start

- Bugs and features go through an issue first, so nobody writes a patch that gets refused for design reasons.
- Security issues never go in public issues. See [SECURITY.md](SECURITY.md).
- Small pull requests get merged. One topic per pull request.

## Setup

Requirements: the stable Rust toolchain pinned in `rust-toolchain.toml`, on Linux or Windows (x86_64).

```sh
git clone https://github.com/askanen/Lesslands.git
cd Lesslands
tools/verify.sh quick
```

`tools/verify.sh quick` runs before every commit. `tools/verify.sh full` runs before a pull request is merged; CI runs it too.

## Rules for code

- **No `unsafe`.** Every crate of the workspace has `#![forbid(unsafe_code)]`. A dependency that uses `unsafe` must be listed in [UNSAFE.md](UNSAFE.md) with the reason it is accepted. The gate fails otherwise.
- **Every byte from the network, a world file or a plugin is hostile.** Decode with explicit bounds (lengths, counts, nesting depth), return an error, never panic. No `unwrap`, `expect` or indexing on untrusted data.
- **Parsers get a fuzz target** under `fuzz/` in the same pull request.
- **The server is authoritative.** A client packet is a request; the server decides the outcome.
- **No comments that restate the code.** A comment is allowed only to explain a non-obvious reason: a protocol quirk, a workaround for a precise client bug, a subtle invariant. Clear names do the rest.
- No new dependency without a line in [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md): what it does, its license (must be compatible with AGPL-3.0), whether it contains `unsafe`.
- Hot paths (tick, chunk sending, packet decoding) need a benchmark before and after a change that claims a speed-up.

## Use of AI

- **AI-assisted is fine.** Using an assistant to explore the code, draft a function you then understand and rework, or check your English is accepted.
- **Fully AI-generated is not.** Issues, pull requests or code produced by an AI and submitted as-is will be closed. You must understand and be able to defend every line you submit.
- **Say it.** Issues and pull requests state whether AI was used and for what. The templates ask for it.
- **Discussions and the wiki are human-only.** No AI-written content there, assisted or not.

## Commits and pull requests

- Commit messages in English, imperative, short: `protocol: bound subchunk request count`.
- The pull request says what changed, why, and how it was tested.
- Keep the diff to the topic. Unrelated reformatting or renaming goes in its own pull request.

## Issue labels

| Label | Meaning |
|---|---|
| `type: bug` | Something does not work as documented |
| `type: feature` | New capability |
| `type: perf` | Performance problem or improvement, with measurements |
| `type: security` | Hardening; vulnerabilities go through SECURITY.md instead |
| `area: *` | Part of the server affected (network, protocol, world, entities, redstone, anticheat, plugins, translator, panel, packaging) |
| `status: *` | Triage state |
| `good first issue` | Small, well-scoped, mentored |

## License

Lesslands is licensed under the GNU AGPL, version 3 or (at your option) any later version. By contributing, you agree that your contribution is released under the same terms. Plugins that only talk to the server through the plugin interface are separate works and keep their authors' license; see [docs/DECISIONS.md](docs/DECISIONS.md).

## Conduct

Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).
