# Unsafe code inventory

Lesslands crates contain no `unsafe` code: every crate root has `#![forbid(unsafe_code)]`, and `tools/verify.sh` fails if one does not.

Some dependencies do use `unsafe` (async runtime, compression, cryptography, WebAssembly runtime). Each one is listed here with the reason it is accepted and what would let us drop it. The gate compares this list with the dependency tree.

The fuzz harness under `fuzz/` is not part of the server and is exempt: `libfuzzer-sys` needs an exported entry point, which Rust counts as unsafe.

| Crate | Used for | Why `unsafe` is accepted | Exit criterion |
|---|---|---|---|
