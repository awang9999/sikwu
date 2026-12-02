//! JSON fixture harness (Epic 6, T6.1.1 part 2 / A2, NFR-4).
//!
//! For every directory in `testdata/scoring/<name>/` this harness
//! loads `input.json` + `expected.json` with `serde_json` and
//! re-derives every expected value through the public scoring API —
//! the exact pipeline of `tests/scoring_fixtures.rs`, but with the
//! data coming from the JSON instead of Rust literals. That is the
//! point of the harness: it proves the committed JSON is in sync with
//! the Rust mirror (which stays — it pins the pipeline independently
//! of the files).
//!
//! Per fixture the full §9 pipeline runs in the mirror's order:
//! `CompletedHand::new` → `best_scoring_shape` → `FaanContext` →
//! `total_fan` → `meets_minimum` → `payout` → `liability` →
//! `apply_liability`. Asserted exactly: the fan list (names, order),
//! the post-cap `total_fan`, the points (quarter units), the per-seat
//! transfers (quarter units, index 0 = East), and the zero-sum of the
//! transfers. Any mismatch panics naming the fixture, the field, and
//! the expected vs actual values.
//!
//! Fixture schema of record (Conventions, `docs/tasks.md`):
//! `input.json` — `{concealed: [tile...], melds: [{kind, tile,
//! source}], win: {source, seat_wind, round_wind, flowers,
//! concealed_kong_broke_menzen, flags}, ruleset: {...}}`;
//! `expected.json` — `{fans: [{name, faan}...], total_fan, points,
//! transfers: [i64×4]}` (points and transfers in quarter units).
//!
//! Harness-owned wire notes (B2's game-side fixtures should follow
//! them): `WinSource` and `WinFlags` are engine-built inputs with no
//! serde, so this file owns their JSON shapes:
//! - `win.source` — `"tsumo"`, or for a ron `{"ron": {"dealer_in":
//!   <seat>, "via_rob_kong": bool}}` (externally tagged, snake_case —
//!   the shape a serde derive on `WinSource` would emit). All seven
//!   scoring fixtures are tsumo today; B2's fixtures use the ron form.
//! - `win.flags` — an object of `WinFlags` field names, each optional
//!   (missing = `false`); `{}` is a plain win. Unknown names are a
//!   schema error.
//!
//! Winds and seats use the fixture short names (`"E"`, `"S"`, `"W"`,
//! `"N"`); tiles and flowers use the pinned tile names (`TileKind`'s
//! serde); `ruleset` deserializes straight into `Ruleset` (A1 made it
//! derivable) and is passed through `validate()`.
//!
//! `testdata/game/<name>/` — game fixtures (T6.1.2): a full hand or
//! match replayed through the engine and asserted byte-for-value.
//! - `meta.json` — `{ruleset, round_wind, dealer}`, plus an optional
//!   `initial_scores` (the entering per-seat scores in points, a
//!   flat table of zeros when absent) used as the match's starting
//!   scores. (The ruleset is serde-derived and validated; winds and
//!   the dealer use the fixture short names `"E"`/`"S"`/`"W"`/`"N"`.)
//! - `wall.json` — 144 tile **names** (pinned `TileKind` names). A
//!   single-hand fixture is a flat array; a multi-hand fixture is an
//!   array of one 144-name wall per hand. The fixture names kinds,
//!   not copies — the four copies of a kind are interchangeable,
//!   so the driver assigns canonical copies in first-appearance
//!   order (the first `3d` in the wall is the smallest canonical
//!   `3d` ID; a fifth copy is a fixture error).
//! - `commands.json` — the command stream. Each entry is a serde
//!   `Command` object; an entry may carry an `expected_error` field
//!   pinning the `CommandError` variant (snake_case) the engine must
//!   reject it with (the rejection emits no events and changes no
//!   state).
//!   single-hand only; a multi-hand fixture embeds its per-hand
//!   command streams in `expected.json`'s `hands`.
//! - `expected.json` — single-hand: `{events, terminal,
//!   final_scores}`; multi-hand: `{hands: [{commands, events,
//!   terminal, ...}, ...], final_scores}`. Each multi-hand entry may
//!   pin the setup the match issues for the hand — `dealer` and
//!   `wind` (fixture short names, asserted against
//!   `Match::next_setup`'s result) — and a multi-hand fixture may
//!   carry a top-level `game_over` (bool) pinning the match's
//!   termination state after the last hand (FR-M3). `events` is the
//!   full stream (deal through terminal) in the stable serde event
//!   form, compared
//!   as values in order; `final_scores` is the cumulative per-seat
//!   score (points) after the last hand from a flat table — the
//!   driver accumulates exactly the match layer's amounts (the
//!   terminal's `transfers` or `penalty` per hand; a draw moves
//!   nothing). The game is driven through `Match` so the score
//!   progression is the match layer's, not the driver's.

