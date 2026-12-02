//! A seeded random-game simulation (Epic 6, T6.2.1 part 1 — NFR-5,
//! the manual performance/sanity check).
//!
//! **Not part of the CI bar** — it is deliberately not in the
//! justfile. It plays 1000 games of random house rules (the
//! configurable booleans and the ron payer flip at random; the base
//! stake, fan cap, spicy table, and false-win penalty stay at their
//! defaults), a random wall (Fisher–Yates over the 144 canonical
//! tile IDs), a random dealer, and a random prevailing wind (a wind,
//! never a dragon), driven by a **legal-command-random AI**: every
//! step picks a random command from the current phase's
//! `legal_commands` projection and applies it.
//!
//! The F1 contract says every command `legal_commands` offers is
//! accepted by `apply` — an `Err` here is an engine bug, and the sim
//! panics with a clear message. The FR-E2 internal invariants (tile
//! conservation, hand sizes, single in-turn seat, wall monotonicity)
//! fire automatically on every transition in debug builds, so a
//! panic anywhere in the loop is the failure signal.
//!
//! The PRNG is inline SplitMix64 (no dependencies — NFR-6). The seed
//! is an optional single CLI argument (a `u64`), default `0xC0FFEE`:
//! `cargo run --example sim -- 1234`. Two runs with the same seed
//! print identical summaries — the checksum line folds in the
//! per-game event counts and the per-seat score deltas (each seat's
//! delta with its own small weight — the deltas are zero-sum, so
//! equal weights would cancel), mod 2^64.

#![warn(clippy::all, clippy::perf, clippy::style, clippy::correctness)]

use std::time::Instant;

use sikwu::command::Command;
use sikwu::engine::{Engine, HandSetup};
use sikwu::event::{Event, EventKind};
use sikwu::hand::Seat;
use sikwu::phase::{Outcome, Phase};
use sikwu::rules::{RonPayer, Ruleset};
use sikwu::scoring::payout::Points;
use sikwu::tile::{Honor, TileId};

/// The default seed (the sim's "table dice" when no CLI seed is
/// given).
const DEFAULT_SEED: u64 = 0xC0FFEE;

/// The number of games the sim plays.
const GAMES: usize = 1000;

/// The SplitMix64 PRNG (Vigna): one `u64` of state, dependency-free.
/// The sim's only source of randomness — the engine itself never
/// shuffles and never calls an RNG (NFR-1).
struct SplitMix64(u64);

impl SplitMix64 {
    /// The next `u64` (the SplitMix64 finalizer).
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A uniform `u64` in `0..n` (modulo bias — fine for a sim).
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A random boolean (the low bit).
    fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }

    /// A random element of a non-empty `Copy` slice.
    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }

    /// Fisher–Yates shuffle in place — the sim's wall randomizer.
    fn shuffle(&mut self, tiles: &mut [TileId]) {
        for i in (1..tiles.len()).rev() {
            let j = self.below((i + 1) as u64) as usize;
            tiles.swap(i, j);
        }
    }
}

/// The per-step public check: a step that emits the terminal event
/// must leave the engine's phase `Terminal`.
fn check_terminal(engine: &Engine, step: &[Event], game: usize) {
    if step
        .iter()
        .any(|event| matches!(event.kind, EventKind::Terminal { .. }))
    {
        assert!(
            matches!(engine.state().phase, Phase::Terminal(_)),
            "game {game}: a terminal event was emitted, but the phase is not Terminal"
        );
    }
}

