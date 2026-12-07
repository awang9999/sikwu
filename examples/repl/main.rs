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
//! behind the `repl-ui` feature, so the engine crate itself builds
//! without any terminal dependency): the table — north across the top,
//! west left, east right, you at the bottom, each seat with its score,
//! river, and melds, the event feed in the middle — redrawn whole on
//! every state change, with your hand as the selector: a row of
//! box-drawn tiles (the default `box` scheme) with an underbracket
//! under the chosen tile, moved with ←/→ and played with ⏎. Tiles can
//! also render as the Unicode Mahjong Tiles 🀀–🀩 (`--tiles emoji`) or
//! bracketed English labels (`--tiles english`): a client-side
//! presentation layer over the stable wire names (`1m`, `5s`, `E`, …),
//! which are never changed.
//!
//! ```sh
//! cargo run --example repl --features repl-ui                 # interactive: you + 3 AIs (TUI)
//! cargo run --example repl --features repl-ui -- --seat W     # take the West seat
//! cargo run --example repl --features repl-ui -- --seed 123   # different walls/AI dice
//! cargo run --example repl --features repl-ui -- --auto       # four AIs play a full one-East match (line mode)
//! cargo run --example repl --features repl-ui -- --tiles emoji    # the 🀀–🀩 tile pictures
//! cargo run --example repl --features repl-ui -- --tiles english  # bracketed labels
//! cargo run --example repl --features repl-ui -- --help      # list every option
//! ```
//!
//! `--auto` is deterministic: the same seed replays the identical
//! match (the same walls, the same AI dice). The seed also drives the
//! per-hand wall shuffle (Fisher–Yates over the 144 canonical tile
//! IDs, like `examples/sim.rs`).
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

#[cfg(feature = "repl-ui")]
mod repl;
#[cfg(feature = "repl-ui")]
mod tiles;
#[cfg(feature = "repl-ui")]
mod tui;

#[cfg(feature = "repl-ui")]
fn main() {
    repl::run();
}

#[cfg(not(feature = "repl-ui"))]
fn main() {
    eprintln!(
        "the repl example renders with the `repl-ui` feature (crossterm):\n\
         \n  \
         cargo run --example repl --features repl-ui"
    );
    std::process::exit(2);
}
