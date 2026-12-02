//! Fuzz target: command streams against the sikwu engine (Epic 6,
//! T6.2.1 part 2 — NFR-1 / AC-9).
//!
//! Each fuzz input drives **one random game**: the input's first 8
//! bytes (little-endian, zero-padded when shorter) become the game's
//! seed. The game is driven by the *same step loop* as the seeded
//! twin in the root crate's `tests/fuzz_seeded.rs` — this fuzz crate
//! is a separate package that cannot share the root's test code, so
//! the logic is mirrored by design (keep the two in sync when
//! changing one): a random ruleset (the 7 configurable booleans + the
//! ron payer randomized; the stake, fan cap, spicy table, and
//! false-win penalty at their defaults, `validate` asserted), a
//! random wall (Fisher–Yates over the 144 canonical tile IDs), a
//! random dealer and round wind, and a command stream that is 80%
//! legal (a random command from the picked seat's `legal_commands`
//! projection) and 20% garbage (a random `Command` variant with
//! random seat/tile — most of these are rejected; that is the point).
//!
//! The assertions are panic-based: under libFuzzer a panic is a
//! finding (the process aborts and the crashing input is recorded).
//!
//! - no panic (the FR-E2 debug invariants fire inside every `apply`
//!   in debug builds);
//! - a rejected command (`Err`) leaves the 4-seat `Observation`
//!   snapshot unchanged (FR-L5/FR-E1);
//! - an `Err` on a *legal* command is an F1 contract violation →
//!   panic (no snapshot needed);
//! - a win's (and a false win's) transfers sum to zero (quarter
//!   points).
//!
//! Running requires a nightly toolchain + cargo-fuzz (the stable
//! toolchain type-checks this target but cannot link a fuzzer
//! binary):
//!
//! ```sh
//! rustup toolchain install nightly
//! cargo +nightly install cargo-fuzz
//! cargo +nightly fuzz run fuzz_commands
//! ```
//!
//! See `fuzz/README.md` for the acceptance and the seeded twin.

#![no_main]

use libfuzzer_sys::fuzz_target;
use sikwu::command::{Command, KongKind};
use sikwu::engine::{Engine, HandSetup};
use sikwu::hand::Seat;
use sikwu::observation::Observation;
use sikwu::phase::{Outcome, Phase};
use sikwu::rules::{RonPayer, Ruleset};
use sikwu::scoring::payout::Points;
use sikwu::tile::{Honor, TileId, TileKind};

/// The per-game step budget: a random hand ends well before this
/// (the legal-command-random sim averages ~98 steps/game); the cap
/// bounds the per-input runtime. A game that hits it is simply
/// truncated — not a finding.
const MAX_STEPS: usize = 500;

/// The SplitMix64 PRNG (Vigna): one `u64` of state, dependency-free
/// (the fuzz crate's only dependency is the harness + the crate
/// under test). The game driver's only source of randomness, seeded
/// from the fuzz input — the engine itself never shuffles and never
/// calls an RNG (NFR-1).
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

    /// A uniform `u64` in `0..n` (modulo bias — fine for fuzzing).
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A random boolean (the low bit).
    fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }

    /// Fisher–Yates shuffle in place — the game's wall randomizer.
    fn shuffle(&mut self, tiles: &mut [TileId]) {
        for i in (1..tiles.len()).rev() {
            let j = self.below((i + 1) as u64) as usize;
            tiles.swap(i, j);
        }
    }
}

/// A random seat (uniform over the four).
fn random_seat(rng: &mut SplitMix64) -> Seat {
    Seat::from_index(rng.below(4) as usize).expect("a seat index is in 0..4")
}

/// A random tile kind (uniform over the 42 kinds).
fn random_kind(rng: &mut SplitMix64) -> TileKind {
    let kinds = TileKind::all();
    kinds[rng.below(kinds.len() as u64) as usize]
}

