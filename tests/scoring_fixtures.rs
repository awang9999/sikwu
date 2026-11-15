//! Scoring-fixture integration test (Epic 2 exit).
//!
//! Re-derives every `testdata/scoring/<name>/expected.json` value
//! through the public scoring API, from the same data as
//! `input.json` — the fixture data is duplicated below as Rust
//! literals (no JSON parsing; the JSON harness lands at T6.1.1, and
//! these literals are the committed mirror that pins the pipeline
//! until then).
//!
//! For each fixture the full §9 pipeline runs: decomposition → best
//! shape → fan collection + cap clamp ([`total_fan`]) → points and
//! transfers ([`payout`]) → liability redirection
//! ([`liability`] + [`apply_liability`]). The fan list, the post-cap
//! total, the points (quarter units), and the per-seat transfers
//! (quarter units, index 0 = East) are asserted exactly, and the
//! transfers are asserted zero-sum.
//!
//! The unit tests already pin most of this table 1:1 (great-dragons
//! tsumo, seven pairs, no-flowers, own-wind flower, plus the payout
//! matrix). This table adds the values no unit test pins: the
//! 3-fan worked-example fan list (all_chows + self_pick +
//! concealed_hand — exactly 3), the heavenly hand clamped by cap 10
//! (post-cap total, points, and transfers), and the full-flush
//! twelve-tile scenario as one combined pipeline (9 faan, South
//! liable, the redirected transfers).

use std::str::FromStr;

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

/// One fixture: the input data (mirroring `input.json`) and the
/// expected values (mirroring `expected.json`).
struct Fixture {
    /// The directory name under `testdata/scoring/`.
    name: &'static str,
    /// `concealed`: the tile names.
    concealed: &'static [&'static str],
    /// `melds`: `(kind, tile, source)` — for a chow `tile` is the
    /// middle tile, as in the JSON.
    melds: &'static [(&'static str, &'static str, Option<&'static str>)],
    /// `win.seat_wind` (the winner's seat) and `win.round_wind`.
    seat_wind: Honor,
    round_wind: Honor,
    /// `win.flowers`: the winner's flower rack.
    flowers: &'static [Flower],
    /// `win.flags` (all false unless noted).
    flags: WinFlags,
    /// `ruleset.fan_cap` (the default cap when `None`).
    fan_cap: Option<u8>,
    /// `expected.fans`, in `FAN_TABLE` order.
    fans: &'static [(FanName, u8)],
    /// `expected.total_fan` — after the cap.
    total_fan: u8,
    /// `expected.points` — the hand's value in quarter-point units
    /// (`Payout::points`).
    points: i64,
    /// `expected.transfers` — quarter units, index 0 = East, after
    /// liability.
    transfers: [i64; 4],
}

