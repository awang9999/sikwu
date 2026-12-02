# sikwu-fuzz

Fuzz targets for the sikwu engine (Epic 6, T6.2.1 part 2 — NFR-1 /
AC-9). The root crate is **not** a workspace: this directory is a
standalone package (its own workspace root) and is never touched by
the root's cargo commands (`just check` ignores it).

## Target

- **`fuzz_commands`** — one random game per fuzz input. The input's
  first 8 bytes (little-endian, zero-padded when shorter) seed the
  game: a random ruleset (the 7 configurable booleans + the ron
  payer randomized; the base stake, fan cap, spicy table, and
  false-win penalty at their defaults, `validate` asserted), a random
  wall (Fisher–Yates over the 144 canonical tile IDs), a random
  dealer and round wind, and a command stream that is 80% legal (a
  random command from the picked seat's `legal_commands` projection)
  and 20% garbage (a random `Command` variant with random seat/tile —
  most are rejected; that is the point). Assertions (a panic is a
  finding): no panic (the FR-E2 debug invariants fire inside every
  `apply`); a rejected command leaves the 4-seat `Observation`
  snapshot unchanged (FR-L5/FR-E1); a rejected *legal* command is an
  F1 contract violation; a win's (and a false win's) transfers sum to
  zero in quarter points.

## The seeded twin (the CI gate)

Building and running this crate needs a nightly toolchain +
cargo-fuzz. The CI-bar twin is **`tests/fuzz_seeded.rs`** in the root
crate: the same step loop (mirrored by design — a fuzz crate cannot
share test code), 10,000 seeded games, run by plain `cargo test` on
stable. It is part of the verification bar (`just check`); a green
run is the executable AC-9 gate.

## What a libFuzzer run adds (and what it does not)

This target is a **sanitizer-instrumented random campaign** (ASan/
UBSan/MSan — instrumentation the stable seeded twin cannot provide),
with a different seed distribution than the fixed 10k twin. It is
**not** a directed, coverage-guided explorer: the game is seeded from
the input's first 8 bytes alone, and a one-byte seed mutation
produces an unrelated game (the SplitMix64 avalanche), so libFuzzer
cannot steer mutation toward an interesting path — bytes past the
eighth are ignored. If directed mutation is ever wanted, decode the
command stream from the input bytes instead of an RNG.

## Running (nightly + cargo-fuzz)

```sh
rustup toolchain install nightly
cargo +nightly install cargo-fuzz
cargo +nightly fuzz run fuzz_commands
```

The stable toolchain type-checks the target but cannot link a fuzzer
binary — `cargo check` inside this directory is the stable-side
check:

```sh
cargo check
```

## Acceptance (T6.2.1)

Record a run of at least one minute without findings. *Status:
pending* — this environment has no nightly toolchain and no
cargo-fuzz (Arch distro rust 1.99, no rustup); the seeded twin
(`tests/fuzz_seeded.rs`) is the executable gate for now.