#![cfg(feature = "serde")]

use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::Deserialize;
use sikwu::Match;
use sikwu::command::Command;
use sikwu::engine::{CommandError, Engine};
use sikwu::event::{Event, EventKind};
use sikwu::hand::{Hand, Seat};
use sikwu::meld::{Chow, Meld, MeldKind};
use sikwu::observation::Observation;
use sikwu::phase::Outcome;
use sikwu::rules::Ruleset;
use sikwu::scoring::CompletedHand;
use sikwu::scoring::fans::{
    FaanContext, FanName, WinFlags, WinSource, best_scoring_shape, meets_minimum, total_fan,
};
use sikwu::scoring::payout::{Points, apply_liability, payout};
use sikwu::scoring::penalties::liability;
use sikwu::tile::TileId;
use sikwu::tile::{Flower, Honor, TileKind};

// -------------------------------------------------------------------
// input.json — the fixture data
// -------------------------------------------------------------------

/// `input.json`: the completed hand, the win context, and the table
/// rules.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    /// `concealed`: the winner's concealed tiles (pinned names).
    concealed: Vec<TileKind>,
    /// `melds`: the exposed melds in completion order.
    melds: Vec<FixtureMeld>,
    /// `win`: the win context.
    win: Win,
    /// `ruleset`: the table rules (serde-derived `Ruleset`).
    ruleset: Ruleset,
}

/// One `melds[]` entry. For a chow `tile` is the **middle** tile of
/// the run (the run is rebuilt around it); for a pung it is the tile
/// of the set. `source` is the fixture short seat name of the
/// discarder (`null` for self-declared melds).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureMeld {
    kind: String,
    tile: TileKind,
    source: Option<String>,
}

/// `win`: the win context. `WinSource` and `WinFlags` are not wire
/// types (the engine builds them), so this file owns their JSON shapes
/// (see the module docs).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Win {
    /// `"tsumo"`, or `{"ron": {"dealer_in": <seat>, "via_rob_kong":
    /// bool}}`.
    source: WinSourceJson,
    /// The winner's seat wind (fixture short name).
    seat_wind: String,
    /// The prevailing (round) wind (fixture short name).
    round_wind: String,
    /// The winner's flower rack (pinned flower names).
    flowers: Vec<String>,
    /// Whether a concealed kong broke the winner's fully-concealed
    /// (menzen) hand.
    concealed_kong_broke_menzen: bool,
    /// The winning-condition flags (an object of `WinFlags` field
    /// names, each optional; `{}` = a plain win).
    flags: Flags,
}

/// The JSON form of [`WinSource`] (externally tagged, snake_case).
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum WinSourceJson {
    /// `"tsumo"` — self-draw.
    Tsumo,
    /// `{"ron": {...}}` — a win on a discard.
    Ron(Ron),
}

/// The `ron` payload of [`WinSourceJson`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ron {
    /// The discarder (fixture short seat name).
    dealer_in: String,
    /// `true` if the "discard" was a kong tile (robbed kong).
    via_rob_kong: bool,
}

/// The JSON form of [`WinFlags`]: every field optional (missing =
/// `false`); an unknown name is a schema error.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Flags {
    last_tile: Option<bool>,
    on_kong_replacement: Option<bool>,
    on_kong_replacement_of_kong: Option<bool>,
    on_flower_replacement: Option<bool>,
    heavenly: Option<bool>,
    earthly: Option<bool>,
    robbed_kong: Option<bool>,
}

