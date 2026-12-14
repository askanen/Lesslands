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
| `proc-macro2` 1.0.107 | Build time only: proc macros of `serde_derive`, `tracing-attributes` and `curve25519-dalek-derive` (WebRTC stack) | `ptr::read` and unchecked literal constructors | Runs in the compiler, never in the server; leaves if the WebRTC stack drops its derive macros |
| `serde` 1.0.230 | Derived (de)serialisation of `str0m` config and stats types; we never serialise them | `from_utf8_unchecked` in formatting helpers | Leaves if `str0m` makes `serde` optional |
| `serde_core` 1.0.230 | Core traits of `serde`, same use | `from_utf8_unchecked` in formatting helpers | Same as `serde` |
| `syn` 2.0.119, 3.0.10 | 2.x: build time only, parser of the proc macros listed under `proc-macro2`; 3.x: lock file only, through the inactive `serdect` dependency of `crypto-bigint` (`rsa`) | Raw-pointer cursor over the token buffer, one lifetime `transmute` | Same as `proc-macro2`; 3.x leaves the lock file if `crypto-bigint` drops its weak `serdect?/alloc` feature |
| `unicode-ident` 1.0.27 | Build time only, identifier tables of `proc-macro2` | Unchecked table lookups | Same as `proc-macro2` |
| `str0m` 0.26.0 (git `c445902`) | Sans-I/O WebRTC peer: ICE, DTLS, SCTP and data channels for NetherNet (`net`) | None in the crate we build: the gate scans the whole git checkout and sees the FFI of the `apple-crypto` backend, which is never built here | Gate scans per package source directory |
| `dimpl` 0.9.0 (git `2123bfa`) | DTLS 1.2/1.3 for `str0m`, and our self-signed DTLS certificate (`net`) | None in the library: the gate matches a commented-out `unsafe` block in its OpenSSL interop tests | Same as `str0m` |
| `tokio` 1.54.2 | Async runtime of the single I/O loop in `net::runtime` (UDP socket, signalling listener, bounded channels) | Task scheduler, intrusive lists, waker vtables, raw socket I/O | None; standard runtime, audited widely |
| `mio` 1.2.6 | Readiness I/O under `tokio` | `epoll`/IOCP system calls | None; it is the OS boundary |
| `socket2` 0.6.7 | Socket creation and options under `tokio` | `libc`/WinSock calls | None; it is the OS boundary |
| `signal-hook-registry` 1.4.9 | Unix signal handlers behind `tokio::signal` (SIGINT, SIGTERM shut the `server` down cleanly) | `sigaction` registration and an async-signal-safe handler table | None; it is the OS boundary |
| `errno` 0.3.15 | `errno` access for `signal-hook-registry` | FFI to the C library errno location and `strerror_r` | None; it is the OS boundary |
| `pin-project-lite` 0.2.19 | Pin projections in `tokio` and `tracing` | Generated pin projection code | None; sound by construction |
| `windows-sys` 0.61.2 | Windows backend of `mio`, `socket2`, `tokio`; never built on Linux | Win32 FFI declarations | None; it is the Windows boundary |
| `wasi` 0.11.1 | WASI backend of `mio`; in the lock file, never built for Linux or Windows | WASI FFI bindings | Leaves the lock file if `mio` stops listing it |
| `bytes` 1.12.2 | Byte buffers in `sctp-proto`, `combine` and `tokio` | Shared buffer refcounting, uninitialised spare capacity | Review on each bump |
| `slab` 0.4.12 | Association and stream storage in `sctp-proto` | Unchecked slot access after bounds checks | Review on each bump |
| `arrayvec` 0.7.9 | Fixed-capacity vectors in `str0m` and `dimpl` | Manual length management over `MaybeUninit` storage | Review on each bump |
| `combine` 4.6.10 | SDP parser inside `str0m` (we parse SDP ourselves and never call it) | Buffer advance and stream reinterpretation | Leaves if `str0m` splits its SDP module out |
| `nom` 8.0.0 | DTLS record and handshake parsing in `dimpl` | Unchecked slicing after length checks | Review on each bump |
| `memchr` 2.8.4 | Byte search in `combine`, `nom`, `str0m` | SIMD search kernels | None; SIMD is the point |
| `once_cell` 1.21.4 | Lazy statics in `dimpl` | Racy initialisation primitives | `std::sync::OnceLock` upstream |
| `log` 0.4.35 | Logging facade in `dimpl`, `sctp-proto`; no logger installed | Global logger pointer, level transmute | None; logs are discarded |
| `tracing` 0.1.44 | Tracing facade in `str0m`; no subscriber installed | Span guards, `from_utf8_unchecked` | None; spans are discarded |
| `tracing-core` 0.1.37 | Core of `tracing` | Dispatcher downcasts, global dispatcher | Same as `tracing` |
| `tracing-attributes` 0.1.32 | Build time only, `#[instrument]` macro of `tracing` | Only in its own tests | Same as `proc-macro2` |
| `time` 0.3.55 | Certificate validity dates in `rcgen`/`dimpl`, timestamps in `str0m` | Unchecked constructors after range checks | Review on each bump |
| `deranged` 0.5.9 | Ranged integers in `time` | Unchecked constructors after range checks | Review on each bump |
| `powerfmt` 0.2.1 | Formatting helpers in `time` | `MaybeUninit` buffers | Review on each bump |
| `time-macros` 0.2.32 | In the lock file only (`time` macros feature off); never built | Unchecked constructors in generated code | Leaves the lock file if `time` stops listing it |
| `rustls-pki-types` 1.16.0 | Key and certificate types in `rcgen` (certificate encoding only, no TLS) | One `transmute` of an IPv6 address, one `from_utf8_unchecked` | Review on each bump |
| `flagset` 0.4.7 | Bit flags in `der` (X.509 encoding) | One unchecked constructor | Review on each bump |
| `bit-vec` 0.9.1 | In the lock file only, optional dependency of `yasna` (`rcgen`); never built | Unchecked bit access | Leaves the lock file if `yasna` drops it |
| `aes` 0.9.4 | AES-GCM for DTLS records (`dimpl`); SRTP ciphers of `str0m-rust-crypto`, unused without media | AES-NI and ARMv8 intrinsics | Upstream safe `#[target_feature]` calls |
| `polyval` 0.7.3 | GHASH for AES-GCM | CLMUL intrinsics | Same as `aes` |
| `chacha20` 0.10.2 | ChaCha20-Poly1305 DTLS suites and the `rand` generator in `dimpl` | SIMD backends | Same as `aes` |
| `poly1305` 0.9.1 | ChaCha20-Poly1305 | AVX2 backend | Same as `aes` |
| `inout` 0.2.6 | In-place buffers for RustCrypto ciphers | Raw in/out pointer pairs | Review on each bump |
| `sha1` 0.11.0 | STUN `MESSAGE-INTEGRITY` (HMAC-SHA1) in `str0m-rust-crypto` | SHA-NI and ARMv8 backends | Same as `aes` |
| `keccak` 0.2.3 | SHA-3/SHAKE for ML-KEM in `dimpl` | Optimised permutation backends | Same as `aes` |
| `sponge-cursor` 0.1.0 | Sponge buffering for `sha3`/`shake` | Array reinterpretation, one `unreachable_unchecked` | Review on each bump |
| `ml-kem` 0.3.8 | Post-quantum hybrid key exchange offered by `dimpl` in DTLS 1.3 | NEON intrinsics, array `transmute` | Leaves if `dimpl` makes it optional |
| `curve25519-dalek` 5.1.0 | X25519 key exchange in DTLS (`x25519-dalek`, `dimpl`) | AVX2/AVX-512 IFMA backends | None; SIMD is the point |
| `curve25519-dalek-derive` 0.1.1 | Build time only, target-feature macro of `curve25519-dalek` | Generates `unsafe fn` wrappers for `#[target_feature]` | Same as `proc-macro2` |
| `rand` 0.10.5 | `dimpl` RNG wrapper; the seeded `StdRng` path is only enabled by `str0m`'s `_internal_test_exports` feature, which we never turn on | Thread-local generator access, buffer `transmute` | Review on each bump |
| `semver` 1.0.28 | Build time only, `rustc_version` in the build script of `curve25519-dalek` | Packed small-string representation | Same as `proc-macro2` |
| `serde_json` 1.0.157 | Dev-dependency only: JSON oracle and vector reader in the differential tests (`net`, `auth`, `proto`, `sim`, `worldgen`); never in a server build | `RawValue` transmutes, unchecked UTF-8 on validated input | Tests only; review on each bump |
| `itoa` 1.0.19 | Dev-dependency only: integer formatting in `serde_json` | Writes digits into `MaybeUninit` buffers | Same as `serde_json` |
| `zmij` 1.0.23 | Dev-dependency only: float formatting in `serde_json` | SIMD digit generation, `MaybeUninit` buffers | Same as `serde_json` |
| `httparse` 1.10.1 | Dev-dependency only: HTTP request oracle in the `net` differential tests; never in a server build | SSE4.2/AVX2/NEON scanning, unchecked buffer cursor | Tests only; review on each bump |
| `proptest` 1.12.0 | Dev-only: property tests of every decoder (`dev-dependencies` of `proto`, `net`, `auth`, `world`, `sim`, `guard`, `storage`); never in the server binary | Test-runner RNG state and scoped panic hook (raw pointer to the previous hook) | Review on each bump; dev-only |
| `bitflags` 2.13.2 | Dev-only: flag types in `proptest` | `unsafe impl` of the optional `bytemuck` traits, never enabled here | Same as `proptest` |
| `core_detect` 1.0.0 | Dev-only: CPU feature detection for `proptest` hardware RNG paths | `cpuid` and `xgetbv` intrinsics | Same as `proptest` |
| `unarray` 0.1.4 | Dev-only: fixed-size array strategies in `proptest` | `MaybeUninit` initialisation of arrays | Same as `proptest` |
| `rayon-core` 1.13.0 | Dedicated chunk generation pool of `worldgen` | Work-stealing scheduler: job pointers erased to `JobRef`, latches, thread-local registry access | None; standard thread pool, audited widely |
| `crossbeam-deque` 0.8.8 | Work-stealing deques under `rayon-core` | Lock-free deque buffers, `MaybeUninit` slots | None; it is the concurrency primitive |
| `crossbeam-epoch` 0.9.21 | Epoch-based memory reclamation for `crossbeam-deque` | Atomic pointers, deferred destruction | None; it is the concurrency primitive |
| `crossbeam-utils` 0.8.23 | `CachePadded`, `Backoff`, atomics for `rayon-core` and `crossbeam-deque` | `AtomicCell` fallback locks, `UnsafeCell` wrappers | None; it is the concurrency primitive |
