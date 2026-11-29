//! sikwu is a deterministic, command-driven engine for Hong Kong
//! (Cantonese) mahjong on the full 144-tile set (136 playable tiles plus
//! 8 flower/season bonus tiles). It holds the authoritative state of a
//! game and is driven by commands from player clients; a game is a pure
//! function of the ruleset, the caller-supplied wall, and the command
//! stream — no RNG, I/O, or threads inside the crate. The high-level
//! design lives in <https://github.com/awang9999/sikwu/blob/main/docs/architecture.md>.
#![warn(
    missing_docs,
    clippy::all,
    clippy::perf,
    clippy::style,
    clippy::correctness
)]
#![deny(unsafe_code)]

pub mod command;
pub mod deal;
pub mod engine;
pub mod event;
pub mod hand;
pub mod meld;
pub mod observation;
pub mod phase;
pub mod rules;
pub mod scoring;
pub mod session;
pub mod state;
pub mod tile;
pub mod wall;

pub use session::Match;
