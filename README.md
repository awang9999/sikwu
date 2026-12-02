# sikwu

A deterministic, command-driven engine for Hong Kong (Cantonese)
mahjong on the full 144-tile set (136 playable tiles plus 8
flower/season tiles). The crate holds the authoritative state of a
game and is driven by commands from player clients; a game is a pure
function of the ruleset, the caller-supplied wall, and the command
stream — no RNG, I/O, or threads inside the crate.

## Quickstart

```sh
cargo build                  # build
cargo test                   # unit + integration + doc tests (incl. the crate-doc mini-game)
cargo clippy --all-targets   # zero warnings (the pinned lint bar)
cargo fmt --check            # formatting
cargo run --example demo     # a scripted walkthrough of a full game
```

## Where to look

- **`docs/`** — requirements (FR-*/NFR-*, acceptance criteria,
  traceability), architecture, and the epic/story/task breakdown.
- **`examples/demo.rs`** — a scripted walkthrough: tsumo, false win,
  the exhaustion draw, claims, kongs, the match layer, and the
  read-only queries.
- **`examples/sim.rs`** — the NFR-5 sanity check: 1000 seeded random
  games driven by a legal-command AI, invariant-checked on every
  transition (`cargo run --example sim`).
- **`fuzz/`** — the cargo-fuzz command-stream target and its seeded
  10k-iteration twin (`fuzz/README.md`).
- **`testdata/`** — the golden fixtures: scoring fixtures, full game
  fixtures (event streams, terminal outcomes, final scores), and the
  serde byte-stability snapshots.
