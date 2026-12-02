//! sikwu is a deterministic, command-driven engine for Hong Kong
//! (Cantonese) mahjong on the full 144-tile set (136 playable tiles
//! plus 8 flower/season bonus tiles). It holds the authoritative
//! state of a game and is driven by commands from player clients; a
//! game is a pure function of the ruleset, the caller-supplied wall,
//! and the command stream — no RNG, I/O, or threads inside the crate.
//! The high-level design lives in
//! <https://github.com/awang9999/sikwu/blob/main/docs/architecture.md>.
//!
//! ## A mini-game, end to end
//!
//! The committed fixture `testdata/game/four-fan-tsumo/` replayed
//! through the public API only (NFR-8). The doctest reads the
//! fixture's JSON with `serde_json` (a dev-dependency, which doctests
//! see) and deserializes the serde-derived wire types, so it requires
//! the default `serde` feature (`cargo test --doc` with the default
//! features; `--no-default-features --doc` cannot compile it — the
//! *library* itself still builds and passes without serde). It
//! assigns the 144 wall names canonical copies in
//! first-appearance order (the fixture names kinds, not physical
//! copies — the same rule `tests/fixture_harness.rs` applies), and
//! drives the command stream to its terminal outcome: East tsumos
//! with exactly four fans — seat wind, red dragon, self-drawn,
//! concealed hand — and the tsumo split pays +24 / -8 / -8 / -8.
//!
//! ```
//! use std::str::FromStr;
//!
//! use sikwu::command::Command;
//! use sikwu::engine::{Engine, HandSetup};
//! use sikwu::hand::Seat;
//! use sikwu::phase::{Outcome, Phase};
//! use sikwu::rules::Ruleset;
//! use sikwu::scoring::fans::FanName;
//! use sikwu::scoring::payout::Points;
//! use sikwu::tile::{Honor, TileId, TileKind};
//!
//! /// `meta.json`: the ruleset (serde) + the fixture short names.
//! #[derive(serde::Deserialize)]
//! struct Meta { ruleset: Ruleset, round_wind: String, dealer: String }
//!
//! /// 144 wall names to canonical tile IDs: each kind's four copies
//! /// are assigned in first-appearance order.
//! fn wall_of(names: &[String]) -> [TileId; 144] {
//!     let all = TileId::all();
//!     let mut free = [true; 144];
//!     names.iter().enumerate().map(|(pos, name)| {
//!         let kind = TileKind::from_str(name)
//!             .unwrap_or_else(|e| panic!("invalid tile name {name:?} in wall.json: {e}"));
//!         let id = all.iter().position(|t| t.kind() == kind && free[t.0 as usize])
//!             .unwrap_or_else(|| panic!("a fifth copy of {name:?} in wall.json (position {pos})"));
//!         free[id] = false;
//!         all[id]
//!     }).collect::<Vec<_>>().try_into().expect("144 names, 144 IDs")
//! }
//!
//! fn main() {
//!     let dir = "testdata/game/four-fan-tsumo";
//!     let read = |file: &str| std::fs::read_to_string(format!("{dir}/{file}")).expect("the fixture is committed");
//!     let meta: Meta = serde_json::from_str(&read("meta.json")).expect("meta.json");
//!     let names: Vec<String> = serde_json::from_str(&read("wall.json")).expect("wall.json");
//!     let commands: Vec<Command> = serde_json::from_str(&read("commands.json")).expect("commands.json");
//!     let wind = match meta.round_wind.as_str() {
//!         "E" => Honor::East, "S" => Honor::South, "W" => Honor::West, "N" => Honor::North,
//!         other => panic!("a wind is one of E/S/W/N (got {other:?})"),
//!     };
//!     let dealer = match meta.dealer.as_str() {
//!         "E" => Seat::East, "S" => Seat::South, "W" => Seat::West, "N" => Seat::North,
//!         other => panic!("a seat is one of E/S/W/N (got {other:?})"),
//!     };
//!
//!     let rules = meta.ruleset;
//!     rules.validate().expect("the fixture's ruleset is valid");
//!     let setup = HandSetup { rules, round_wind: wind, dealer, wall: wall_of(&names), scores: [Points::new(0); 4] };
//!     let (mut engine, _deal_events) = Engine::begin_hand(setup).expect("a valid setup");
//!     for command in &commands {
//!         let _ = engine.apply(*command).expect("the fixture's stream is legal");
//!     }
//!
//!     // The terminal outcome: East's tsumo, exactly four fans,
//!     // the tsumo split +24 / -8 / -8 / -8.
//!     let Phase::Terminal(outcome) = &engine.state().phase else { panic!("the command stream must end the hand") };
//!     let Outcome::Win { winners, transfers } = outcome else { panic!("the fixture ends in a win") };
//!     assert_eq!(winners.len(), 1, "a single winner");
//!     assert_eq!(winners[0].winner, Seat::East, "East tsumos");
//!     assert_eq!(winners[0].total, 4, "four faan");
//!     assert_eq!(winners[0].items, vec![
//!         (FanName::SeatWind, 1), (FanName::RedDragon, 1),
//!         (FanName::SelfPick, 1), (FanName::ConcealedHand, 1),
//!     ]);
//!     assert_eq!(transfers.map(Points::to_json), [24.0, -8.0, -8.0, -8.0], "the tsumo split");
//! }
//! ```
//!
//! The public surface: [`Engine`](crate::engine::Engine) (deal,
//! `apply`, `observe`, `state`, `legal_commands`, `tenpai`),
//! [`Match`] (the multi-hand session: scores, dealer, wind), the
//! command/event/observation wire types (serde JSON, stable names),
//! and the [`scoring`] core. `examples/demo.rs` walks a full game
//! through all of it; `examples/sim.rs` is the performance/sanity
//! check.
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
