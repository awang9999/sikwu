//! Command-stream fuzzing — the seeded twin (Epic 6, T6.2.1 part 2 —
//! NFR-1 / AC-9).
//!
//! The CI-bar twin of the cargo-fuzz target in `fuzz/fuzz_targets/
//! fuzz_commands.rs` (the fuzz crate is a separate package that
//! cannot share the root's test code — the step loop is deliberately
//! mirrored between the two; keep them in sync). It plays 10,000
//! random games under plain `cargo test` (stable, no nightly
//! needed): a random ruleset (the 7 configurable booleans + the ron
//! payer randomized; the stake, fan cap, spicy table, and
//! false-win penalty at their defaults, `validate` asserted), a
//! random wall (Fisher–Yates over the 144 canonical tile IDs), a
//! random dealer and round wind, driven by a command stream that is
//! 80% legal (a random command from the picked seat's
//! `legal_commands` projection) and 20% garbage (a random `Command`
//! variant with random seat/tile — most of these are rejected; that
//! is the point).
//!
//! Per-step assertions (AC-9: no panic, never violates a debug
//! invariant):
//!
//! - no panic — a panic fails the test; the FR-E2 internal
//!   invariants (tile conservation, hand sizes, single in-turn seat,
//!   wall monotonicity) fire automatically inside every `apply` in
//!   debug builds;
//! - an `Err` on a **garbage** step leaves the 4-seat `Observation`
//!   snapshot unchanged (FR-L5/FR-E1) — the snapshot (all four
//!   seats' `engine.observe`) is taken before the `apply` and
//!   compared after;
//! - an `Err` on a *legal* step is an F1 contract violation → panic
//!   with a clear message (no snapshot needed);
//! - at a `Win` (or a false win's) terminal the transfers sum to
//!   zero (quarter points).
//!
//! The campaign is fully deterministic: one fixed campaign seed
//! (`CAMPAIGN_SEED`), and each game's `StdRng` is a fresh
//! `StdRng::seed_from_u64` derived from the campaign seed + the game
//! index (the SplitMix64 mixing in [`game_seed`]). `StdRng` is
//! deterministic across runs, platforms, and compiler versions — two
//! runs print byte-identical summaries.

use rand::prelude::SliceRandom;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use sikwu::command::{Command, KongKind};
use sikwu::engine::{CommandError, Engine, HandSetup};
use sikwu::hand::Seat;
use sikwu::observation::Observation;
use sikwu::phase::{Outcome, Phase};
use sikwu::rules::{RonPayer, Ruleset};
use sikwu::scoring::payout::Points;
use sikwu::tile::{Honor, TileId, TileKind};

/// The fixed campaign seed (the twin's "table dice" — the engine owns
/// no randomness, so this constant determines the whole run).
const CAMPAIGN_SEED: u64 = 0xE6C2_2026_1202_0002;

/// The number of games (the T6.2.1 spec).
const GAMES: usize = 10_000;

/// The per-game step budget: a random hand ends well before this (the
/// legal-command-random sim averages ~98 steps/game); the cap bounds
/// runtime, and a game that hits it is counted as `truncated`, not a
/// failure.
const MAX_STEPS: usize = 500;

