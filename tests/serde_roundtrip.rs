//! Serde round-trip and byte-stability pins for the public wire
//! surface (Epic 6, T6.1.1 part 1, NFR-4).
//!
//! Three layers:
//!
//! 1. **Round-trip** — every public wire type serializes to JSON and
//!    back to an equal value, with canonical instances covering every
//!    variant.
//! 2. **Byte-stability** — one canonical [`Observation`] (the
//!    terminal of the demo's scenario-1 tsumo hand, as the non-winner
//!    North sees it) and one canonical [`Event`] (its `Terminal`
//!    event) must serialize byte-identically to the committed
//!    snapshots in `testdata/serde/`. A byte difference is a
//!    wire-format change: a deliberate format decision (NFR-4; the
//!    names are stable from T6.1.1 onward — Conventions in
//!    `docs/tasks.md`).
//! 3. **Privacy pin** — a serialized observation of a non-konger
//!    seat must not leak the tile name of a concealed kong (FR-K4
//!    opacity on the wire: a concealed kong's `MeldView.tile` is
//!    `null` for every non-owner).
//!
//! Engine values are built through the public API only
//! (`Engine::begin_hand` + `Engine::apply` + `Engine::observe`) — the
//! same path a real game takes.

#![cfg(feature = "serde")]

use std::str::FromStr;

use sikwu::command::{Command, KongKind};
use sikwu::engine::{CommandError, Engine, HandSetup};
use sikwu::event::{Event, EventKind};
use sikwu::hand::Seat;
use sikwu::meld::{Chow, Meld, MeldKind};
use sikwu::observation::{ClaimOption, MeldView, Observation, RevealedHand, WallCounts};
use sikwu::phase::{Outcome, Phase, PhasePublic, TurnSource, Winner};
use sikwu::rules::{FalseWin, Liability, LiabilityPattern, RonPayer, Ruleset, Spicy};
use sikwu::scoring::fans::{FaanTotal, FanName};
use sikwu::scoring::payout::{Payout, Points};
use sikwu::tile::{Flower, Honor, Suit, TileId, TileKind};

/// Parse a pinned tile name (the same names the wire format uses).
fn kind(name: &str) -> TileKind {
    TileKind::from_str(name).expect("test tile names are valid")
}

/// Serialize to JSON, deserialize back, and require equality.
fn roundtrip<T>(value: T, label: &str) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json =
        serde_json::to_string(&value).unwrap_or_else(|e| panic!("{label}: serialize failed: {e}"));
    let back: T = serde_json::from_str(&json)
        .unwrap_or_else(|e| panic!("{label}: deserialize failed: {json}: {e}"));
    assert_eq!(back, value, "{label}: round-trip changed the value");
    back
}

// -------------------------------------------------------------------
// tile module
// -------------------------------------------------------------------

#[test]
fn tile_kind_round_trips_as_pinned_names() {
    // The pinned fixture names (Conventions) are the wire names: every
    // kind serializes to exactly its name string, and parses back.
    let all: Vec<TileKind> = TileKind::all().to_vec();
    for tile in &all {
        let json = serde_json::to_string(tile).expect("a tile kind serializes");
        assert_eq!(
            json,
            format!("\"{tile}\""),
            "the wire name is the pinned name"
        );
    }
    let back: Vec<TileKind> =
        serde_json::from_str(&serde_json::to_string(&all).expect("the array serializes"))
            .expect("the array deserializes");
    assert_eq!(back, all);
    // A name the parser rejects is rejected on the wire too.
    assert!(serde_json::from_str::<TileKind>("\"X\"").is_err());
    assert!(serde_json::from_str::<TileKind>("\"1x\"").is_err());
}

#[test]
fn tile_id_round_trips_and_rejects_non_canonical() {
    // The canonical ID number is the wire value (lossless identity).
    let all: Vec<TileId> = TileId::all().to_vec();
    let back: Vec<TileId> =
        serde_json::from_str(&serde_json::to_string(&all).expect("the array serializes"))
            .expect("the array deserializes");
    assert_eq!(back, all);
    assert_eq!(serde_json::to_string(&TileId(7)).expect("serializes"), "7");
    assert_eq!(
        serde_json::to_string(&TileId(143)).expect("serializes"),
        "143"
    );
    // Non-canonical IDs are rejected at the deserialization boundary.
    assert!(serde_json::from_str::<TileId>("144").is_err());
    assert!(serde_json::from_str::<TileId>("999").is_err());
    assert!(serde_json::from_str::<TileId>("-1").is_err());
}

