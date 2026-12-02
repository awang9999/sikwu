//! Determinism pins (Epic 6, T6.2.1 part 1 — NFR-1 / AC-9).
//!
//! Re-runs three golden game fixtures — `four-fan-tsumo`,
//! `no-claim-exhaustion`, `full-game-match` — through a fresh
//! `Match` and a fresh engine per hand, **twice per fixture**, and
//! asserts:
//!
//! 1. the two runs' full event streams (all hands, in order),
//!    serialized with `serde_json::to_vec`, are **byte-identical**
//!    (NFR-1: a game is a pure function of the ruleset, the wall, and
//!    the command stream — no RNG, clock, environment, I/O, or
//!    threads inside the crate);
//! 2. both runs agree on every per-hand terminal outcome; and
//! 3. both runs agree on the cumulative final scores.
//!
//! The driver is a compact version of the game driver in
//! `tests/fixture_harness.rs`: the same fixture format
//! (`meta.json` / `wall.json` / `commands.json`, or `expected.json`'s
//! `hands[].commands` for multi-hand fixtures) and the same
//! `Match`-driven score progression, minus the expected-value
//! assertions — this file compares runs to each other, not to the
//! committed `expected.json` (the harness pins those).
//!
//! None of the three fixtures pins an `expected_error` entry; the
//! driver asserts that, so a fixture that starts carrying rejections
//! is a format change this test must learn about explicitly (the
//! driver has no rejection path — an `Err` from `apply` is a panic).

#![cfg(feature = "serde")]

use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::Deserialize;
use sikwu::Match;
use sikwu::command::Command;
use sikwu::engine::Engine;
use sikwu::event::{Event, EventKind};
use sikwu::hand::Seat;
use sikwu::phase::Outcome;
use sikwu::rules::Ruleset;
use sikwu::scoring::payout::Points;
use sikwu::tile::{Honor, TileId, TileKind};

/// The three golden fixtures re-run for determinism (AC-9).
const FIXTURES: [&str; 3] = ["four-fan-tsumo", "no-claim-exhaustion", "full-game-match"];

// -------------------------------------------------------------------
// Fixture loading — the same format as `tests/fixture_harness.rs`
// -------------------------------------------------------------------

/// `meta.json`: the table rules, the prevailing wind, the dealer, and
/// the optional entering scores — the same field semantics as the
/// harness (`initial_scores` is the entering per-seat score in
/// points; a flat table of zeros when absent).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GameMeta {
    /// The table rules (serde-derived `Ruleset`, validated).
    ruleset: Ruleset,
    /// The prevailing wind (fixture short name).
    round_wind: String,
    /// The dealer (fixture short name).
    dealer: String,
    /// The entering per-seat scores (points, index 0 = East).
    /// Optional — a flat table of zeros when absent.
    initial_scores: Option<[Points; 4]>,
}

/// One command-stream entry: a serde `Command` object, optionally
/// carrying an `expected_error` pin. The three determinism fixtures
/// carry none (asserted in [`commands_of`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandEntry {
    /// The command (serde `Command` names; the `expected_error` key
    /// is not part of it).
    #[serde(flatten)]
    command: Command,
    /// The pinned rejection variant — `None` for all three fixtures.
    expected_error: Option<String>,
}

/// One `hands[]` entry of a multi-hand `expected.json`: the hand's
/// command stream (the driver only reads the commands — the events
/// and terminal pins stay with the harness).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HandStream {
    /// The hand's command stream (see `CommandEntry`).
    commands: Vec<CommandEntry>,
    /// The dealer pin (fixture short name) — declared so
    /// `deny_unknown_fields` accepts the multi-hand format; the
    /// harness owns the assertion, this driver ignores it.
    #[allow(dead_code)]
    dealer: Option<String>,
    /// The prevailing-wind pin (fixture short name) — declared for
    /// the same reason; the harness owns the assertion.
    #[allow(dead_code)]
    wind: Option<String>,
    /// The hand's full event stream — declared for the same reason;
    /// the harness owns the assertion.
    #[allow(dead_code)]
    events: Vec<Event>,
    /// The hand's terminal outcome — declared for the same reason;
    /// the harness owns the assertion.
    #[allow(dead_code)]
    terminal: Outcome,
}