impl Flags {
    /// To the engine's [`WinFlags`] (missing = `false`).
    fn into_flags(self) -> WinFlags {
        WinFlags {
            last_tile: self.last_tile.unwrap_or(false),
            on_kong_replacement: self.on_kong_replacement.unwrap_or(false),
            on_kong_replacement_of_kong: self.on_kong_replacement_of_kong.unwrap_or(false),
            on_flower_replacement: self.on_flower_replacement.unwrap_or(false),
            heavenly: self.heavenly.unwrap_or(false),
            earthly: self.earthly.unwrap_or(false),
            robbed_kong: self.robbed_kong.unwrap_or(false),
        }
    }
}

// -------------------------------------------------------------------
// expected.json — the values the harness re-derives
// -------------------------------------------------------------------

/// `expected.json`: the scoring outcomes the §9 pipeline must
/// reproduce exactly.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    /// `fans`: the fan list (name, faan) in `FAN_TABLE` order.
    fans: Vec<FanEntry>,
    /// `total_fan`: the post-cap total.
    total_fan: u8,
    /// `points`: the hand's value in quarter-point units.
    points: i64,
    /// `transfers`: per-seat net change (quarter units, index 0 =
    /// East), after liability.
    transfers: [i64; 4],
}

/// One `fans[]` entry — the fan's stable name and its faan value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FanEntry {
    name: FanName,
    faan: u8,
}

// -------------------------------------------------------------------
// JSON → engine types
// -------------------------------------------------------------------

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

/// The fixture wind names to a wind (winds only — seat and round
/// winds are winds).
fn wind_of(fixture: &str, name: &str) -> Honor {
    match name {
        "E" => Honor::East,
        "S" => Honor::South,
        "W" => Honor::West,
        "N" => Honor::North,
        other => panic!("{fixture}: a wind is one of E/S/W/N (got {other:?})"),
    }
}

/// The winner is the seat of the fixture's `seat_wind`.
fn seat_of_wind(fixture: &str, wind: Honor) -> Seat {
    match wind {
        Honor::East => Seat::East,
        Honor::South => Seat::South,
        Honor::West => Seat::West,
        Honor::North => Seat::North,
        _ => panic!("{fixture}: a seat wind is a wind"),
    }
}

/// The fixture's `win.source` to an engine [`WinSource`].
fn source_of(fixture: &str, source: WinSourceJson) -> WinSource {
    match source {
        WinSourceJson::Tsumo => WinSource::Tsumo,
        WinSourceJson::Ron(ron) => WinSource::Ron {
            dealer_in: seat_of(fixture, &ron.dealer_in),
            via_rob_kong: ron.via_rob_kong,
        },
    }
}

/// The fixture's flower names to [`Flower`]s (pinned tile names).
fn flowers_of(fixture: &str, names: &[String]) -> Vec<Flower> {
    names
        .iter()
        .map(|name| match TileKind::from_str(name) {
            Ok(TileKind::Flower(flower)) => flower,
            Ok(kind) => {
                panic!("{fixture}: {name:?} is a tile name but not a flower (it is {kind:?})")
            }
            Err(e) => panic!("{fixture}: invalid tile name {name:?}: {e}"),
        })
        .collect()
}

/// One `commands.json` entry: a [`Command`], optionally with an
/// `expected_error` pinning the [`CommandError`] variant (the
/// snake_case variant name) the engine must reject it with.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandEntry {
    /// The command (serde `Command` names; the `expected_error`
    /// key is not part of it).
    #[serde(flatten)]
    command: Command,
    /// The pinned rejection variant, or `None` (the command must be
    /// accepted). A rejection emits no events and changes no state.
    expected_error: Option<String>,
}

/// The snake_case name of a [`CommandError`] variant (for the
/// `expected_error` pin).
fn error_name(err: &CommandError) -> &str {
    match err {
        CommandError::WrongPhase { .. } => "wrong_phase",
        CommandError::NotYourTurn { .. } => "not_your_turn",
        CommandError::InvalidTile { .. } => "invalid_tile",
        CommandError::ClaimUnavailable { .. } => "claim_unavailable",
        CommandError::BelowMinimumFaan { .. } => "below_minimum_faan",
        CommandError::BoatRuleBlocked { .. } => "boat_rule_blocked",
        CommandError::HandNotComplete { .. } => "hand_not_complete",
        _ => panic!("{err:?} has no snake_case pin name"),
    }
}

