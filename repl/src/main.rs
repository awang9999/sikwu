//! An interactive terminal game (the engine's REPL demo): you play one
//! seat of a four-player Hong Kong mahjong match against three
//! **legal-command-random** AIs, hand after hand, through the `Match`
//! layer (dealer rotation, wind advance, score tracking, false-win
//! replay — FR-M1..M4).
//!
//! The AIs and you share the same contract: every move is picked from
//! (or validated against) the engine's `legal_commands` projection, so
//! what the REPL offers is exactly what `apply` will accept (F1).
//! The engine is authoritative — the REPL sends commands and renders
//! observations; it never computes game state.
//!
//! The interactive experience is an alternate-screen TUI (crossterm,
//! an ordinary dependency of this standalone binary — the engine crate
//! itself builds without any terminal dependency): the table — north
//! across the top,
//! west left, east right, you at the bottom, each seat with its score,
//! river, and melds, the event feed in the middle — redrawn whole on
//! every state change, with your hand as the selector: a row of
//! box-drawn tiles (the default `box` scheme) with an underbracket
//! under the chosen tile, moved with ←/→ and played with ⏎. Tiles can
//! also render as bracketed English labels (`--tiles english`): a
//! client-side presentation layer over the stable wire names (`1m`,
//! `5s`, `E`, …), which are never changed.
//!
//! ```sh
//! cargo run -p sikwu-repl                 # interactive: you + 3 AIs (TUI)
//! cargo run -p sikwu-repl -- --seat W     # take the West seat
//! cargo run -p sikwu-repl -- --seed 123   # different walls/AI dice
//! cargo run -p sikwu-repl -- --auto       # four AIs play a full one-East match (line mode)
//! cargo run -p sikwu-repl -- --tiles english  # bracketed labels
//! cargo run -p sikwu-repl -- --help      # list every option
//! ```
//!
//! `--auto` is deterministic: the same seed replays the identical
//! match (the same walls, the same AI dice). The seed also drives the
//! per-hand wall shuffle (Fisher–Yates over the 144 canonical tile
//! IDs, like the engine crate's `examples/sim.rs`).
//!
//! The match plays with `dealer_stays_on_draw: false` — the setting the
//! demo's match scenario and the full-game fixture pin — so a match
//! against random AIs (which draw most hands) still rotates the dealer
//! and finishes in a playable number of hands. Pass `--stay` to play
//! with the FR-R1 default (`true`) instead.
//!
//! The PRNG is inline SplitMix64 (NFR-6); the default seed is `0xC0FFEE`
//! (the sim's "table dice").

#![warn(clippy::all, clippy::perf, clippy::style, clippy::correctness)]

mod repl;
mod tiles;
mod tui;

fn main() {
    repl::run();
}