#[test]
fn seat_honor_flower_suit_round_trip_snake_case() {
    for (seat, name) in [
        (Seat::East, "east"),
        (Seat::South, "south"),
        (Seat::West, "west"),
        (Seat::North, "north"),
    ] {
        assert_eq!(
            serde_json::to_string(&seat).expect("serializes"),
            format!("\"{name}\"")
        );
        let back: Seat = serde_json::from_str(&format!("\"{name}\"")).expect("deserializes");
        assert_eq!(back, seat);
    }
    for (honor, name) in [
        (Honor::East, "east"),
        (Honor::South, "south"),
        (Honor::West, "west"),
        (Honor::North, "north"),
        (Honor::Red, "red"),
        (Honor::Green, "green"),
        (Honor::White, "white"),
    ] {
        assert_eq!(
            serde_json::to_string(&honor).expect("serializes"),
            format!("\"{name}\"")
        );
        let back: Honor = serde_json::from_str(&format!("\"{name}\"")).expect("deserializes");
        assert_eq!(back, honor);
    }
    for (flower, name) in [
        (Flower::Spring, "spring"),
        (Flower::Summer, "summer"),
        (Flower::Autumn, "autumn"),
        (Flower::Winter, "winter"),
        (Flower::Plum, "plum"),
        (Flower::Orchid, "orchid"),
        (Flower::Chrysanthemum, "chrysanthemum"),
        (Flower::Bamboo, "bamboo"),
    ] {
        assert_eq!(
            serde_json::to_string(&flower).expect("serializes"),
            format!("\"{name}\"")
        );
        let back: Flower = serde_json::from_str(&format!("\"{name}\"")).expect("deserializes");
        assert_eq!(back, flower);
    }
    for (suit, name) in [
        (Suit::Dots, "dots"),
        (Suit::Bamboo, "bamboo"),
        (Suit::Characters, "characters"),
    ] {
        assert_eq!(
            serde_json::to_string(&suit).expect("serializes"),
            format!("\"{name}\"")
        );
        let back: Suit = serde_json::from_str(&format!("\"{name}\"")).expect("deserializes");
        assert_eq!(back, suit);
    }
}

// -------------------------------------------------------------------
// meld module
// -------------------------------------------------------------------

