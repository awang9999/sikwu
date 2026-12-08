# sikwu

A deterministic, command-driven engine for Hong Kong (Cantonese)
mahjong on the full 144-tile set: 136 playable tiles (108 suited, 28
honors) plus 8 flower/season bonus tiles.

## What it is

`sikwu` is the authoritative state of a mahjong game, driven by
commands from player clients. Each client loops between two calls:

1. **Observe** — `engine.observe(seat)` returns that seat's view: its
   own hand, every river, meld, and flower on the table, the scores,
   and the `legal_commands` it may send right now. Other players'
   hands are hidden by the API itself, not by convention.
2. **Command** — the client sends a move (discard, chow, pung, kong,
   tsumo/ron, pass). The engine validates it against `legal_commands`
   and applies it, emitting the events that describe what happened.

A game is a **pure function** of three inputs: the ruleset, the
caller-supplied 144-tile wall, and the command stream. There is no RNG,
I/O, or threads inside the crate — all randomness (dice, shuffles)
happens outside, so every match is exactly replayable and testable;
golden fixtures in `testdata/` pin the behavior.

On top of single hands, the `Match` layer runs a full match: dealer
rotation, round-wind advance, score tracking, and false-win replay.
Scoring is Cantonese faan-based — fan minimum, cap, spicy payout
table, and payer model are house-rule configurable in `Ruleset`. The
wire format is the stable, human-readable tile names (`1m`, `5s`,
`E`, `Rd`, …); serde (JSON) sits behind the default `serde` feature,
but the crate itself never serializes.

## Quickstart

```sh
cargo build                  # build
cargo test                   # unit + integration + doc tests (incl. the crate-doc mini-game)
cargo clippy --all-targets   # zero warnings (the pinned lint bar)
cargo fmt --check            # formatting
cargo run --example demo     # a scripted walkthrough of a full game
cargo run -p sikwu-repl      # play a match yourself (you + three legal-command AIs)
```

## Play a match: the REPL

The `repl/` crate (`sikwu-repl`) is an interactive terminal game: you
play one seat of a four-player match against three AIs that pick
uniformly from the engine's `legal_commands` — so what the REPL offers
is exactly what the engine will accept. It is a standalone workspace
crate (its `crossterm` dependency never touches the engine), so no
feature flag is needed:

```sh
cargo run -p sikwu-repl          # interactive: pick a seat, play hand after hand
just repl                        # via the justfile (extra args pass through)
```

The table shows every seat's score, river, and melds with the event
feed in the middle; your hand is the selector — ←/→ to move, ⏎ to
play, `h` for help, `f` for the full event log. Useful options (see
`--help` for the full list):

```sh
cargo run -p sikwu-repl -- --seat W          # take the West seat (E/S/W/N)
cargo run -p sikwu-repl -- --seed 123        # different walls/AI dice; same seed = same match
cargo run -p sikwu-repl -- --stay            # dealer stays on a draw (the FR-R1 default)
cargo run -p sikwu-repl -- --auto            # no human: four AIs play a full match on stdout
cargo run -p sikwu-repl -- --instant         # no pause between the AIs' moves
cargo run -p sikwu-repl -- --flash           # pulses: the claim prompt + short-wall count (off by default)
cargo run -p sikwu-repl -- --tiles english   # bracketed labels instead of box-drawn tiles
```

## Where to look

- **`docs/`** — requirements (FR-*/NFR-*, acceptance criteria,
  traceability), architecture, and the epic/story/task breakdown.
- **`examples/demo.rs`** — a scripted walkthrough: tsumo, false win,
  the exhaustion draw, claims, kongs, the match layer, and the
  read-only queries.
- **`repl/`** (`sikwu-repl`) — the interactive table, as described in
  [Play a match](#play-a-match-the-repl): you against three
  legal-command AIs through the `Match` layer. The match runs with
  `dealer_stays_on_draw: false` (pass `--stay` for the FR-R1
  default).
- **`examples/sim.rs`** — the NFR-5 sanity check: 1000 seeded random
  games driven by a legal-command AI, invariant-checked on every
  transition (`cargo run --example sim`).
- **`fuzz/`** — the cargo-fuzz command-stream target and its seeded
  10k-iteration twin (`fuzz/README.md`).
- **`testdata/`** — the golden fixtures: scoring fixtures, full game
  fixtures (event streams, terminal outcomes, final scores), and the
  serde byte-stability snapshots.