/// A fixture meld entry to a [`Meld`] — a chow's run is rebuilt
/// around its middle tile (exactly as the Rust mirror does).
fn meld_of(fixture: &str, entry: &FixtureMeld) -> Meld {
    let tile = entry.tile;
    let kind = match entry.kind.as_str() {
        "pung" => MeldKind::Pung,
        "chow" => {
            let TileKind::Suited(suit, rank) = tile else {
                panic!("{fixture}: a chow tile is suited (got {tile:?})");
            };
            MeldKind::Chow(
                Chow::try_new([
                    TileKind::Suited(suit, rank - 1),
                    tile,
                    TileKind::Suited(suit, rank + 1),
                ])
                .unwrap_or_else(|e| panic!("{fixture}: a valid chow around the middle tile: {e}")),
            )
        }
        other => panic!("{fixture}: unknown meld kind {other:?}"),
    };
    Meld {
        kind,
        tile,
        source: entry.source.as_deref().map(|name| seat_of(fixture, name)),
    }
}

/// The concealed hand from the fixture's tile kinds.
fn hand_from(fixture: &str, kinds: &[TileKind]) -> Hand {
    let mut hand = Hand::new();
    for kind in kinds {
        hand.add(*kind)
            .unwrap_or_else(|e| panic!("{fixture}: the hand accepts the tile: {e}"));
    }
    hand
}

// -------------------------------------------------------------------
// The §9 pipeline for one fixture
// -------------------------------------------------------------------

/// Run the full §9 pipeline for one `testdata/scoring/<name>/`
/// directory and assert every expected value.
fn run_fixture(fixture: &str, dir: &Path) {
    let input: Input = load(fixture, dir, "input.json");
    let expected: Expected = load(fixture, dir, "expected.json");

    let rules = input.ruleset;
    rules
        .validate()
        .unwrap_or_else(|e| panic!("{fixture}: invalid ruleset: {e}"));

    let hand = CompletedHand::new(
        hand_from(fixture, &input.concealed),
        input
            .melds
            .iter()
            .map(|entry| meld_of(fixture, entry))
            .collect(),
    )
    .unwrap_or_else(|e| panic!("{fixture}: not a valid completed hand: {e}"));

    let source = source_of(fixture, input.win.source);
    let flowers = flowers_of(fixture, &input.win.flowers);
    let flags = input.win.flags.into_flags();
    let seat_wind = wind_of(fixture, &input.win.seat_wind);
    let round_wind = wind_of(fixture, &input.win.round_wind);

    // The best shape (FR-V6) — the shared selection, as the mirror
    // runs it.
    let choice = best_scoring_shape(
        &hand,
        seat_wind,
        round_wind,
        &flowers,
        source,
        flags,
        input.win.concealed_kong_broke_menzen,
    )
    .unwrap_or_else(|| panic!("{fixture}: the hand is not a win"));

    let ctx = FaanContext {
        hand: &hand,
        best: choice.as_borrowed(),
        seat_wind,
        round_wind,
        flowers: &flowers,
        source,
        flags,
        concealed_kong_broke_menzen: input.win.concealed_kong_broke_menzen,
    };

    // §9 steps 2–3: collect the fans, clamp to the cap, check the
    // minimum.
    let total = total_fan(&ctx, rules.fan_cap);
    let expected_fans: Vec<(FanName, u8)> =
        expected.fans.iter().map(|f| (f.name, f.faan)).collect();
    assert_eq!(
        total.items, expected_fans,
        "{fixture}: fan list (names, order) — expected {expected_fans:?}, got {:?}",
        total.items,
    );
    assert_eq!(
        total.total, expected.total_fan,
        "{fixture}: total_fan (post-cap) — expected {}, got {}",
        expected.total_fan, total.total,
    );
    assert!(
        meets_minimum(&ctx, &rules),
        "{fixture}: the post-cap total must meet min_fan",
    );

    // §9 steps 4–5: the points, the zero-sum transfers, and the
    // liability redirection (tsumo only — `liability` returns `None`
    // on a ron).
    let winner = seat_of_wind(fixture, seat_wind);
    let mut pay = payout(winner, total.total, &rules, &source)
        .unwrap_or_else(|e| panic!("{fixture}: payout failed: {e}"));
    let liable = liability(&ctx, &rules);
    apply_liability(&mut pay, liable);
    assert_eq!(
        pay.points,
        Points::new(expected.points),
        "{fixture}: points (quarter units) — expected {}, got {}",
        expected.points,
        pay.points.quarter_points(),
    );
    let transfers = pay.transfers.map(Points::quarter_points);
    assert_eq!(
        transfers, expected.transfers,
        "{fixture}: transfers (quarter units, index 0 = East) — expected {:?}, got {transfers:?}",
        expected.transfers,
    );
    assert_eq!(
        transfers.iter().sum::<i64>(),
        0,
        "{fixture}: the transfers are zero-sum (got {})",
        transfers.iter().sum::<i64>(),
    );
}