#[test]
fn chow_round_trips_as_three_names() {
    let chow = Chow::try_new([kind("1d"), kind("2d"), kind("3d")]).expect("a legal chow");
    let json = serde_json::to_string(&chow).expect("serializes");
    assert_eq!(json, r#"["1d","2d","3d"]"#);
    let back: Chow = serde_json::from_str(&json).expect("deserializes");
    assert_eq!(back, chow);
    // Invalid triples are rejected at the deserialization boundary —
    // the same validation as `Chow::try_new` (a chow out of the wire
    // is always a legal chow).
    assert!(
        serde_json::from_str::<Chow>(r#"["8d","9d","1d"]"#).is_err(),
        "not consecutive"
    );
    assert!(
        serde_json::from_str::<Chow>(r#"["1d","2s","3d"]"#).is_err(),
        "mixed suits"
    );
    assert!(
        serde_json::from_str::<Chow>(r#"["1d","2d"]"#).is_err(),
        "too short"
    );
    assert!(
        serde_json::from_str::<Chow>(r#"["1d","2d","3d","4d"]"#).is_err(),
        "too long"
    );
    assert!(
        serde_json::from_str::<Chow>(r#"["1d","2d","x"]"#).is_err(),
        "bad name"
    );
}

#[test]
fn meld_kind_and_meld_round_trip() {
    let chow = Chow::try_new([kind("2d"), kind("3d"), kind("4d")]).expect("a legal chow");
    let kinds = [
        MeldKind::Chow(chow),
        MeldKind::Pung,
        MeldKind::Kong { concealed: true },
        MeldKind::Kong { concealed: false },
    ];
    let back: Vec<MeldKind> = roundtrip(kinds.to_vec(), "Vec<MeldKind>");
    assert_eq!(back, kinds.to_vec());
    // The externally tagged, snake_case shape.
    assert_eq!(
        serde_json::to_string(&MeldKind::Kong { concealed: true }).expect("serializes"),
        r#"{"kong":{"concealed":true}}"#
    );
    let melds = vec![
        Meld {
            kind: MeldKind::Chow(chow),
            tile: kind("3d"),
            source: Some(Seat::West),
        },
        Meld {
            kind: MeldKind::Pung,
            tile: kind("Red"),
            source: Some(Seat::East),
        },
        Meld {
            kind: MeldKind::Kong { concealed: true },
            tile: kind("Green"),
            source: None,
        },
        Meld {
            kind: MeldKind::Kong { concealed: false },
            tile: kind("White"),
            source: Some(Seat::North),
        },
    ];
    let back: Vec<Meld> = roundtrip(melds.clone(), "Vec<Meld>");
    assert_eq!(back, melds);
}

// -------------------------------------------------------------------
// command module
// -------------------------------------------------------------------

#[test]
fn command_round_trip_all_variants() {
    let commands = [
        Command::Discard {
            by: Seat::East,
            tile: kind("1d"),
        },
        Command::Tsumo { by: Seat::South },
        Command::Kong {
            by: Seat::West,
            kind: KongKind::Concealed,
            tile: kind("Red"),
        },
        Command::Kong {
            by: Seat::West,
            kind: KongKind::Added,
            tile: kind("9d"),
        },
        Command::Kong {
            by: Seat::West,
            kind: KongKind::Open,
            tile: kind("5m"),
        },
        Command::Chow {
            by: Seat::South,
            run: [kind("1d"), kind("2d"), kind("3d")],
        },
        Command::Pung { by: Seat::North },
        Command::Win { by: Seat::South },
        Command::Pass { by: Seat::East },
    ];
    let back: Vec<Command> = roundtrip(commands.to_vec(), "Vec<Command>");
    assert_eq!(back, commands.to_vec());
    // The externally tagged, snake_case shape (the stable names).
    assert_eq!(
        serde_json::to_string(&Command::Tsumo { by: Seat::South }).expect("serializes"),
        r#"{"tsumo":{"by":"south"}}"#
    );
    assert_eq!(
        serde_json::to_string(&Command::Kong {
            by: Seat::West,
            kind: KongKind::Concealed,
            tile: kind("Red")
        })
        .expect("serializes"),
        r#"{"kong":{"by":"west","kind":"concealed","tile":"Red"}}"#
    );
}

#[test]
fn command_error_round_trip_all_variants() {
    let errors = vec![
        CommandError::WrongPhase {
            by: Seat::East,
            command: Command::Tsumo { by: Seat::East },
        },
        CommandError::NotYourTurn {
            by: Seat::South,
            in_turn: Seat::East,
        },
        CommandError::InvalidTile {
            by: Seat::West,
            tile: kind("9d"),
        },
        CommandError::ClaimUnavailable {
            by: Seat::North,
            command: Command::Pung { by: Seat::North },
        },
        CommandError::BelowMinimumFaan {
            by: Seat::South,
            total: 2,
            min_fan: 3,
        },
        CommandError::BoatRuleBlocked {
            by: Seat::West,
            tile: kind("5s"),
        },
        CommandError::HandNotComplete { by: Seat::East },
    ];
    let back: Vec<CommandError> = roundtrip(errors.clone(), "Vec<CommandError>");
    assert_eq!(back, errors);
    // The server-echo shape (externally tagged, snake_case).
    assert_eq!(
        serde_json::to_string(&CommandError::NotYourTurn {
            by: Seat::South,
            in_turn: Seat::East
        })
        .expect("serializes"),
        r#"{"not_your_turn":{"by":"south","in_turn":"east"}}"#
    );
}

// -------------------------------------------------------------------
// rules module
// -------------------------------------------------------------------

#[test]
fn ruleset_round_trip_default_and_non_default() {
    let default = roundtrip(Ruleset::default(), "Ruleset::default");
    assert_eq!(default, Ruleset::default());

    // A non-default table: every field exercised, valid.
    let rules = Ruleset {
        min_fan: 0,
        fan_cap: 8,
        spicy: Spicy::Half,
        base_points_3_fan: 24, // a multiple of 12 (OneLimitHand below)
        ron_payer: RonPayer::DiscarderHalf,
        dealer_stays_on_draw: false,
        multiple_winners: false,
        seven_pairs: false,
        concealed_kong_breaks_concealed_hand: true,
        orphans_may_rob_concealed_kong: false,
        liability: Liability::from([
            LiabilityPattern::GreatWinds,
            LiabilityPattern::AllHonors,
            LiabilityPattern::FullFlush,
        ]),
        dead_wall: 0,
        false_win_penalty: FalseWin::OneLimitHand,
        boat_rule: false,
        claim_dealers_first_discard: false,
    };
    rules.validate().expect("the non-default ruleset is valid");
    let back: Ruleset = roundtrip(rules.clone(), "Ruleset (non-default)");
    assert_eq!(back, rules);
}

#[test]
fn ruleset_wire_names_match_the_fixture_format() {
    // The snake_case variant names the committed fixtures use.
    assert_eq!(
        serde_json::to_string(&Spicy::Full).expect("serializes"),
        r#""full""#
    );
    assert_eq!(
        serde_json::to_string(&Spicy::Half).expect("serializes"),
        r#""half""#
    );
    assert_eq!(
        serde_json::to_string(&RonPayer::DiscarderHalf).expect("serializes"),
        r#""discarder_half""#
    );
    assert_eq!(
        serde_json::to_string(&FalseWin::PayCapToAll).expect("serializes"),
        r#""pay_cap_to_all""#
    );
    assert_eq!(
        serde_json::to_string(&LiabilityPattern::GreatDragons).expect("serializes"),
        r#""great_dragons""#
    );
    // The liability set rides the committed fixture shape: a bare
    // JSON array of snake_case pattern names (sorted order).
    let value: serde_json::Value =
        serde_json::to_value(&Ruleset::default().liability).expect("serializes");
    assert_eq!(value, serde_json::json!(["great_dragons", "twelve_tile"]));
}

#[test]
fn committed_scoring_fixture_ruleset_parses_to_the_default() {
    // The committed fixtures are the wire-format contract (NFR-4, A2):
    // their `ruleset` objects must deserialize to the crate's types —
    // and the default table must round-trip to the fixture's default.
    let json =
        std::fs::read_to_string("testdata/scoring/three-fan-tsumo/input.json").expect("reads");
    let input: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
    let rules: Ruleset = serde_json::from_value(input["ruleset"].clone()).expect("parses");
    assert_eq!(rules, Ruleset::default());
}

// -------------------------------------------------------------------
// scoring module
// -------------------------------------------------------------------

#[test]
fn points_round_trip_exact_at_quarter_steps() {
    // Exact at every .25 step (the documented JSON conversion).
    for quarters in [0i64, 1, 32, 48, -3, -16, 24576, -24576] {
        let points = Points::new(quarters);
        let back: Points = roundtrip(points, "Points");
        assert_eq!(back, points);
    }
    // The documented f64 values.
    assert_eq!(
        serde_json::to_string(&Points::new(32)).expect("serializes"),
        "8.0"
    );
    assert_eq!(
        serde_json::to_string(&Points::new(1)).expect("serializes"),
        "0.25"
    );
    assert_eq!(
        serde_json::to_string(&Points::new(-3)).expect("serializes"),
        "-0.75"
    );
    // Non-quarter values and out-of-range values are rejected — no
    // rounding is ever performed (Conventions, money arithmetic).
    assert!(
        serde_json::from_str::<Points>("0.1").is_err(),
        "not a quarter point"
    );
    assert!(
        serde_json::from_str::<Points>("1.1").is_err(),
        "not a quarter point"
    );
    assert!(
        serde_json::from_str::<Points>("1e300").is_err(),
        "out of range"
    );
    assert!(
        serde_json::from_str::<Points>("-1e300").is_err(),
        "out of range"
    );
    assert!(
        serde_json::from_str::<Points>("18446744073709551615").is_err(),
        "out of range"
    );
}

#[test]
fn faan_total_and_fan_names_round_trip() {
    // Every fan name serializes to its fixture name (the Display
    // string — the same name the committed fixtures use).
    for (fan, name) in [
        (FanName::AllChows, "all_chows"),
        (FanName::AllPungs, "all_pungs"),
        (FanName::MixedOneSuit, "mixed_one_suit"),
        (FanName::FullFlush, "full_flush"),
        (FanName::MixedOrphans, "mixed_orphans"),
        (FanName::SmallDragons, "small_dragons"),
        (FanName::GreatDragons, "great_dragons"),
        (FanName::SmallWinds, "small_winds"),
        (FanName::SevenPairs, "seven_pairs"),
        (FanName::AllHonors, "all_honors"),
        (FanName::FourConcealedPungs, "four_concealed_pungs"),
        (FanName::AllOrphans, "all_orphans"),
        (FanName::NineGates, "nine_gates"),
        (FanName::GreatWinds, "great_winds"),
        (FanName::FourKongs, "four_kongs"),
        (FanName::ThirteenOrphans, "thirteen_orphans"),
        (FanName::SeatWind, "seat_wind"),
        (FanName::PrevailingWind, "prevailing_wind"),
        (FanName::RedDragon, "red_dragon"),
        (FanName::GreenDragon, "green_dragon"),
        (FanName::WhiteDragon, "white_dragon"),
        (FanName::NoFlowers, "no_flowers"),
        (FanName::OwnWindFlower, "own_wind_flower"),
        (FanName::OwnWindSeason, "own_wind_season"),
        (FanName::AllFourFlowers, "all_four_flowers"),
        (FanName::AllFourSeasons, "all_four_seasons"),
        (FanName::SelfPick, "self_pick"),
        (FanName::ConcealedHand, "concealed_hand"),
        (FanName::RobTheKong, "rob_the_kong"),
        (FanName::LastCatch, "last_catch"),
        (FanName::WinOnKong, "win_on_kong"),
        (FanName::KongOnKong, "kong_on_kong"),
        (FanName::Heavenly, "heavenly"),
        (FanName::Earthly, "earthly"),
    ] {
        assert_eq!(
            serde_json::to_string(&fan).expect("serializes"),
            format!("\"{name}\""),
            "the fan name is its fixture name"
        );
    }
    let total = FaanTotal {
        items: vec![
            (FanName::FullFlush, 6),
            (FanName::SelfPick, 1),
            (FanName::ConcealedHand, 1),
            (FanName::LastCatch, 1),
        ],
        raw: 9,
        total: 9,
        capped: false,
    };
    let back: FaanTotal = roundtrip(total.clone(), "FaanTotal");
    assert_eq!(back, total);
}

#[test]
fn payout_round_trip() {
    let payout = Payout {
        points: Points::new(32),
        transfers: [
            Points::new(96),
            Points::new(-32),
            Points::new(-32),
            Points::new(-32),
        ],
    };
    roundtrip(payout, "Payout");
    assert_eq!(
        serde_json::to_string(&payout).expect("serializes"),
        r#"{"points":8.0,"transfers":[24.0,-8.0,-8.0,-8.0]}"#
    );
}

// -------------------------------------------------------------------
// event / phase modules
// -------------------------------------------------------------------

#[test]
fn event_round_trip_all_kinds() {
    let kinds: Vec<EventKind> = vec![
        EventKind::HandStarted {
            dealer: Seat::East,
            round_wind: Honor::South,
        },
        EventKind::FlowerExposed {
            by: Seat::West,
            flower: Flower::Bamboo,
        },
        EventKind::Drew { by: Seat::North },
        EventKind::Discard {
            by: Seat::East,
            tile: kind("5d"),
        },
        EventKind::Pung {
            by: Seat::South,
            tile: kind("1d"),
            from: Seat::East,
        },
        EventKind::Chow {
            by: Seat::South,
            run: [kind("1d"), kind("2d"), kind("3d")],
            from: Seat::East,
        },
        EventKind::Kong {
            by: Seat::South,
            tile: kind("9d"),
            from: Seat::East,
        },
        EventKind::ConcealedKong { by: Seat::West },
        EventKind::AddedKong {
            by: Seat::West,
            tile: kind("8m"),
        },
        EventKind::RobKongWin {
            winner: Seat::North,
            konger: Seat::West,
            tile: kind("White"),
        },
        EventKind::Terminal {
            outcome: Outcome::Draw,
        },
    ];
    let events: Vec<Event> = kinds
        .iter()
        .enumerate()
        .map(|(i, k)| Event {
            seq: (i + 1) as u64,
            kind: k.clone(),
        })
        .collect();
    let back: Vec<Event> = roundtrip(events.clone(), "Vec<Event>");
    assert_eq!(back, events);
    // The externally tagged, snake_case shape (the stable names).
    assert_eq!(
        serde_json::to_string(&EventKind::Drew { by: Seat::East }).expect("serializes"),
        r#"{"drew":{"by":"east"}}"#
    );
    assert_eq!(
        serde_json::to_string(&EventKind::ConcealedKong { by: Seat::West }).expect("serializes"),
        r#"{"concealed_kong":{"by":"west"}}"#
    );
}

#[test]
fn outcome_and_winner_round_trip_all_variants() {
    let win = Outcome::Win {
        winners: vec![
            Winner {
                winner: Seat::East,
                items: vec![
                    (FanName::AllChows, 1),
                    (FanName::SelfPick, 1),
                    (FanName::ConcealedHand, 1),
                ],
                total: 3,
                points: Points::new(32),
            },
            Winner {
                winner: Seat::South,
                items: vec![(FanName::GreatDragons, 8), (FanName::SelfPick, 1)],
                total: 9,
                points: Points::new(2048),
            },
        ],
        // Zero-sum, in points (the tsumo split of the 4-fan hand).
        transfers: [
            Points::new(24 * 4),
            Points::new(-8 * 4),
            Points::new(-8 * 4),
            Points::new(-8 * 4),
        ],
    };
    let false_win = Outcome::FalseWin {
        by: Seat::South,
        penalty: [
            Points::new(8192),
            Points::new(-24576),
            Points::new(8192),
            Points::new(8192),
        ],
    };
    let outcomes = vec![Outcome::Draw, win, false_win];
    let back: Vec<Outcome> = roundtrip(outcomes.clone(), "Vec<Outcome>");
    assert_eq!(back, outcomes);
}

#[test]
fn turn_source_and_phase_public_round_trip() {
    for source in [
        TurnSource::Deal,
        TurnSource::Head,
        TurnSource::Tail,
        TurnSource::Claim,
    ] {
        let back: TurnSource = roundtrip(source, "TurnSource");
        assert_eq!(back, source);
    }
    assert_eq!(
        serde_json::to_string(&TurnSource::Claim).expect("serializes"),
        r#""claim""#
    );
    let phases: Vec<PhasePublic> = vec![
        PhasePublic::InTurn {
            seat: Seat::West,
            source: TurnSource::Claim,
        },
        PhasePublic::ClaimsOpen {
            discard: TileId(7),
            from: Seat::East,
        },
        PhasePublic::RobKongClaims {
            konger: Seat::South,
            tile: Some(kind("8m")),
        },
        PhasePublic::RobKongClaims {
            konger: Seat::South,
            tile: None,
        },
        PhasePublic::Terminal(Outcome::Draw),
    ];
    let back: Vec<PhasePublic> = roundtrip(phases.clone(), "Vec<PhasePublic>");
    assert_eq!(back, phases);
}

// -------------------------------------------------------------------
// observation module
// -------------------------------------------------------------------

#[test]
fn claim_option_round_trip_all_variants() {
    let options = vec![
        ClaimOption::Chow {
            run: [kind("1d"), kind("2d"), kind("3d")],
        },
        ClaimOption::Pung,
        ClaimOption::Kong,
        ClaimOption::Win,
        ClaimOption::Pass,
    ];
    let back: Vec<ClaimOption> = roundtrip(options.clone(), "Vec<ClaimOption>");
    assert_eq!(back, options);
}

#[test]
fn meld_view_wall_counts_revealed_hand_round_trip() {
    let views = vec![
        // A concealed kong, seen by a non-owner: the tile is hidden.
        MeldView {
            by: Seat::East,
            kind: MeldKind::Kong { concealed: true },
            tile: None,
            source: None,
        },
        // The same kong, seen by its owner: the tile is visible.
        MeldView {
            by: Seat::East,
            kind: MeldKind::Kong { concealed: true },
            tile: Some(kind("Red")),
            source: None,
        },
        MeldView {
            by: Seat::West,
            kind: MeldKind::Pung,
            tile: Some(kind("Green")),
            source: Some(Seat::East),
        },
        MeldView {
            by: Seat::North,
            kind: MeldKind::Chow(
                Chow::try_new([kind("2m"), kind("3m"), kind("4m")]).expect("a legal chow"),
            ),
            tile: Some(kind("3m")),
            source: Some(Seat::South),
        },
    ];
    let back: Vec<MeldView> = roundtrip(views.clone(), "Vec<MeldView>");
    assert_eq!(back, views);

    let counts = WallCounts {
        live_remaining: 73,
        dead_remaining: 13,
    };
    let back: WallCounts = roundtrip(counts, "WallCounts");
    assert_eq!(back, counts);

    let revealed = RevealedHand {
        winner: Seat::East,
        hand: vec![TileId(0), TileId(4), TileId(8), TileId(12), TileId(108)],
        melds: vec![MeldView {
            by: Seat::East,
            kind: MeldKind::Pung,
            tile: Some(kind("Red")),
            source: Some(Seat::West),
        }],
    };
    let back: RevealedHand = roundtrip(revealed.clone(), "RevealedHand");
    assert_eq!(back, revealed);
}

// -------------------------------------------------------------------
// canonical engine hand: round-trip + byte-stability snapshots
// -------------------------------------------------------------------

/// The canonical tsumo wall — the demo's scenario 1 (the T3.2.3
/// acceptance 1): East tsumos after one no-claim go-round on exactly
/// four fans (seat wind, red dragon, self-drawn, concealed; 16
/// points, the +24/−8/−8/−8 split).
fn canonical_tsumo_wall() -> [TileId; 144] {
    let mut wall = TileId::all();
    for &(a, b) in &[
        (1, 108),
        (2, 109),
        (3, 110),
        (16, 40),
        (17, 44),
        (18, 72),
        (19, 76),
        (32, 80),
        (33, 57),
        (34, 124),
        (35, 125),
        (48, 143),
        (52, 126),
    ] {
        wall.swap(a, b);
    }
    wall
}

/// The in-turn seat discards its first held kind (canonical order) —
/// the deterministic no-claim convention the acceptance tests and the
/// demo use.
fn discard_turn(engine: &mut Engine) {
    let seat = match engine.state().phase {
        Phase::InTurn { seat, .. } => seat,
        _ => panic!("expected InTurn"),
    };
    let tile = engine.state().players[seat.index()]
        .hand
        .iter()
        .next()
        .expect("the in-turn seat holds a tile")
        .0;
    engine
        .apply(Command::Discard { by: seat, tile })
        .expect("a discard is always legal in turn");
    pass_open_claims(engine);
}

/// Every eligible, not-yet-answered seat passes (in seat order) until
/// the claims phase closes.
fn pass_open_claims(engine: &mut Engine) {
    while matches!(engine.state().phase, Phase::ClaimsOpen { .. }) {
        let next_seat = engine
            .state()
            .claims
            .as_ref()
            .and_then(|claims| {
                (0..4).into_iter().find_map(|i| {
                    let s = Seat::from_index(i).expect("a valid seat");
                    (claims.eligible[s.index()].any() && !claims.answered[s.index()]).then_some(s)
                })
            })
            .expect("an open claims phase has an eligible seat to pass");
        engine
            .apply(Command::Pass { by: next_seat })
            .expect("a pass on an open claim is always legal");
    }
}

/// Play the canonical tsumo hand to its terminal and return the
/// engine plus the terminal event.
fn canonical_tsumo_terminal() -> (Engine, Event) {
    let setup = HandSetup {
        rules: Ruleset::default(),
        round_wind: Honor::South,
        dealer: Seat::East,
        wall: canonical_tsumo_wall(),
        scores: [Points::new(0); 4],
    };
    let (mut engine, _deal) = Engine::begin_hand(setup).expect("a valid setup");
    for _ in 0..4 {
        discard_turn(&mut engine);
    }
    let events = engine
        .apply(Command::Tsumo { by: Seat::East })
        .expect("the tsumo is legal in turn");
    let terminal = events
        .into_iter()
        .find(|e| matches!(e.kind, EventKind::Terminal { .. }))
        .expect("the tsumo ends the hand");
    (engine, terminal)
}

#[test]
fn observation_round_trips_from_a_live_engine_hand() {
    // The terminal observation of a NON-winner seat: it carries the
    // revealed winner hand, the rivers, the flowers, the wall counts,
    // and the terminal outcome with its fan items and point values.
    let (engine, _terminal) = canonical_tsumo_terminal();
    let observation = engine.observe(Seat::North);
    let back: Observation = roundtrip(observation.clone(), "Observation");
    assert_eq!(back, observation);
}

#[test]
fn observation_snapshot_is_byte_stable() {
    // WIRE-FORMAT DRIFT GUARD: the canonical observation must
    // serialize byte-identically to the committed snapshot. A
    // difference is a wire-format change — a breaking format decision
    // (NFR-4), never an incidental one.
    let (engine, _terminal) = canonical_tsumo_terminal();
    let observation = engine.observe(Seat::North);
    let actual = serde_json::to_string(&observation).expect("serializes");
    let expected = std::fs::read_to_string("testdata/serde/observation.json")
        .expect("reads testdata/serde/observation.json");
    assert_eq!(
        expected,
        actual + "\n",
        "WIRE-FORMAT DRIFT: the canonical Observation no longer matches \
         testdata/serde/observation.json — the wire format changed. \
         A change is a breaking format decision (NFR-4); update the \
         snapshot only with that decision."
    );
}

#[test]
fn event_snapshot_is_byte_stable() {
    // WIRE-FORMAT DRIFT GUARD (the event stream side): the canonical
    // terminal event must serialize byte-identically to the committed
    // snapshot.
    let (_engine, terminal) = canonical_tsumo_terminal();
    let actual = serde_json::to_string(&terminal).expect("serializes");
    let expected = std::fs::read_to_string("testdata/serde/event.json")
        .expect("reads testdata/serde/event.json");
    assert_eq!(
        expected,
        actual + "\n",
        "WIRE-FORMAT DRIFT: the canonical terminal Event no longer matches \
         testdata/serde/event.json — the wire format changed. A change is a \
         breaking format decision (NFR-4); update the snapshot only with \
         that decision."
    );
}

// -------------------------------------------------------------------
// privacy pin (FR-K4 on the wire)
// -------------------------------------------------------------------

#[test]
fn concealed_kong_name_never_reaches_a_non_kongers_wire_format() {
    // FR-K4 opacity, pinned on the wire format: with a concealed kong
    // present, a non-konger seat's serialized observation contains no
    // occurrence of the kong's tile name (its `MeldView.tile`
    // serializes as `null`), while the konger's own observation does
    // name it.
    let mut wall = TileId::all();
    // East's first packet (deal slots 0–3) holds the 8m quad.
    for (slot, copy) in [0usize, 1, 2, 3].into_iter().zip(100..104) {
        wall.swap(slot, copy);
    }
    // Keep the tail (kong replacement) flower-free: the 8 flowers
    // move into the live stream (positions 120–127), so the
    // replacement is a plain tile.
    for i in 0..8 {
        wall.swap(136 + i, 120 + i);
    }
    let setup = HandSetup {
        rules: Ruleset::default(),
        round_wind: Honor::East,
        dealer: Seat::East,
        wall,
        scores: [Points::new(0); 4],
    };
    let (mut engine, _deal) = Engine::begin_hand(setup).expect("a valid setup");
    engine
        .apply(Command::Kong {
            by: Seat::East,
            kind: KongKind::Concealed,
            tile: kind("8m"),
        })
        .expect("the concealed kong is legal on the deal turn");
    // The house allows robbing (the default): the kong forms when the
    // rob-claim phase closes — every non-konger seat passes.
    while matches!(engine.state().phase, Phase::RobKongClaims { .. }) {
        for seat in [Seat::South, Seat::West, Seat::North] {
            if engine
                .observe(seat)
                .my_claims
                .iter()
                .any(|c| matches!(c, ClaimOption::Pass))
            {
                engine
                    .apply(Command::Pass { by: seat })
                    .expect("a pass on an open rob-claim is legal");
            }
        }
    }

    // Sanity: the kong is in the observations, face-down for South.
    let south = engine.observe(Seat::South);
    let kong_view = south
        .melds
        .iter()
        .find(|m| m.by == Seat::East)
        .expect("the kong is in South's melds view");
    assert!(
        matches!(kong_view.kind, MeldKind::Kong { concealed: true }),
        "the kong is concealed"
    );
    assert_eq!(kong_view.tile, None, "the tile is hidden from South");

    // The privacy pin: no serialized occurrence of the kong's name in
    // South's wire format (a quoted JSON string occurrence — the only
    // way a tile name appears on the wire).
    let json = serde_json::to_string(&south).expect("serializes");
    assert!(
        !json.contains("\"8m\""),
        "the concealed kong's tile name leaked into the wire format: {json}"
    );
    assert!(
        json.contains(r#""tile":null"#),
        "the kong's tile field must serialize as null for the non-owner"
    );

    // Contrast: the konger's own observation names the tile.
    let east = engine.observe(Seat::East);
    let east_json = serde_json::to_string(&east).expect("serializes");
    assert!(
        east_json.contains("\"8m\""),
        "the konger sees the kong's tile name"
    );
}
