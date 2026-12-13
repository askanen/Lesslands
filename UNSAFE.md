# Unsafe code inventory

Lesslands crates contain no `unsafe` code: every crate root has `#![forbid(unsafe_code)]`, and `tools/verify.sh` fails if one does not.

Some dependencies do use `unsafe` (async runtime, compression, cryptography, WebAssembly runtime). Each one is listed here with the reason it is accepted and what would let us drop it. The gate compares this list with the dependency tree.

| Crate | Used for | Why `unsafe` is accepted | Exit criterion |
|---|---|---|---|
