# Unsafe code inventory

Lesslands crates contain no `unsafe` code: every crate root has `#![forbid(unsafe_code)]`, and `tools/verify.sh` fails if one does not.

Some dependencies do use `unsafe` (async runtime, compression, cryptography, WebAssembly runtime). Each one is listed here with the reason it is accepted and what would let us drop it. The gate compares this list with the dependency tree.

The fuzz harness under `fuzz/` is not part of the server and is exempt: `libfuzzer-sys` needs an exported entry point, which Rust counts as unsafe.

| Crate | Used for | Why `unsafe` is accepted | Exit criterion |
|---|---|---|---|
| `getrandom` 0.4.4 | OS random source: NetherNet identity key and ICE credentials (`net`) | System calls and `MaybeUninit` buffers (`getrandom(2)` on Linux, `ProcessPrng` on Windows) | `std` gains a stable OS RNG API |
| `libc` 0.2.191 | Linux backend of `getrandom` | FFI declarations to the C library that `std` already links | None; it is the libc boundary |
| `r-efi` 7.2.0 | UEFI backend of `getrandom`; in the lock file, never built for Linux or Windows | UEFI FFI bindings | Leaves the lock file if `getrandom` stops listing it |
| `cpufeatures` 0.3.2 | Runtime CPU detection for `sha2` | CPUID and `getauxval` | Upstream moves to `std` feature detection |
| `sha2` 0.11.3 | SHA-384 inside ES384 signing (`p384`) | SHA-NI, AVX2 and NEON backends | `--cfg sha2_backend="soft"` if the v0 benchmark allows; upstream safe `#[target_feature]` calls |
| `crypto-bigint` 0.7.12 | Field and scalar arithmetic for P-384 | Pointer casts for `Odd`/`NonZero` wrappers, limb reinterpretation | Review on each bump |
| `elliptic-curve` 0.14.3 | P-384 keys, points, PKCS#8 and SEC1 encoding | Unchecked constructors of `NonZeroScalar`/`NonIdentity` after validation | Review on each bump |
| `hybrid-array` 0.4.16 | Fixed-size arrays across RustCrypto | `MaybeUninit` initialisation and slice reinterpretation | Review on each bump |
| `block-buffer` 0.12.2 | Block buffering in `sha2` | Unchecked buffer positions | Review on each bump |
| `cmov` 0.5.4 | Constant-time selection in `crypto-bigint` | Inline assembly for `cmov`/`csel` | None; constant time is the point |
| `subtle` 2.6.1 | Constant-time comparisons in RustCrypto | Optimisation barrier | None; constant time is the point |
| `zeroize` 1.9.2 | Wipes the private key from memory | Volatile writes and compiler fences | None; it is the point |
| `der` 0.8.3 | DER encoding of PKCS#8 and SubjectPublicKeyInfo | `from_utf8_unchecked` on validated strings | Review on each bump |
| `const-oid` 0.10.3 | Object identifiers in PKCS#8 | One `from_utf8_unchecked` on validated input | Review on each bump |
| `pem-rfc7468` 1.0.0 | PEM armour of the identity key file | One `from_utf8_unchecked` on encoder output | Review on each bump |
| `base64ct` 1.8.3 | Base64 for JWT, JWS and `a=identity` (`net`), PEM bodies | `from_utf8_unchecked` on encoder output | Review on each bump |
| `base16ct` 1.0.0 | Hex in `elliptic-curve` and `sec1` | `from_utf8_unchecked` on encoder output | Review on each bump |
| `num-traits` 0.2.19 | Numeric traits in `crypto-bigint` | One `to_int_unchecked` float cast in code we never call | Review on each bump |
| `proc-macro2` 1.0.107 | In the lock file only, through the inactive `serdect` dependency of `crypto-bigint` (`rsa`); never built | `ptr::read` and unchecked literal constructors | Leaves the lock file if `crypto-bigint` drops its weak `serdect?/alloc` feature or Cargo stops locking inactive weak dependencies |
| `serde` 1.0.230 | Same: lock file only, never built | `from_utf8_unchecked` in formatting helpers | Same as `proc-macro2` |
| `serde_core` 1.0.230 | Same: lock file only, never built | `from_utf8_unchecked` in formatting helpers | Same as `proc-macro2` |
| `syn` 3.0.10 | Same: lock file only, never built | Raw-pointer cursor over the token buffer, one lifetime `transmute` | Same as `proc-macro2` |
| `unicode-ident` 1.0.27 | Same: lock file only, never built | Unchecked table lookups | Same as `proc-macro2` |
