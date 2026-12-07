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
cargo run -p sikwu-repl      # play a match yourself (you + three legal-command AIs)
```

## Where to look

- **`docs/`** — requirements (FR-*/NFR-*, acceptance criteria,
  traceability), architecture, and the epic/story/task breakdown.
- **`examples/demo.rs`** — a scripted walkthrough: tsumo, false win,
  the exhaustion draw, claims, kongs, the match layer, and the
  read-only queries.
- **`repl/`** (`sikwu-repl`) — the interactive table, its own
  workspace crate (a standalone binary, so its `crossterm` dependency
  never touches the engine — `cargo run -p sikwu-repl`, no feature
  flag): you play one seat against three legal-command AIs, hand
  after hand, through the `Match` layer (dealer rotation, wind
  advance, scores, false-win replay). Every move is offered from
  `legal_commands`; the engine is authoritative. The match runs with
  `dealer_stays_on_draw: false` (pass `--stay` for the FR-R1
  default); `--auto` plays a full match of AIs deterministically;
  `--seed N` seeds the walls and the AI dice; `--help` lists every
  option.
- **`examples/sim.rs`** — the NFR-5 sanity check: 1000 seeded random
  games driven by a legal-command AI, invariant-checked on every
  transition (`cargo run --example sim`).
- **`fuzz/`** — the cargo-fuzz command-stream target and its seeded
  10k-iteration twin (`fuzz/README.md`).
- **`testdata/`** — the golden fixtures: scoring fixtures, full game
  fixtures (event streams, terminal outcomes, final scores), and the
  serde byte-stability snapshots.