/// The fixture directories under `testdata/scoring/` (sorted, so the
/// failure order is stable).
fn fixture_dirs(root: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(root).unwrap_or_else(|e| panic!("cannot read {root:?}: {e}"));
    let mut dirs: Vec<PathBuf> = entries
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("cannot read a directory entry: {e}"))
                .path()
        })
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    dirs
}

// -------------------------------------------------------------------
// Tests
// -------------------------------------------------------------------

/// Every `testdata/scoring/<name>/` fixture loads through
/// `serde_json` and re-derives its `expected.json` exactly through
/// the public API. This is the JSON half of the T6.1.1 pair: the
/// Rust mirror (`tests/scoring_fixtures.rs`) stays, pinning the
/// pipeline independently of the files; this harness pins the files.
#[test]
fn scoring_fixtures_load_and_match_the_public_api() {
    let root = Path::new("testdata/scoring");
    assert!(root.is_dir(), "testdata/scoring/ is missing");
    let dirs = fixture_dirs(root);
    assert!(
        !dirs.is_empty(),
        "testdata/scoring/ has no fixture directories"
    );
    for dir in dirs {
        let fixture = dir
            .file_name()
            .expect("a fixture directory has a name")
            .to_string_lossy()
            .into_owned();
        run_fixture(&fixture, &dir);
    }
}

// -------------------------------------------------------------------
// testdata/game/<name>/ — the game fixtures (T6.1.2)
// -------------------------------------------------------------------

/// `meta.json`: the table rules, the prevailing wind, the dealer,
/// and the optional entering scores.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GameMeta {
    /// The table rules (serde-derived `Ruleset`).
    ruleset: Ruleset,
    /// The prevailing (round) wind (fixture short name).
    round_wind: String,
    /// The dealer (fixture short name).
    dealer: String,
    /// The entering per-seat scores (points, index 0 = East).
    /// Optional — a flat table of zeros when absent.
    initial_scores: Option<[Points; 4]>,
}

/// One `hands[]` entry of a multi-hand `expected.json`: the hand's
/// command stream, its full event stream, its terminal outcome, and
/// optional pins on the setup the match issues for the hand.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GameHand {
    /// The hand's command stream (see `CommandEntry`).
    commands: Vec<CommandEntry>,
    /// The hand's full event stream (deal through terminal).
    events: Vec<Event>,
    /// The hand's terminal outcome.
    terminal: Outcome,
    /// The dealer pin (fixture short name), asserted against the
    /// setup `next_setup` issues. Absent = no pin.
    dealer: Option<String>,
    /// The prevailing-wind pin (fixture short name), asserted
    /// against the setup `next_setup` issues. Absent = no pin.
    wind: Option<String>,
}

