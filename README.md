# sikwu

A deterministic, command-driven engine for Hong Kong (Cantonese)
mahjong on the full 144-tile set: 136 playable tiles (108 suited, 28
honors) plus 8 flower/season bonus tiles — with an interactive
terminal game you can play against three AIs right now.

![A match in progress in the sikwu terminal repl](docs/screenshot.png)

## Play a game

You'll need Rust (1.85 or newer). Then:

```sh
cargo run -p sikwu-repl
```

1. **Pick a seat.** The repl asks which seat (East/South/West/North)
   you want; the other three are played by AIs that choose uniformly
   from the engine's `legal_commands`, so the repl offers exactly what
   the engine will accept.
2. **Play your hand.** The table shows every seat's score, river, and
   melds, with the event feed in the middle; your hand is the
   selector — `←`/`→` to move, `⏎` to play a tile or claim, `h` for
   help, `f` for the full event log.
3. **Keep playing.** Hands run back to back through a full match:
   dealer rotation, round-wind advance, and cumulative scores are
   handled for you.

Handy options (see `--help` for the full list):

```sh
cargo run -p sikwu-repl -- --seat W          # take the West seat (E/S/W/N)
cargo run -p sikwu-repl -- --seed 123        # different walls/AI dice; same seed = same match
cargo run -p sikwu-repl -- --stay            # dealer stays on a draw (the FR-R1 default)
cargo run -p sikwu-repl -- --auto            # no human: four AIs play a full match on stdout
cargo run -p sikwu-repl -- --pace            # ~200 ms beat between the AIs' moves (default: instant)
cargo run -p sikwu-repl -- --flash           # pulses: the claim prompt + short-wall count (off by default)
cargo run -p sikwu-repl -- --tiles english   # bracketed labels instead of box-drawn tiles
```

Prefer to watch instead of play? `cargo run --example demo` runs a
scripted walkthrough of a full game, and `cargo run --example sim`
drives 1000 seeded random games with invariant checks on every
transition.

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

Scoring is Cantonese faan-based — fan minimum, cap, spicy payout
table, and payer model are house-rule configurable in `Ruleset`. The
wire format is the stable, human-readable tile names (`1m`, `5s`,
`E`, `Rd`, …); serde (JSON) sits behind the default `serde` feature,
but the crate itself never serializes.

## High-level architecture

The workspace has two crates with a hard boundary between them: the
engine is pure and terminal-free, and everything interactive lives
outside it.

```
┌─────────────────────────────────────────────────────────────┐
│                      clients (any)                          │
│   repl/ (sikwu-repl)   examples/   your own client/server   │
└──────────────┬──────────────────────────────┬───────────────┘
               │ observe(seat)                │ apply(Command)
               ▼                              ▼
┌─────────────────────────────────────────────────────────────┐
│                    sikwu (engine crate)                     │
│                                                             │
│   Match ── next_setup() ──► Engine (per hand)               │
│   scores/dealer/              │                             │
│   round-wind                  ▼                             │
│                          GameState ◄── Phase state machine  │
│                          wall, rivers, hands,               │
│                          melds, flowers, claims             │
│                              │                              │
│   scoring/ (fans → payout ───┘                              │
│   + penalties, driven only by Ruleset)                      │
└─────────────────────────────────────────────────────────────┘
```

- **`Engine` is per-hand.** `Engine::begin_hand(HandSetup)` deals a
  caller-supplied wall; `apply(cmd)` validates and applies one command,
  returning the events it caused; `observe(seat)` projects the state
  for one seat; `legal_commands(seat)` is the full command surface;
  `tenpai(seat)` reports which tiles would complete a hand.
- **`Match` is per-game.** `session.rs` owns what survives across
  hands — cumulative scores, dealer, prevailing round wind — and
  builds the next `HandSetup` for each hand.
- **`Phase` is the state machine.** `phase.rs` models the hand's
  lifecycle: dealing, turns (draw/discard), open claims (chow/pung/
  kong/rob-the-kong/win), flowers, and the terminal `Outcome`.