/// A garbage command: a uniformly random `Command` variant (a `Kong`
/// includes a uniformly random kind) with a random seat and random
/// tile kinds. Most of these are rejected (that is the point); a few
/// happen to be legal, and the engine may accept them.
fn garbage_command(rng: &mut SplitMix64) -> Command {
    let by = random_seat(rng);
    match rng.below(7) {
        0 => Command::Discard {
            by,
            tile: random_kind(rng),
        },
        1 => Command::Tsumo { by },
        2 => Command::Kong {
            by,
            kind: match rng.below(3) {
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

/// The seat for a literal index (in range by construction).
fn seat_of(index: usize) -> Seat {
    Seat::from_index(index).expect("a seat index is in 0..4")
}

/// The 4-seat `Observation` snapshot (all seats) — the unit of the
/// state-unchanged check (FR-L5: a rejected command leaves the state
/// untouched; the per-seat observations are the public state surface).
fn observe_all(engine: &Engine) -> [Observation; 4] {
    std::array::from_fn(|index| engine.observe(seat_of(index)))
}

/// Drive one game to its terminal outcome (or the step budget): the
/// same loop as `tests/fuzz_seeded.rs::play_game` (mirrored by
/// design — this crate cannot share the root's test code).
///
/// Any panic here is a finding: no panic, `Err` ⇒ state unchanged,
/// F1 (every legal command is accepted), zero-sum win transfers.
fn play_game(mut rng: SplitMix64, seed: u64) {
    // Random house rules: the configurable booleans and the ron
    // payer flip at random; the base stake, the fan cap, the spicy
    // table, and the false-win penalty stay at their defaults — every
    // such combination passes `validate`, so the check never fires.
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
    let dealer = random_seat(&mut rng);
    let round_wind = match rng.below(4) {
        0 => Honor::East,
        1 => Honor::South,
        2 => Honor::West,
        _ => Honor::North,
    };

    let (mut engine, _events) = Engine::begin_hand(HandSetup {
        rules,
        round_wind,
        dealer,
        wall,
        scores: [Points::new(0); 4],
    })
    .unwrap_or_else(|e| panic!("seed 0x{seed:016x}: a random setup must always be valid: {e}"));

    for step in 0..MAX_STEPS {
        // Stop at a terminal: check the zero-sum property and end
        // the game.
        if let Phase::Terminal(outcome) = &engine.state().phase {
            match outcome {
                Outcome::Win { transfers, .. } => assert_eq!(
                    transfers.iter().map(|p| p.quarter_points()).sum::<i64>(),
                    0,
                    "seed 0x{seed:016x} (step {step}): a win's transfers must be zero-sum"
                ),
                Outcome::FalseWin { penalty, .. } => assert_eq!(
                    penalty.iter().map(|p| p.quarter_points()).sum::<i64>(),
                    0,
                    "seed 0x{seed:016x} (step {step}): a false win's penalty must be zero-sum"
                ),
                Outcome::Draw => {}
            }
            return;
        }

        // Pick a random seat; 80% legal / 20% garbage.
        let mut seat = random_seat(&mut rng);
        if rng.below(10) < 8 {
            // The legal branch (80%): a random command from the
            // picked seat's projection; if it is empty, re-pick
            // among the seats with a non-empty projection; if every
            // seat's projection is empty the hand must be terminal
            // (the loop-top check above would have caught a
            // terminal, so this is a real invariant violation).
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
                    "seed 0x{seed:016x} (step {step}): every seat's projection is empty, but the hand is not terminal"
                );
                let (picked, picked_commands) = &candidates[rng.below(candidates.len() as u64) as usize];
                seat = *picked;
                commands = picked_commands.clone();
            }
            let command = commands[rng.below(commands.len() as u64) as usize];
            // F1: every command `legal_commands` offers is accepted
            // by `apply` — an `Err` here is an engine bug.
            engine.apply(command).unwrap_or_else(|e| {
                panic!(
                    "seed 0x{seed:016x} (step {step}): F1 violation — {seat:?}'s legal command {command:?} was rejected: {e}"
                )
            });
        } else {
            // The garbage branch (20%): snapshot the 4-seat
            // observation, apply a random command, and on rejection
            // assert the snapshot is unchanged (FR-L5/FR-E1). An
            // accepted garbage command (a random command that
            // happened to be legal) is not a violation.
            let before = observe_all(&engine);
            let command = garbage_command(&mut rng);
            if let Err(e) = engine.apply(command) {
                assert_eq!(
                    before,
                    observe_all(&engine),
                    "seed 0x{seed:016x} (step {step}): the garbage command {command:?} was rejected but changed the observed state ({e})"
                );
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    // Map the input to a u64 seed: the first 8 bytes, little-endian,
    // zero-padded when the input is shorter than 8 bytes.
    let mut bytes = [0u8; 8];
    let n = data.len().min(8);
    bytes[..n].copy_from_slice(&data[..n]);
    let seed = u64::from_le_bytes(bytes);
    play_game(SplitMix64(seed), seed);
});