/// Play one game to its terminal outcome: random house rules, random
/// wall, dealer, and wind; the legal-command-random AI. Returns the
/// game's event count, its applied-command count, and the terminal
/// outcome (its score deltas feed the checksum).
fn play_game(rng: &mut SplitMix64, game: usize) -> (usize, usize, Outcome) {
    // Random house rules: the configurable booleans and the ron
    // payer flip at random; the base stake, the fan cap, the spicy
    // table, and the false-win penalty stay at their defaults —
    // the defaults always pass `validate`, and so does any
    // combination of the flipped fields, so the check below must
    // never fire.
    let rules = Ruleset {
        boat_rule: rng.bool(),
        claim_dealers_first_discard: rng.bool(),
        dealer_stays_on_draw: rng.bool(),
        multiple_winners: rng.bool(),
        seven_pairs: rng.bool(),
        orphans_may_rob_concealed_kong: rng.bool(),
        concealed_kong_breaks_concealed_hand: rng.bool(),
        ron_payer: if rng.bool() {
            RonPayer::DiscarderAll
        } else {
            RonPayer::DiscarderHalf
        },
        ..Ruleset::default()
    };
    rules
        .validate()
        .expect("a randomly composed ruleset is always valid");

    // Random wall (Fisher–Yates over the canonical 144 IDs), random
    // dealer, random prevailing wind (a wind, never a dragon).
    let mut wall = TileId::all();
    rng.shuffle(&mut wall);
    let dealer = Seat::from_index(rng.below(4) as usize).expect("a seat index is in 0..4");
    let round_wind = match rng.below(4) {
        0 => Honor::East,
        1 => Honor::South,
        2 => Honor::West,
        _ => Honor::North,
    };

    let (mut engine, mut events) = Engine::begin_hand(HandSetup {
        rules,
        round_wind,
        dealer,
        wall,
        scores: [Points::new(0); 4],
    })
    .unwrap_or_else(|e| panic!("game {game}: a random setup must always be valid: {e}"));

    // The legal-command-random AI: at each step pick a random
    // command from the phase's `legal_commands` projection and apply
    // it. The F1 contract — every command `legal_commands` offers is
    // accepted by `apply`; an `Err` is an engine bug (a panic with a
    // clear message, never a silent skip). The FR-E2 internal
    // invariants run inside every transition in debug builds, so a
    // panic is the failure signal.
    let mut commands_applied = 0usize;
    loop {
        match &engine.state().phase {
            Phase::InTurn { seat, .. } => {
                // The in-turn seat always holds at least a discard,
                // so the projection is never empty.
                let commands = engine.legal_commands(*seat);
                assert!(
                    !commands.is_empty(),
                    "game {game}: the in-turn seat's legal_commands is empty (it always holds a discard)"
                );
                let command = rng.pick(&commands);
                let step = engine.apply(command).unwrap_or_else(|e| {
                    panic!(
                        "game {game}: F1 violation — the in-turn seat's legal command {command:?} was rejected: {e}"
                    )
                });
                commands_applied += 1;
                check_terminal(&engine, &step, game);
                events.extend(step);
            }
            Phase::ClaimsOpen { .. } | Phase::RobKongClaims { .. } => {
                // A random seat whose projection is non-empty (a
                // `Pass` is always offered to an unanswered
                // non-discarder / non-konger seat, so at least one
                // seat always qualifies), then a random command of
                // its.
                let candidates: Vec<(Seat, Vec<Command>)> = (0..4)
                    .map(|index| Seat::from_index(index).expect("a seat index is in 0..4"))
                    .filter_map(|seat| {
                        let commands = engine.legal_commands(seat);
                        (!commands.is_empty()).then_some((seat, commands))
                    })
                    .collect();
                assert!(
                    !candidates.is_empty(),
                    "game {game}: an open claims phase has no seat with a legal answer"
                );
                let (seat, commands) = &candidates[rng.below(candidates.len() as u64) as usize];
                let command = rng.pick(commands);
                let step = engine.apply(command).unwrap_or_else(|e| {
                    panic!(
                        "game {game}: F1 violation — {seat:?}'s legal command {command:?} was rejected: {e}"
                    )
                });
                commands_applied += 1;
                check_terminal(&engine, &step, game);
                events.extend(step);
            }
            Phase::Terminal(_) => break,
            // `Phase` is non-exhaustive; every current variant is
            // named above (the terminal arm breaks), so a wildcard
            // here is unreachable.
            _ => unreachable!("every Phase variant is handled above"),
        }
    }

    // The terminal public checks: the stream ends in the terminal
    // event, and a win's (and a false win's) transfers are zero-sum
    // in quarter units.
    let outcome = match events.last() {
        Some(event) => match &event.kind {
            EventKind::Terminal { outcome } => {
                match outcome {
                    Outcome::Win { transfers, .. } => assert_eq!(
                        transfers.iter().map(|p| p.quarter_points()).sum::<i64>(),
                        0,
                        "game {game}: a win's transfers must be zero-sum"
                    ),
                    Outcome::FalseWin { penalty, .. } => assert_eq!(
                        penalty.iter().map(|p| p.quarter_points()).sum::<i64>(),
                        0,
                        "game {game}: a false win's penalty must be zero-sum"
                    ),
                    Outcome::Draw => {}
                }
                outcome.clone()
            }
            _ => panic!("game {game}: the event stream does not end in a terminal event"),
        },
        None => panic!("game {game}: the hand produced no events"),
    };

    (events.len(), commands_applied, outcome)
}