/// The seven Epic 2 exit fixtures, in the `testdata/scoring/`
/// directory order.
fn fixtures() -> [Fixture; 7] {
    [
        Fixture {
            name: "three-fan-tsumo",
            concealed: &[
                "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "1s", "2s", "3s", "4d", "4d",
            ],
            melds: &[],
            seat_wind: Honor::East,
            round_wind: Honor::East,
            // One non-own-wind flower: suppresses the no-flowers fan.
            flowers: &[Flower::Summer],
            flags: WinFlags::default(),
            fan_cap: None,
            fans: &[
                (FanName::AllChows, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ],
            total_fan: 3,
            points: 32,
            transfers: [48, -16, -16, -16],
        },
        Fixture {
            name: "great-dragons-tsumo",
            concealed: &[
                "Green", "Green", "Green", "White", "White", "White", "1m", "2m", "3m", "4d", "4d",
            ],
            melds: &[("pung", "Red", Some("S"))],
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[Flower::Summer],
            flags: WinFlags::default(),
            fan_cap: None,
            fans: &[(FanName::GreatDragons, 8), (FanName::SelfPick, 1)],
            total_fan: 9,
            points: 2048,
            transfers: [3072, -1024, -1024, -1024],
        },
        Fixture {
            name: "limit-hand-cap-10",
            concealed: &[
                "1m", "1m", "1m", "1m", "2s", "2s", "3s", "3s", "4d", "4d", "5d", "5d", "6m", "6m",
            ],
            melds: &[],
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[],
            flags: WinFlags {
                heavenly: true,
                ..WinFlags::default()
            },
            fan_cap: Some(10),
            fans: &[(FanName::Heavenly, 13), (FanName::SelfPick, 1)],
            total_fan: 10,
            points: 4096,
            transfers: [6144, -2048, -2048, -2048],
        },
        Fixture {
            name: "full-flush-twelve-tile",
            concealed: &["1d", "1d"],
            melds: &[
                ("chow", "2d", Some("E")),
                ("chow", "5d", Some("N")),
                ("chow", "8d", Some("E")),
                ("pung", "6d", Some("S")),
            ],
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[],
            flags: WinFlags::default(),
            fan_cap: None,
            fans: &[
                (FanName::FullFlush, 7),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
            ],
            total_fan: 9,
            points: 2048,
            // Twelve-tile liability: South completed the fourth (last)
            // set and takes on the full self-drawn amount (1.5x the
            // points); the other two losers are released.
            transfers: [3072, -3072, 0, 0],
        },
        Fixture {
            name: "seven-pairs",
            concealed: &[
                "1m", "1m", "1m", "1m", "2s", "2s", "3s", "3s", "4d", "4d", "5d", "5d", "6m", "6m",
            ],
            melds: &[],
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[],
            flags: WinFlags::default(),
            fan_cap: None,
            // No concealed-hand fan: seven pairs is inherently
            // concealed.
            fans: &[
                (FanName::SevenPairs, 4),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
            ],
            total_fan: 6,
            points: 256,
            transfers: [384, -128, -128, -128],
        },
        Fixture {
            name: "no-flowers",
            concealed: &[
                "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "1s", "2s", "3s", "4d", "4d",
            ],
            melds: &[],
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[],
            flags: WinFlags::default(),
            fan_cap: None,
            fans: &[
                (FanName::AllChows, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ],
            total_fan: 4,
            points: 64,
            transfers: [96, -32, -32, -32],
        },
        Fixture {
            name: "own-wind-flower",
            concealed: &[
                "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "1s", "2s", "3s", "4d", "4d",
            ],
            melds: &[],
            seat_wind: Honor::East,
            round_wind: Honor::East,
            // East (number 1) with the plum (plant, number 1): 正花 —
            // and not the all-four-flowers entry.
            flowers: &[Flower::Plum],
            flags: WinFlags::default(),
            fan_cap: None,
            fans: &[
                (FanName::AllChows, 1),
                (FanName::OwnWindFlower, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ],
            total_fan: 4,
            points: 64,
            transfers: [96, -32, -32, -32],
        },
    ]
}

/// A concealed hand from tile names (the fixture `concealed` field).
fn hand_from(names: &[&str]) -> Hand {
    let mut hand = Hand::new();
    for name in names {
        let kind = TileKind::from_str(name).expect("a valid tile name");
        hand.add(kind).expect("the hand accepts the tile");
    }
    hand
}

/// The seat a fixture names (`"E"`/`"S"`/`"W"`/`"N"`).
fn seat_of(name: &str) -> Seat {
    match name {
        "E" => Seat::East,
        "S" => Seat::South,
        "W" => Seat::West,
        "N" => Seat::North,
        other => panic!("unknown seat name {other:?}"),
    }
}

/// The winner is the seat of the fixture's `seat_wind`.
fn seat_of_wind(wind: Honor) -> Seat {
    match wind {
        Honor::East => Seat::East,
        Honor::South => Seat::South,
        Honor::West => Seat::West,
        Honor::North => Seat::North,
        _ => panic!("a seat wind is a wind"),
    }
}

/// A fixture meld `(kind, tile, source)` — a chow's run is rebuilt
/// around its middle tile.
fn meld_of(kind: &str, tile: &str, source: Option<&str>) -> Meld {
    let tile = TileKind::from_str(tile).expect("a valid tile name");
    let kind = match kind {
        "pung" => MeldKind::Pung,
        "chow" => {
            let TileKind::Suited(suit, rank) = tile else {
                panic!("a chow tile is suited");
            };
            MeldKind::Chow(
                Chow::try_new([
                    TileKind::Suited(suit, rank - 1),
                    tile,
                    TileKind::Suited(suit, rank + 1),
                ])
                .expect("a valid chow around the middle tile"),
            )
        }
        other => panic!("unknown meld kind {other:?}"),
    };
    Meld {
        kind,
        tile,
        source: source.map(seat_of),
    }
}

#[test]
fn scoring_fixtures_match_the_public_api() {
    for fixture in fixtures() {
        // The JSON files are the data of record (the M6 harness's
        // input): both must exist for every fixture this test mirrors.
        for file in ["input.json", "expected.json"] {
            let path = std::path::Path::new("testdata/scoring")
                .join(fixture.name)
                .join(file);
            assert!(path.is_file(), "{}: {} is missing", fixture.name, file);
        }

        let hand = CompletedHand::new(
            hand_from(fixture.concealed),
            fixture
                .melds
                .iter()
                .map(|(kind, tile, source)| meld_of(kind, tile, *source))
                .collect(),
        )
        .expect("a valid completed hand");

        let rules = Ruleset {
            fan_cap: fixture
                .fan_cap
                .unwrap_or_else(|| Ruleset::default().fan_cap),
            ..Default::default()
        };
        rules.validate().expect("the fixture ruleset is valid");

        // The best shape (FR-V6) — the shared selection over all
        // decompositions and special shapes; the engine's tsumo path
        // scores through this same helper. (Every fixture hand
        // admits at most one winning shape, so this agrees with the
        // former inline selection — special if present, else the
        // standard — and every pinned outcome below is unchanged.)
        let choice = best_scoring_shape(
            &hand,
            fixture.seat_wind,
            fixture.round_wind,
            fixture.flowers,
            WinSource::Tsumo,
            fixture.flags,
            false,
        )
        .expect("the fixture hand is a win");

        let ctx = FaanContext {
            hand: &hand,
            best: choice.as_borrowed(),
            seat_wind: fixture.seat_wind,
            round_wind: fixture.round_wind,
            flowers: fixture.flowers,
            source: WinSource::Tsumo,
            flags: fixture.flags,
            concealed_kong_broke_menzen: false,
        };

        // §9 steps 2–3: collect the fans, clamp to the cap, check the
        // minimum.
        let total = total_fan(&ctx, rules.fan_cap);
        assert_eq!(total.items, fixture.fans, "{}: fan list", fixture.name);
        assert_eq!(
            total.total, fixture.total_fan,
            "{}: total_fan (post-cap)",
            fixture.name
        );
        assert!(
            meets_minimum(&ctx, &rules),
            "{}: the post-cap total must meet min_fan",
            fixture.name
        );

        // §9 steps 4–5: the points, the zero-sum transfers, and the
        // liability redirection (tsumo only).
        let winner = seat_of_wind(fixture.seat_wind);
        let mut pay =
            payout(winner, total.total, &rules, &WinSource::Tsumo).expect("an exact payout");
        let liable = liability(&ctx, &rules);
        apply_liability(&mut pay, liable);
        assert_eq!(
            pay.points,
            Points::new(fixture.points),
            "{}: points (quarter units)",
            fixture.name
        );
        let transfers = pay.transfers.map(Points::quarter_points);
        assert_eq!(
            transfers, fixture.transfers,
            "{}: transfers (quarter units, index 0 = East)",
            fixture.name
        );
        assert_eq!(
            transfers.iter().sum::<i64>(),
            0,
            "{}: the transfers are zero-sum",
            fixture.name
        );
    }
}