/// `expected.json` (the subset this driver reads): the multi-hand
/// form. A single-hand fixture has no `hands` and its command stream
/// is the separate `commands.json`. The remaining fields are declared
/// (unused) so `deny_unknown_fields` still rejects a typo anywhere in
/// the file — the harness is the authority on those pins.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GameExpected {
    /// Multi-hand: the per-hand command streams (one entry per hand).
    hands: Option<Vec<HandStream>>,
    /// Single-hand: the full event stream (the harness owns this pin).
    #[allow(dead_code)]
    events: Option<Vec<Event>>,
    /// Single-hand: the terminal outcome (the harness owns this pin).
    #[allow(dead_code)]
    terminal: Option<Outcome>,
    /// The cumulative per-seat score (the harness owns this pin).
    #[allow(dead_code)]
    final_scores: [Points; 4],
    /// The match's termination state (the harness owns this pin).
    #[allow(dead_code)]
    game_over: Option<bool>,
}

/// A loaded fixture: everything one run needs.
struct Fixture {
    /// The fixture name (for panic messages).
    name: String,
    /// The table rules (validated).
    rules: Ruleset,
    /// The prevailing wind.
    round_wind: Honor,
    /// The first dealer.
    dealer: Seat,
    /// The entering per-seat scores (a flat table when absent).
    initial_scores: [Points; 4],
    /// One 144-tile wall per hand (canonical IDs, in first-
    /// appearance copy order — the harness's assignment rule).
    walls: Vec<[TileId; 144]>,
    /// One command stream per hand (no `expected_error` pins).
    commands: Vec<Vec<Command>>,
}

/// Load one fixture file, naming the fixture and file in any error.
fn load<T: serde::de::DeserializeOwned>(fixture: &str, dir: &Path, file: &str) -> T {
    let path = dir.join(file);
    let text =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("{fixture}: cannot read {file}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{fixture}: invalid {file}: {e}"))
}

/// The fixture short seat names (`"E"`/`"S"`/`"W"`/`"N"`) to a seat.
fn seat_of(fixture: &str, name: &str) -> Seat {
    match name {
        "E" => Seat::East,
        "S" => Seat::South,
        "W" => Seat::West,
        "N" => Seat::North,
        other => panic!("{fixture}: unknown seat name {other:?} (want E/S/W/N)"),
    }
}

/// The fixture wind names to a wind (winds only).
fn wind_of(fixture: &str, name: &str) -> Honor {
    match name {
        "E" => Honor::East,
        "S" => Honor::South,
        "W" => Honor::West,
        "N" => Honor::North,
        other => panic!("{fixture}: a wind is one of E/S/W/N (got {other:?})"),
    }
}

/// `wall.json` to one wall of names per hand: a flat `[name × 144]`
/// is a single hand; an array of arrays is one 144-name wall per
/// hand (the harness's shape).
fn wall_names(fixture: &str, dir: &Path) -> Vec<Vec<String>> {
    let text = fs::read_to_string(dir.join("wall.json"))
        .unwrap_or_else(|e| panic!("{fixture}: cannot read wall.json: {e}"));
    let raw: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{fixture}: invalid wall.json: {e}"));
    let entries = raw
        .as_array()
        .unwrap_or_else(|| panic!("{fixture}: wall.json is an array"));
    let names_of = |entry: &serde_json::Value, where_: &str| {
        entry
            .as_array()
            .unwrap_or_else(|| panic!("{fixture}: {where_} is an array of names"))
            .iter()
            .map(|name| {
                name.as_str()
                    .unwrap_or_else(|| {
                        panic!("{fixture}: a wall entry is a tile name (got {name:?})")
                    })
                    .to_string()
            })
            .collect()
    };
    if entries.first().is_some_and(serde_json::Value::is_array) {
        entries
            .iter()
            .map(|wall| names_of(wall, "a multi-hand wall"))
            .collect()
    } else {
        vec![names_of(&raw, "the single-hand wall")]
    }
}