/// `expected.json`: single-hand (`events` + `terminal`, the command
/// stream is the separate `commands.json`), or multi-hand (`hands`).
/// `final_scores` is the cumulative per-seat score (points) after
/// the last hand, from a flat table.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GameExpected {
    /// Single-hand: the full event stream (deal through terminal).
    events: Option<Vec<Event>>,
    /// Single-hand: the terminal outcome.
    terminal: Option<Outcome>,
    /// The cumulative per-seat score (points) after the last hand.
    final_scores: [Points; 4],
    /// Multi-hand: the per-hand streams (one entry per hand).
    hands: Option<Vec<GameHand>>,
    /// The match's termination state after the last hand (FR-M3,
    /// `Match::game_over`). Absent = no pin.
    game_over: Option<bool>,
}

/// `wall.json` to one wall per hand: a flat `[name × 144]` is a
/// single hand; an array of arrays is one 144-name wall per hand.
fn walls_of(fixture: &str, dir: &Path) -> Vec<Vec<String>> {
    let path = dir.join("wall.json");
    let text = fs::read_to_string(&path)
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

/// One wall of 144 tile names to canonical [`TileId`]s (see the
/// module docs for the copy-assignment rule).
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

/// Assert two event streams are identical; on a mismatch name the
/// first diverging index with both sides' events (the stable wire
/// form, pretty-printed).
fn assert_events(label: &str, expected: &[Event], actual: &[Event]) {
    if expected != actual {
        let first = expected
            .iter()
            .zip(actual)
            .position(|(e, a)| e != a)
            .unwrap_or_else(|| expected.len().min(actual.len()));
        let one = |event: Option<&Event>| {
            event
                .map(|e| serde_json::to_string_pretty(e).expect("an event serializes"))
                .unwrap_or_else(|| "<absent>".to_string())
        };
        panic!(
            "{label}: event stream diverges at index {first} (lengths: expected {} vs actual {})\nexpected:\n{}\nactual:\n{}",
            expected.len(),
            actual.len(),
            one(expected.get(first)),
            one(actual.get(first)),
        );
    }
}

/// Run one `testdata/game/<name>/` fixture: replay the command
/// stream(s) through the engine — via `Match`, so the score
/// progression is the match layer's — and assert the full event
/// stream, the terminal outcome, and the final scores exactly.
fn run_game_fixture(fixture: &str, dir: &Path) {
    let meta: GameMeta = load(fixture, dir, "meta.json");
    let rules = meta.ruleset;
    rules
        .validate()
        .unwrap_or_else(|e| panic!("{fixture}: invalid ruleset: {e}"));
    let round_wind = wind_of(fixture, &meta.round_wind);
    let dealer = seat_of(fixture, &meta.dealer);
    let expected: GameExpected = load(fixture, dir, "expected.json");

    assert!(
        expected.hands.is_some() != expected.events.is_some(),
        "{fixture}: expected.json is single-hand (events + terminal) or multi-hand (hands), exactly one form",
    );
    let walls = walls_of(fixture, dir);
    let hands: Vec<Vec<CommandEntry>> = match &expected.hands {
        Some(hands) => {
            assert_eq!(hands.len(), walls.len(), "{fixture}: one wall per hand");
            hands.iter().map(|hand| hand.commands.clone()).collect()
        }
        None => {
            assert_eq!(
                walls.len(),
                1,
                "{fixture}: a single-hand fixture has one wall"
            );
            vec![load(fixture, dir, "commands.json")]
        }
    };

    let initial_scores = meta.initial_scores.unwrap_or([Points::new(0); 4]);
    let mut match_ = Match::new(rules, dealer, round_wind, initial_scores);
    let hand_entries = expected.hands.as_deref();
    for (hand, (wall, commands)) in walls.iter().zip(hands).enumerate() {
        let label = format!("{fixture}/hand {hand}");
        let setup = match_.next_setup(wall_of(&label, wall));
        // Optional per-hand pins (multi-hand fixtures): the setup
        // `next_setup` issues must match the pinned dealer and wind
        // (FR-M2/FR-M3 bookkeeping, hand by hand).
        if let Some(entry) = hand_entries.map(|entries| &entries[hand]) {
            if let Some(name) = &entry.dealer {
                assert_eq!(
                    setup.dealer,
                    seat_of(&label, name),
                    "{label}: dealer pin — expected {name:?}, got {:?}",
                    setup.dealer
                );
            }
            if let Some(name) = &entry.wind {
                assert_eq!(
                    setup.round_wind,
                    wind_of(&label, name),
                    "{label}: wind pin — expected {name:?}, got {:?}",
                    setup.round_wind
                );
            }
        }
        let (mut engine, mut events) =
            Engine::begin_hand(setup).unwrap_or_else(|e| panic!("{label}: {e}"));
        for entry in commands {
            match entry.expected_error {
                Some(expected_error) => {
                    // A rejection must change no state: snapshot the
                    // four seats' public observations before the
                    // apply and assert equality after the Err (the
                    // fuzz twin pins the same property over 170k
                    // rejected steps).
                    let before: [Observation; 4] = [
                        engine.observe(Seat::East),
                        engine.observe(Seat::South),
                        engine.observe(Seat::West),
                        engine.observe(Seat::North),
                    ];
                    let err = match engine.apply(entry.command) {
                        Ok(_) => panic!(
                            "{label}: command {:?} was accepted, but the fixture pins the rejection {expected_error:?}",
                            entry.command
                        ),
                        Err(err) => err,
                    };
                    assert_eq!(
                        error_name(&err),
                        expected_error,
                        "{label}: command {:?} rejected {err:?}, but the fixture pins {expected_error:?}",
                        entry.command,
                    );
                    let after: [Observation; 4] = [
                        engine.observe(Seat::East),
                        engine.observe(Seat::South),
                        engine.observe(Seat::West),
                        engine.observe(Seat::North),
                    ];
                    assert_eq!(
                        before, after,
                        "{label}: the rejected command {:?} changed observable state",
                        entry.command,
                    );
                }
                None => {
                    events.extend(engine.apply(entry.command).unwrap_or_else(|e| {
                        panic!("{label}: command {:?} rejected: {e}", entry.command)
                    }));
                }
            }
        }
        let terminal = match events.last().map(|event| &event.kind) {
            Some(EventKind::Terminal { outcome }) => outcome,
            _ => panic!("{label}: the command stream does not end in a terminal event"),
        };

        let (expected_events, expected_terminal) = match &expected.hands {
            Some(hands) => (&hands[hand].events, &hands[hand].terminal),
            None => (
                expected
                    .events
                    .as_ref()
                    .expect("a single-hand fixture has events"),
                expected
                    .terminal
                    .as_ref()
                    .expect("a single-hand fixture has a terminal"),
            ),
        };
        assert_events(&label, expected_events, &events);
        assert_eq!(
            terminal, expected_terminal,
            "{label}: terminal outcome — expected {expected_terminal:?}, got {terminal:?}",
        );

        // The match layer applies exactly the terminal's transfers
        // (a win) or penalty (a false win) and books the hand
        // (dealer/wind per FR-M2/FR-M3); the final-score check
        // below reads the match layer's own `scores` — no shadow
        // accumulation in the driver.
        match_.record(terminal);
    }
    assert_eq!(
        match_.scores,
        expected.final_scores,
        "{fixture}: final scores (the match layer's own bookkeeping) — expected {:?}, got {:?}",
        expected.final_scores.map(Points::to_json),
        match_.scores.map(Points::to_json),
    );
    if let Some(game_over) = expected.game_over {
        assert_eq!(
            match_.game_over(),
            game_over,
            "{fixture}: game_over (FR-M3) — expected {game_over}, got {}",
            match_.game_over()
        );
    }
}

/// Every `testdata/game/<name>/` fixture replays through the engine
/// via `Match` and matches its committed event stream, terminal
/// outcome, and final scores exactly (NFR-4, T6.1.2). While the
/// section is absent this reports it and passes.
#[test]
fn game_fixtures() {
    let root = Path::new("testdata/game");
    if !root.is_dir() {
        eprintln!("game fixtures: testdata/game/ is absent — nothing to run");
        return;
    }
    for dir in fixture_dirs(root) {
        let fixture = dir
            .file_name()
            .expect("a fixture directory has a name")
            .to_string_lossy()
            .into_owned();
        run_game_fixture(&fixture, &dir);
    }
}
