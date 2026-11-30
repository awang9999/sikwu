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
//! The `testdata/game/` section (meta/wall/commands/expected, driven
//! by the engine) lands in B1 — this harness only reports its state
//! until then.

#![cfg(feature = "serde")]

use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::Deserialize;
use sikwu::hand::{Hand, Seat};
use sikwu::meld::{Chow, Meld, MeldKind};
use sikwu::rules::Ruleset;
use sikwu::scoring::CompletedHand;
use sikwu::scoring::fans::{
    FaanContext, FanName, WinFlags, WinSource, best_scoring_shape, meets_minimum, total_fan,
};
use sikwu::scoring::payout::{Points, apply_liability, payout};
use sikwu::scoring::penalties::liability;
use sikwu::tile::{Flower, Honor, TileKind};

// -------------------------------------------------------------------
// input.json — the fixture data
// -------------------------------------------------------------------

/// `input.json`: the completed hand, the win context, and the table
/// rules.
#[derive(Deserialize)]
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
struct FixtureMeld {
    kind: String,
    tile: TileKind,
    source: Option<String>,
}

/// `win`: the win context. `WinSource` and `WinFlags` are not wire
/// types (the engine builds them), so this file owns their JSON shapes
/// (see the module docs).
#[derive(Deserialize)]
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
#[serde(rename_all = "snake_case")]
enum WinSourceJson {
    /// `"tsumo"` — self-draw.
    Tsumo,
    /// `{"ron": {...}}` — a win on a discard.
    Ron(Ron),
}

/// The `ron` payload of [`WinSourceJson`].
#[derive(Deserialize)]
struct Ron {
    /// The discarder (fixture short seat name).
    dealer_in: String,
    /// `true` if the "discard" was a kong tile (robbed kong).
    via_rob_kong: bool,
}

/// The JSON form of [`WinFlags`]: every field optional (missing =
/// `false`); an unknown name is a schema error.
#[derive(Deserialize)]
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

/// The game-side section (B1, T6.1.2): it will load
/// `testdata/game/<name>/` (meta/wall/commands/expected) and replay
/// the commands through the engine. Until the driver lands this
/// harness only reports the section's state.
#[test]
fn game_fixtures() {
    let root = Path::new("testdata/game");
    if !root.is_dir() {
        eprintln!(
            "game fixtures: testdata/game/ is absent — the game-side driver lands in B1; nothing to run"
        );
        return;
    }
    panic!("testdata/game/ exists but the game-side driver is not implemented yet (B1)");
}