/// One wall of 144 tile names to canonical [`TileId`]s: the fixture
/// names kinds, not copies — the four copies of a kind are
/// interchangeable, so copies are assigned in first-appearance order
/// (the harness's rule; a fifth copy is a fixture error).
fn wall_of(fixture: &str, names: &[String]) -> [TileId; 144] {
    assert_eq!(names.len(), 144, "{fixture}: wall.json is 144 names");
    let all = TileId::all();
    let mut free = [true; 144];
    names
        .iter()
        .enumerate()
        .map(|(pos, name)| {
            let kind = TileKind::from_str(name).unwrap_or_else(|e| {
                panic!("{fixture}: invalid tile name {name:?} in wall.json (position {pos}): {e}")
            });
            let id = all
                .iter()
                .enumerate()
                .find(|(i, tile)| free[*i] && tile.kind() == kind)
                .map(|(i, _)| i)
                .unwrap_or_else(|| {
                    panic!("{fixture}: a fifth copy of {name:?} in wall.json (position {pos})")
                });
            free[id] = false;
            all[id]
        })
        .collect::<Vec<_>>()
        .try_into()
        .expect("144 names, 144 IDs")
}

/// The hand's command stream: `hands[]` (multi-hand) or
/// `commands.json` (single-hand). Asserts the stream matches the wall
/// count and that **no entry carries an `expected_error` pin** — the
/// driver has no rejection path (an `Err` from `apply` is a panic),
/// so rejections are a format change this test must learn about.
fn commands_of(
    fixture: &str,
    dir: &Path,
    expected: &GameExpected,
    wall_count: usize,
) -> Vec<Vec<Command>> {
    let streams: Vec<Vec<CommandEntry>> = match &expected.hands {
        Some(hands) => {
            assert_eq!(hands.len(), wall_count, "{fixture}: one wall per hand");
            hands.iter().map(|hand| hand.commands.clone()).collect()
        }
        None => {
            assert_eq!(
                wall_count, 1,
                "{fixture}: a single-hand fixture has one wall"
            );
            vec![load(fixture, dir, "commands.json")]
        }
    };
    streams
        .into_iter()
        .enumerate()
        .map(|(hand, entries)| {
            entries
                .into_iter()
                .map(|entry| {
                    assert!(
                        entry.expected_error.is_none(),
                        "{fixture}/hand {hand}: an entry pins expected_error {:?} — the determinism driver has no rejection path (re-run it through the harness instead)",
                        entry.expected_error.as_deref().unwrap_or_default()
                    );
                    entry.command
                })
                .collect()
        })
        .collect()
}

/// Load one `testdata/game/<name>/` fixture directory.
fn load_fixture(dir: &Path, name: &str) -> Fixture {
    let meta: GameMeta = load(name, dir, "meta.json");
    let rules = meta.ruleset;
    rules
        .validate()
        .unwrap_or_else(|e| panic!("{name}: invalid ruleset: {e}"));
    let walls = wall_names(name, dir)
        .into_iter()
        .map(|names| wall_of(name, &names))
        .collect::<Vec<_>>();
    let expected: GameExpected = load(name, dir, "expected.json");
    let commands = commands_of(name, dir, &expected, walls.len());
    Fixture {
        name: name.to_string(),
        rules,
        round_wind: wind_of(name, &meta.round_wind),
        dealer: seat_of(name, &meta.dealer),
        initial_scores: meta.initial_scores.unwrap_or([Points::new(0); 4]),
        walls,
        commands,
    }
}

// -------------------------------------------------------------------
// The driver: one full fixture run (fresh Match + fresh engines)
// -------------------------------------------------------------------