/// Derive game `game`'s seed from the campaign seed: the campaign
/// seed offset by the golden-ratio-weighted game index, run through
/// one SplitMix64 finalizer step — a fixed, documented derivation
/// (any injective mixing of the index would do; determinism is the
/// requirement).
fn game_seed(campaign: u64, game: usize) -> u64 {
    let mut s = campaign.wrapping_add((game as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    s = (s ^ (s >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    s = (s ^ (s >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    s ^ (s >> 31)
}

/// A random seat (uniform over the four).
fn random_seat(rng: &mut StdRng) -> Seat {
    Seat::from_index(rng.random_range(0..4)).expect("a seat index is in 0..4")
}

/// The seat for a literal index (in range by construction).
fn seat_of(index: usize) -> Seat {
    Seat::from_index(index).expect("a seat index is in 0..4")
}

/// A random tile kind (uniform over the 42 kinds).
fn random_kind(rng: &mut StdRng) -> TileKind {
    let kinds = TileKind::all();
    kinds[rng.random_range(0..kinds.len())]
}

/// A random ruleset, exactly as `examples/sim.rs` does: the seven
/// configurable booleans and the ron payer flip at random; the base
/// stake, the fan cap, the spicy table, and the false-win penalty
/// (and the rest) stay at their defaults — every such combination
/// passes `validate`, so the check must never fire.
fn random_rules(rng: &mut StdRng) -> Ruleset {
    let rules = Ruleset {
        boat_rule: rng.random_bool(0.5),
        claim_dealers_first_discard: rng.random_bool(0.5),
        dealer_stays_on_draw: rng.random_bool(0.5),
        multiple_winners: rng.random_bool(0.5),
        seven_pairs: rng.random_bool(0.5),
        orphans_may_rob_concealed_kong: rng.random_bool(0.5),
        concealed_kong_breaks_concealed_hand: rng.random_bool(0.5),
        ron_payer: if rng.random_bool(0.5) {
            RonPayer::DiscarderAll
        } else {
            RonPayer::DiscarderHalf
        },
        ..Ruleset::default()
    };
    rules
        .validate()
        .expect("a randomly composed ruleset is always valid");
    rules
}

/// A random wall: Fisher–Yates over the 144 canonical tile IDs.
fn random_wall(rng: &mut StdRng) -> [TileId; 144] {
    let mut wall = TileId::all();
    wall.shuffle(rng);
    wall
}

/// A random prevailing wind (a wind, never a dragon).
fn random_round_wind(rng: &mut StdRng) -> Honor {
    match rng.random_range(0..4) {
        0 => Honor::East,
        1 => Honor::South,
        2 => Honor::West,
        _ => Honor::North,
    }
}

/// A garbage command: a uniformly random `Command` variant (a `Kong`
/// includes a uniformly random kind) with a random seat and random
/// tile kinds. Most of these are rejected (that is the point); a few
/// happen to be legal, and the engine may accept them.
fn garbage_command(rng: &mut StdRng) -> Command {
    let by = random_seat(rng);
    match rng.random_range(0..7) {
        0 => Command::Discard {
            by,
            tile: random_kind(rng),
        },
        1 => Command::Tsumo { by },
        2 => Command::Kong {
            by,
            kind: match rng.random_range(0..3) {
                0 => KongKind::Concealed,
                1 => KongKind::Added,
                _ => KongKind::Open,
            },
            tile: random_kind(rng),
        },
        3 => Command::Chow {
            by,
            run: [random_kind(rng), random_kind(rng), random_kind(rng)],
        },
        4 => Command::Pung { by },
        5 => Command::Win { by },
        _ => Command::Pass { by },
    }
}

/// The 4-seat `Observation` snapshot (all seats) — the unit of the
/// state-unchanged check (FR-L5: a rejected command leaves the state
/// untouched; the per-seat observations are the public state surface).
fn observe_all(engine: &Engine) -> [Observation; 4] {
    std::array::from_fn(|index| engine.observe(seat_of(index)))
}

/// The campaign-wide counters (all deterministic).
#[derive(Default)]
struct Stats {
    /// Total `apply` attempts (legal + garbage).
    total_steps: u64,
    /// The legal (80%) attempts.
    legal_steps: u64,
    /// The garbage (20%) attempts.
    garbage_steps: u64,
    /// Garbage attempts the engine accepted (a random command that
    /// happened to be legal — not a violation).
    garbage_accepted: u64,
    /// Rejections by `CommandError` variant (`CommandError` is
    /// `#[non_exhaustive]`, so unknown variants land in `other`).
    wrong_phase: u64,
    not_your_turn: u64,
    invalid_tile: u64,
    claim_unavailable: u64,
    below_minimum_faan: u64,
    boat_rule_blocked: u64,
    hand_not_complete: u64,
    other_rejections: u64,
    /// The terminal outcomes reached within the step budget.
    wins: u64,
    false_wins: u64,
    draws: u64,
    /// Games that hit the step budget without a terminal (bounded
    /// runtime, not a failure).
    truncated: u64,
    /// The state-unchanged checks that passed (one per rejected
    /// garbage step).
    state_unchanged_checks: u64,
}

impl Stats {
    /// Count one rejection by `CommandError` variant.
    fn count_rejection(&mut self, error: &CommandError) {
        match error {
            CommandError::WrongPhase { .. } => self.wrong_phase += 1,
            CommandError::NotYourTurn { .. } => self.not_your_turn += 1,
            CommandError::InvalidTile { .. } => self.invalid_tile += 1,
            CommandError::ClaimUnavailable { .. } => self.claim_unavailable += 1,
            CommandError::BelowMinimumFaan { .. } => self.below_minimum_faan += 1,
            CommandError::BoatRuleBlocked { .. } => self.boat_rule_blocked += 1,
            CommandError::HandNotComplete { .. } => self.hand_not_complete += 1,
            // `CommandError` is `#[non_exhaustive]`.
            _ => self.other_rejections += 1,
        }
    }
}

/// Play one game (one hand, bounded by [`MAX_STEPS`]): random rules,
/// wall, dealer, and wind; the 80% legal / 20% garbage command
/// stream. Returns the terminal outcome when one is reached within
/// the budget (a `Win`'s / `FalseWin`'s transfers are checked
/// zero-sum at the same time).
fn play_game(rng: &mut StdRng, game: usize, stats: &mut Stats) -> Option<Outcome> {
    let rules = random_rules(rng);
    let wall = random_wall(rng);
    let dealer = random_seat(rng);
    let round_wind = random_round_wind(rng);

    let (mut engine, _deal) = Engine::begin_hand(HandSetup {
        rules,
        round_wind,
        dealer,
        wall,
        scores: [Points::new(0); 4],
    })
    .unwrap_or_else(|e| panic!("game {game}: a random setup must always be valid: {e}"));

    for step in 0..MAX_STEPS {
        // Stop at a terminal: count the outcome and check the
        // zero-sum property.
        if let Phase::Terminal(outcome) = &engine.state().phase {
            let outcome = outcome.clone();
            match &outcome {
                Outcome::Win { transfers, .. } => {
                    stats.wins += 1;
                    assert_eq!(
                        transfers.iter().map(|p| p.quarter_points()).sum::<i64>(),
                        0,
                        "game {game} (step {step}): a win's transfers must be zero-sum"
                    );
                }
                Outcome::FalseWin { penalty, .. } => {
                    stats.false_wins += 1;
                    assert_eq!(
                        penalty.iter().map(|p| p.quarter_points()).sum::<i64>(),
                        0,
                        "game {game} (step {step}): a false win's penalty must be zero-sum"
                    );
                }
                Outcome::Draw => stats.draws += 1,
            }
            return Some(outcome);
        }

        // Pick a random seat; 80% legal / 20% garbage.
        stats.total_steps += 1;
        let mut seat = random_seat(rng);
        if rng.random_bool(0.8) {
            // The legal branch (80%): a random command from the
            // picked seat's projection; if it is empty, re-pick
            // among the seats with a non-empty projection; if every
            // seat's projection is empty the hand must be terminal
            // (the loop-top check above would have caught a
            // terminal, so this is a real invariant violation).
            stats.legal_steps += 1;
            let mut commands = engine.legal_commands(seat);
            if commands.is_empty() {
                let seats: [Seat; 4] = std::array::from_fn(seat_of);
                let candidates: Vec<(Seat, Vec<Command>)> = seats
                    .into_iter()
                    .filter_map(|s| {
                        let commands = engine.legal_commands(s);
                        (!commands.is_empty()).then_some((s, commands))
                    })
                    .collect();
                assert!(
                    !candidates.is_empty(),
                    "game {game} (step {step}): every seat's projection is empty, but the hand is not terminal"
                );
                let (picked, picked_commands) = &candidates[rng.random_range(0..candidates.len())];
                seat = *picked;
                commands = picked_commands.clone();
            }
            let command = commands[rng.random_range(0..commands.len())];
            // F1: every command `legal_commands` offers is accepted
            // by `apply` — an `Err` here is an engine bug (a panic
            // with a clear message, never a silent skip).
            engine.apply(command).unwrap_or_else(|e| {
                panic!(
                    "game {game} (step {step}): F1 violation — {seat:?}'s legal command {command:?} was rejected: {e}"
                )
            });
        } else {
            // The garbage branch (20%): snapshot the 4-seat
            // observation, apply a random command, and on rejection
            // assert the snapshot is unchanged (FR-L5/FR-E1). An
            // accepted garbage command (a random command that
            // happened to be legal) is not a violation.
            stats.garbage_steps += 1;
            let before = observe_all(&engine);
            let command = garbage_command(rng);
            match engine.apply(command) {
                Err(e) => {
                    assert_eq!(
                        before,
                        observe_all(&engine),
                        "game {game} (step {step}): the garbage command {command:?} was rejected but changed the observed state ({e})"
                    );
                    stats.state_unchanged_checks += 1;
                    stats.count_rejection(&e);
                }
                Ok(_) => stats.garbage_accepted += 1,
            }
        }
    }
    None
}

/// The CI-bar twin (T6.2.1, AC-9): 10,000 seeded random games, 80%
/// legal / 20% garbage command stream — no panic, every rejected
/// garbage step leaves the 4-seat observation snapshot unchanged, and
/// every win's transfers are zero-sum.
#[test]
fn fuzz_seeded() {
    let mut stats = Stats::default();
    for game in 0..GAMES {
        let mut rng = StdRng::seed_from_u64(game_seed(CAMPAIGN_SEED, game));
        if play_game(&mut rng, game, &mut stats).is_none() {
            stats.truncated += 1;
        }
    }

    // The summary (stderr — the test harness shows it; stdout is
    // captured): deterministic, same format style as examples/sim.rs.
    eprintln!(
        "sikwu fuzz_seeded — {GAMES} random games, 80% legal / 20% garbage command stream (the CI-bar twin of fuzz/fuzz_targets/fuzz_commands.rs)"
    );
    eprintln!("campaign seed = 0x{CAMPAIGN_SEED:016x}");
    eprintln!("games = {GAMES}");
    eprintln!(
        "total steps = {} (legal = {}, garbage = {}, of which accepted = {})",
        stats.total_steps, stats.legal_steps, stats.garbage_steps, stats.garbage_accepted
    );
    eprintln!(
        "rejections: wrong_phase = {}, not_your_turn = {}, invalid_tile = {}, claim_unavailable = {}, below_minimum_faan = {}, boat_rule_blocked = {}, hand_not_complete = {}, other = {}",
        stats.wrong_phase,
        stats.not_your_turn,
        stats.invalid_tile,
        stats.claim_unavailable,
        stats.below_minimum_faan,
        stats.boat_rule_blocked,
        stats.hand_not_complete,
        stats.other_rejections
    );
    eprintln!(
        "terminals: win = {}, false_win = {}, draw = {}, truncated = {}",
        stats.wins, stats.false_wins, stats.draws, stats.truncated
    );
    eprintln!(
        "no panics; {} state-unchanged checks passed",
        stats.state_unchanged_checks
    );
}