- **Scoring is pluggable.** `scoring/` decomposes a winning hand into
  fans (`decompose.rs`, `fans.rs`), pays out per the configured table
  (`payout.rs`), and applies penalties (`penalties.rs`). Every
  configurable rule is a field of `Ruleset` (`rules.rs`) with a
  documented default — no variant behavior is hard-coded.

Module map (`src/`):

| Module | Role |
|--------|------|
| `tile.rs` | tile kinds, physical IDs, wire names (`1m`…`Rd`) |
| `wall.rs` | the 144-tile wall, draws, replacements, short-wall bookkeeping |
| `hand.rs` | concealed hands and the `Seat` primitive |
| `meld.rs` | exposed melds (chow/pung/kong) and flowers |
| `phase.rs` | the hand's state machine + public phase projection |
| `rules.rs` | `Ruleset`: every house rule, with defaults + validation |
| `scoring/` | fan decomposition, payout tables, penalties |
| `state.rs` | `GameState`: the authoritative board + invariants |
| `session.rs` | `Match`: the cross-hand layer |
| `engine.rs` | `Engine`: `begin_hand` / `apply` / `observe` / queries |
| `command.rs`, `event.rs`, `observation.rs` | the wire types |
| `deal.rs` | dealing + flower/season assignment |

**Determinism by construction.** The engine never generates
randomness: the wall arrives pre-shuffled, and a game is fully
determined by (ruleset, wall, command stream). That makes replays,
golden fixtures, and fuzzing first-class. The verification stack:
unit tests per module, golden fixtures under `testdata/` (seeded deal
+ scripted commands → expected events, fans, payouts, and serde
byte-stability snapshots), a 1000-game invariant sweep
(`examples/sim.rs`), and a cargo-fuzz command-stream target
(`fuzz/`).

## Using the engine as a library

```rust
use sikwu::engine::{Engine, HandSetup};
use sikwu::rules::Ruleset;
use sikwu::scoring::payout::Points;

// A game is a pure function of (ruleset, wall, command stream):
// build the wall OUTSIDE the engine (any shuffle you like).
let setup = HandSetup {
    rules: Ruleset::default(),
    round_wind: sikwu::tile::Honor::East,
    dealer: sikwu::hand::Seat::East,
    wall,                                   // [TileId; 144]
    scores: [Points::new(0); 4],
};
let (mut engine, _deal_events) = Engine::begin_hand(setup).unwrap();

loop {
    let obs = engine.observe(seat);        // this seat's view only
    let Some(cmd) = decide(&obs) else { break };
    let events = engine.apply(cmd).unwrap(); // validated + applied
}
```

The crate's doc tests replay a committed golden fixture through
exactly this public API end to end.

## Features

- Full 144-tile Cantonese set: suits, honors, flowers/seasons,
  replacement tiles, short-wall handling.
- Complete command surface: discard, chow, pung, kong (incl.
  rob-the-kong), tsumo/ron, pass — with claim staging and priority.
- Cantonese faan scoring: fan decomposition, fan minimum, cap, spicy
  payout tables, payer models, penalties — all house-rule
  configurable via `Ruleset`.
- Match layer: dealer rotation, round-wind advance, cumulative
  scores, false-win replay.
- Information hiding by API design: `observe(seat)` cannot see other
  hands.
- Deterministic and replayable: injectable wall, no RNG/I/O/threads in
  the crate; golden fixtures + fuzz + 1000-game invariant sweep.
- An interactive terminal game (`sikwu-repl`): you vs. three
  legal-command AIs, box-drawn tiles, claim prompts, event feed.

## Where to look

- **`docs/`** — requirements (FR-*/NFR-*, acceptance criteria,
  traceability), [architecture](docs/architecture.md), and the
  epic/story/task breakdown.
- **`examples/demo.rs`** — a scripted walkthrough: tsumo, false win,
  the exhaustion draw, claims, kongs, the match layer, and the
  read-only queries.
- **`repl/`** (`sikwu-repl`) — the interactive table, as described in
  [Play a game](#play-a-game): you against three legal-command AIs
  through the `Match` layer. The match runs with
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

## Development

```sh
just check   # build + test + clippy (zero warnings) + fmt + docs
```

## License

MIT — see [LICENSE](LICENSE).