fn main() {
    // Seed: an optional single CLI argument (a `u64`), default 0xC0FFEE.
    let seed = match std::env::args().nth(1) {
        Some(arg) => arg
            .parse::<u64>()
            .unwrap_or_else(|e| panic!("the seed is a u64 (got {arg:?}): {e}")),
        None => DEFAULT_SEED,
    };

    let started = Instant::now();
    let mut rng = SplitMix64(seed);

    let mut wins = 0usize;
    let mut false_wins = 0usize;
    let mut draws = 0usize;
    let mut total_events = 0usize;
    let mut total_commands = 0usize;
    // The deterministic checksum (mod 2^64, wrapping): the sum of
    // the per-game event counts and the per-seat score deltas
    // (quarter units, seat i's delta weighted by i + 1 — the deltas
    // are zero-sum, so the weights keep them from cancelling — two
    // runs with the same seed print the same line).
    let mut checksum: u64 = 0;

    for game in 0..GAMES {
        let (events, commands, outcome) = play_game(&mut rng, game);
        let deltas: [i64; 4] = match &outcome {
            Outcome::Win { transfers, .. } => transfers.map(Points::quarter_points),
            Outcome::FalseWin { penalty, .. } => penalty.map(Points::quarter_points),
            Outcome::Draw => [0, 0, 0, 0],
        };
        match &outcome {
            Outcome::Win { .. } => wins += 1,
            Outcome::FalseWin { .. } => false_wins += 1,
            Outcome::Draw => draws += 1,
        }
        total_events = total_events.wrapping_add(events);
        total_commands = total_commands.wrapping_add(commands);
        checksum = checksum
            .wrapping_add(events as u64)
            .wrapping_add(deltas[0] as u64)
            .wrapping_add((deltas[1] as u64).wrapping_mul(2))
            .wrapping_add((deltas[2] as u64).wrapping_mul(3))
            .wrapping_add((deltas[3] as u64).wrapping_mul(4));
    }

    let elapsed = started.elapsed();
    println!("sikwu sim — {GAMES} random games, legal-command-random AI, inline SplitMix64");
    println!("seed = 0x{seed:016x}");
    println!("games = {GAMES}");
    println!("terminals: win = {wins}, false_win = {false_wins}, draw = {draws}");
    println!("total events = {total_events}");
    println!("total commands applied = {total_commands}");
    println!("zero panics, zero unexpected rejections");
    println!(
        "checksum = 0x{checksum:016x} (sum of per-game event counts and per-seat score deltas, mod 2^64)"
    );
    // stderr: keeps the stdout summary byte-stable across runs.
    eprintln!(
        "elapsed = {:.1}s ({} events/game average; {} commands/game average)",
        elapsed.as_secs_f64(),
        total_events as f64 / GAMES as f64,
        total_commands as f64 / GAMES as f64
    );
}