/// Run the whole fixture **once** with a fresh `Match` and a fresh
/// engine per hand, exactly like the harness's game driver (the
/// score progression is the match layer's, not the driver's).
/// Returns the full event stream (all hands, in order), the per-hand
/// terminals, and the driver's accumulated final scores — the same
/// amounts `Match::record` applies (a win's `transfers`, a false
/// win's `penalty`; a draw moves nothing).
fn run_fixture(fixture: &Fixture) -> (Vec<Event>, Vec<Outcome>, [Points; 4]) {
    let mut match_ = Match::new(
        fixture.rules.clone(),
        fixture.dealer,
        fixture.round_wind,
        fixture.initial_scores,
    );
    let mut events = Vec::new();
    let mut terminals = Vec::new();
    let mut final_scores = fixture.initial_scores;
    for (hand, (wall, commands)) in fixture.walls.iter().zip(&fixture.commands).enumerate() {
        let label = format!("{}/hand {hand}", fixture.name);
        let setup = match_.next_setup(*wall);
        let (mut engine, mut hand_events) =
            Engine::begin_hand(setup).unwrap_or_else(|e| panic!("{label}: begin_hand: {e}"));
        for command in commands {
            hand_events.extend(engine.apply(*command).unwrap_or_else(|e| {
                panic!(
                    "{label}: command {command:?} was rejected (the fixture pins no rejection): {e}"
                )
            }));
        }
        // The command stream must end in the terminal event.
        let terminal = match hand_events.last() {
            Some(Event {
                kind: EventKind::Terminal { outcome },
                ..
            }) => outcome.clone(),
            _ => panic!("{label}: the command stream does not end in a terminal event"),
        };
        terminals.push(terminal.clone());
        let delta = match &terminal {
            Outcome::Win { transfers, .. } => *transfers,
            Outcome::FalseWin { penalty, .. } => *penalty,
            Outcome::Draw => [Points::new(0); 4],
        };
        for (score, amount) in final_scores.iter_mut().zip(delta) {
            *score += amount;
        }
        match_.record(&terminal);
        events.extend(hand_events);
    }
    (events, terminals, final_scores)
}

/// One terminal outcome in one word (for the record line).
fn terminal_name(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Win { .. } => "win",
        Outcome::FalseWin { .. } => "false_win",
        Outcome::Draw => "draw",
    }
}

// -------------------------------------------------------------------
// The pin
// -------------------------------------------------------------------

/// AC-9 (the determinism half, NFR-1): each of the three golden
/// fixtures, run twice through fresh `Match` + fresh engines,
/// produces a **byte-identical** serialized event stream, identical
/// per-hand terminals, and identical final scores.
#[test]
fn determinism_pins() {
    let root = Path::new("testdata/game");
    assert!(root.is_dir(), "testdata/game/ is missing");
    for name in FIXTURES {
        let dir: PathBuf = root.join(name);
        let fixture = load_fixture(&dir, name);
        // Two full runs, each with its own fresh match and engines.
        let (events_a, terminals_a, scores_a) = run_fixture(&fixture);
        let (events_b, terminals_b, scores_b) = run_fixture(&fixture);
        // NFR-1: same inputs → byte-identical event stream.
        let bytes_a = serde_json::to_vec(&events_a).expect("the event stream serializes");
        let bytes_b = serde_json::to_vec(&events_b).expect("the event stream serializes");
        assert_eq!(
            bytes_a,
            bytes_b,
            "{name}: the serialized event streams are not byte-identical across runs ({} vs {} bytes)",
            bytes_a.len(),
            bytes_b.len()
        );
        assert_eq!(
            terminals_a, terminals_b,
            "{name}: the per-hand terminal outcomes differ across runs"
        );
        assert_eq!(
            scores_a,
            scores_b,
            "{name}: the final scores differ across runs ({:?} vs {:?})",
            scores_a.map(Points::to_json),
            scores_b.map(Points::to_json)
        );
        eprintln!(
            "{name}: {} hand(s), {} events, {} bytes serialized — byte-identical across runs; terminals [{}]; final scores {:?}",
            fixture.walls.len(),
            events_a.len(),
            bytes_a.len(),
            terminals_a
                .iter()
                .map(terminal_name)
                .collect::<Vec<_>>()
                .join(", "),
            scores_a.map(Points::to_json),
        );
    }
}
