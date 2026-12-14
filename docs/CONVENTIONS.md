# Conventions

For humans and agents. Code rules are in [CONTRIBUTING.md](../CONTRIBUTING.md); this file covers how work is organized.

## Scope
- Do what the task asks. No refactor, rename or reformat outside it.
- A change to a frozen contract (see ARCHITECTURE.md) is a written request to the integrator, not a direct edit.

## Quality
- No comments, except the reason behind something non-obvious.
- No `unwrap`, `expect` or unchecked indexing on untrusted data; clippy enforces it in input-facing crates.
- Errors are typed per crate (`thiserror`), never swallowed.

## Plugin API
- Every addition to the plugin API records its Altay and PowerNukkitX counterparts, or the lack of one, in `docs/TRANSLATOR.md` (D16).

## Tests
- Unit tests next to the code. Decoders: property tests (no panic on arbitrary input, round trip), plus a fuzz target under `fuzz/` (D31).
- Captured client sessions used as test data are anonymized (no XUID, no name, no IP).
- Work spread over threads whose result must not depend on scheduling (chunk generation, D36) has a property test comparing 1 thread with N threads and shuffled request orders.

## Builds and machine
- `CARGO_BUILD_JOBS=12` by default on the maintainer's machine (24 threads).
- Disk is limited: at most two worktrees at once, removed after merge (`git worktree remove`, `git worktree prune`).
- Never run `cargo clean` on another worktree's `target/`.

## Git
- Main branch: `main`. Work branches: `<area>/<topic>`.
- Agents do not merge into `main`; the integrator merges one branch at a time and runs the gate after each merge.
- Commit messages: English, imperative, `<area>: <what>`.
