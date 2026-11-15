//! Penalties and liability (FR-N1, FR-N2; architecture §9.3).
//!
//! [`false_win_penalty`] is the false-win (詐糊) penalty: the
//! offender-relative transfer array for the ruleset's [`FalseWin`]
//! mode. [`liability`] computes the liable seat (包牌) of a self-drawn
//! win — the FR-N2/A8 algorithm over the completed hand's meld
//! provenance (which seat's discard completed each exposed set). Both
//! return [`Points`] transfers the engine applies to the scores at the
//! terminal; both are pure functions of the context and the ruleset.

use crate::hand::Seat;
use crate::meld::{Meld, MeldKind};
use crate::rules::{FalseWin, LiabilityPattern, Ruleset};
use crate::tile::{Honor, NON_FLOWER_KINDS, TileKind, kind_index};

use super::CompletedHand;
use super::fans::{FaanContext, WinSource};
use super::payout::{Points, spicy_points};

/// Tile counts over the 34 non-flower kinds of the winner's complete
/// hand: the concealed multiset plus the exposed melds expanded (a
/// chow contributes its three tiles, a pung three copies of its tile,
/// a kong four). Mirrors the fan table's own count helper so the
/// liability conditions fire exactly when the corresponding fans fire.
fn hand_tile_counts(hand: &CompletedHand) -> [u8; NON_FLOWER_KINDS] {
    let mut counts = [0u8; NON_FLOWER_KINDS];
    for (kind, count) in hand.concealed.iter() {
        counts[kind_index(kind)] += count;
    }
    for meld in &hand.melds {
        match meld.kind {
            MeldKind::Chow(chow) => {
                for tile in chow.tiles() {
                    counts[kind_index(tile)] += 1;
                }
            }
            MeldKind::Pung => counts[kind_index(meld.tile)] += 3,
            MeldKind::Kong { .. } => counts[kind_index(meld.tile)] += 4,
        }
    }
    counts
}

/// Whether the complete hand is a full flush (清一色): all tiles one
/// suit, no honors. The [`super::fans::FanName::FullFlush`] predicate's
/// tile-count check, verbatim — the twelve-tile condition is judged on
/// the hand shape, not on whether the fan survived the limit-hand
/// formula.
fn is_full_flush(counts: &[u8; NON_FLOWER_KINDS]) -> bool {
    let mut suits = 0u8;
    for suit in 0..3usize {
        if counts[suit * 9..suit * 9 + 9]
            .iter()
            .any(|&count| count > 0)
        {
            suits += 1;
        }
    }
    let honors = counts[NON_FLOWER_KINDS - 7..]
        .iter()
        .any(|&count| count > 0);
    suits == 1 && !honors
}

/// The cap amount (the value of a `fan_cap`-faan hand, FR-S4) in
/// quarter-point units: `spicy_table[fan_cap] × (base / 8) points × 4
/// = spicy × base / 2` — `base / 2` integral for every validated
/// ruleset (`validate` rule 4: `base % 4 == 0`).
fn cap_points(rules: &Ruleset) -> i64 {
    let spicy = spicy_points(rules.fan_cap, rules.spicy) as i64;
    let base_half = rules.base_points_3_fan as i64 / 2;
    spicy * base_half
}

/// The false-win (詐糊) penalty transfers (FR-N1, §9.3).
///
/// Offender-relative: entry 0 is the offender's net change; entries
/// 1–3 hold the (identical) net change of each of the other three
/// players — the engine maps entry 1 onto every non-offender seat.
///
/// - [`FalseWin::PayCapToAll`]: the offender pays the cap amount to
///   **each** of the other three (−3×cap total).
/// - [`FalseWin::OneLimitHand`]: the offender pays the cap amount in
///   total, split evenly across the other three. Exact by
///   construction for a validated [`Ruleset`]: `validate` rule 5
///   requires `base_points_3_fan % 12 == 0` for this penalty, so
///   `base / 2` is a multiple of 6 and the cap amount (see
///   `cap_points`) is divisible by 3 (Q10). A ruleset that skips
///   `validate` is a contract violation — the assert below rejects it
///   in every build rather than truncating the split: a truncated `/3`
///   would silently emit a non-zero-sum penalty into the score ledger
///   (fail-fast, 1e10ccc).
///
/// The cap amount is the value of a `fan_cap`-faan hand (FR-S4) — the
/// most any hand can be worth.
pub fn false_win_penalty(rules: &Ruleset) -> [Points; 4] {
    let cap = cap_points(rules);
    match rules.false_win_penalty {
        FalseWin::PayCapToAll => [
            Points::new(-3 * cap),
            Points::new(cap),
            Points::new(cap),
            Points::new(cap),
        ],
        FalseWin::OneLimitHand => {
            assert!(
                cap % 3 == 0,
                "OneLimitHand requires a validated ruleset (base % 12 == 0) for an exact /3 split"
            );
            let third = cap / 3;
            [
                Points::new(-cap),
                Points::new(third),
                Points::new(third),
                Points::new(third),
            ]
        }
    }
}

/// The liable seat (包牌) of a win, if any (FR-N2, A8, §9.3).
///
/// **Self-drawn wins only**: on a ron (including a robbed kong) the
/// discarder still pays and there is never liability.
///
/// The patterns are gated by [`Ruleset::liability`]. The default set
/// (great dragons + twelve-tile) is implemented per the FR-N2/A8
/// algorithm; the home extensions (great winds, all honors, full flush
/// in general) are off by default (Q4) and carry no algorithm in this
/// task — a table that enables them gets no liability from them.
///
/// **Great dragons (大三元).** The winner's last-completed dragon pung
/// is liable if it was claimed from a discard: the exposed dragon sets
/// complete in meld order (completion order — including claimed kongs),
/// while a dragon set in the concealed part completes at the win
/// moment, after every meld. So: all three dragon sets exposed → the
/// last one in meld order; claimed (`Meld::source: Some`) → that
/// discarder, unclaimed (an added or concealed kong) → none. Any
/// dragon set in the concealed part → the last-completed dragon pung
/// is the concealed one → none.
///
/// **Twelve-tile (十二章).** A full-flush self-draw whose fourth
/// (last-completed) same-suit set is exposed: all four sets exposed
/// means the hand's four melds, and the last-completed is the fourth —
/// claimed → that discarder, unclaimed → none. Any set in the concealed
/// part (fewer than four melds) completes at the win moment → none.
pub fn liability(ctx: &FaanContext, rules: &Ruleset) -> Option<Seat> {
    // Self-drawn wins only: on a ron the discarder still pays (FR-N2).
    if !matches!(ctx.source, WinSource::Tsumo) {
        return None;
    }
    if rules.liability.contains(&LiabilityPattern::GreatDragons) {
        if let Some(seat) = great_dragons_liable(ctx) {
            return Some(seat);
        }
    }
    if rules.liability.contains(&LiabilityPattern::TwelveTile) {
        if let Some(seat) = twelve_tile_liable(ctx) {
            return Some(seat);
        }
    }
    None
}

/// The great-dragons (大三元) liable seat: the discarder of the tile
/// that completed the winner's last-completed dragon pung, when that
/// pung was claimed from a discard. `None` when the last-completed
/// dragon pung was concealed (a set in the concealed part completes at
/// the win moment; an added or concealed kong has no source) — see
/// [`liability`].
fn great_dragons_liable(ctx: &FaanContext) -> Option<Seat> {
    // The dragon sets that are exposed melds, in completion (meld)
    // order. Three dragon sets exposed means the hand is great dragons
    // (a hand holds at most one set per dragon kind) with every dragon
    // set claimed or kong-declared: the last-completed dragon pung is
    // the last of them.
    let dragon_melds: Vec<&Meld> = ctx
        .hand
        .melds
        .iter()
        .filter(|meld| is_dragon(meld.tile))
        .collect();
    if dragon_melds.len() != 3 {
        // Fewer than three exposed dragon sets: the last-completed
        // dragon pung is in the concealed part — it completes at the
        // win moment, after every meld. No liability.
        return None;
    }
    dragon_melds[2].source
}

/// The twelve-tile (十二章) liable seat: for a full-flush self-draw
/// whose fourth (last-completed) same-suit set is exposed, the
/// discarder of the tile that completed it — the source of the fourth
/// (last) meld. `None` when any set is in the concealed part (it
/// completes at the win moment) or the fourth set is unclaimed — see
/// [`liability`].
fn twelve_tile_liable(ctx: &FaanContext) -> Option<Seat> {
    let counts = hand_tile_counts(ctx.hand);
    if !is_full_flush(&counts) {
        return None;
    }
    let melds = &ctx.hand.melds;
    // All four sets exposed: exactly four melds (the 2 concealed
    // tiles are the pair — 14 − 3 × 4). Fewer melds: the
    // last-completed set is in the concealed part.
    if melds.len() != 4 {
        return None;
    }
    // The fourth meld is the last-completed set (completion order).
    melds[3].source
}

/// Whether the tile is a dragon (Red, Green, White). A chow is always
/// suited, so a meld is a dragon set exactly when its tile is.
fn is_dragon(tile: TileKind) -> bool {
    matches!(
        tile,
        TileKind::Honor(Honor::Red | Honor::Green | Honor::White)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand::Hand;
    use crate::meld::{Chow, Meld};
    use crate::rules::{Liability, Spicy};
    use crate::scoring::decompose::{Decomposition, decompose_standard};
    use crate::scoring::fans::{BestShape, WinFlags};
    use crate::tile::Suit;

    fn rules_with(f: impl FnOnce(&mut Ruleset)) -> Ruleset {
        let mut rules = Ruleset::default();
        f(&mut rules);
        rules
    }

    fn hand_from(names: &[&str]) -> Hand {
        let mut hand = Hand::new();
        for name in names {
            let kind: TileKind = name.parse().expect("a valid tile name");
            hand.add(kind).expect("the hand accepts the tile");
        }
        hand
    }

    /// A completed hand of `names` (concealed) plus `melds`.
    fn completed_with_melds(names: &[&str], melds: Vec<Meld>) -> CompletedHand {
        CompletedHand::new(hand_from(names), melds).expect("a valid completed hand")
    }

    /// A win context over the standard decomposition (every test hand
    /// is a standard win), East winds, no flowers, no special flags.
    /// The caller owns the decomposition — it outlives the context.
    fn ctx<'a>(
        hand: &'a CompletedHand,
        decomposition: &'a Decomposition,
        source: WinSource,
    ) -> FaanContext<'a> {
        FaanContext {
            hand,
            best: BestShape::Standard(decomposition),
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[],
            source,
            flags: WinFlags::default(),
            concealed_kong_broke_menzen: false,
        }
    }

    /// The standard decomposition of a test hand.
    fn decomposition_of(hand: &CompletedHand) -> Decomposition {
        decompose_standard(hand)
            .into_iter()
            .next()
            .expect("the test hand is a standard win")
    }

    fn claimed_pung(tile: TileKind, source: Seat) -> Meld {
        Meld {
            kind: MeldKind::Pung,
            tile,
            source: Some(source),
        }
    }

    fn chow(suit: Suit, start: u8, source: Seat) -> Meld {
        let tiles = [
            TileKind::Suited(suit, start),
            TileKind::Suited(suit, start + 1),
            TileKind::Suited(suit, start + 2),
        ];
        Meld {
            kind: MeldKind::Chow(Chow::try_new(tiles).expect("a valid chow")),
            tile: tiles[1],
            source: Some(source),
        }
    }

    fn dragon(honor: Honor) -> TileKind {
        TileKind::Honor(honor)
    }

    fn tsumo() -> WinSource {
        WinSource::Tsumo
    }

    fn ron(dealer_in: Seat) -> WinSource {
        WinSource::Ron {
            dealer_in,
            via_rob_kong: false,
        }
    }

    /// Three claimed dragon pungs (Red from East, Green from South,
    /// White from West) plus a concealed chow and pair.
    fn claimed_great_dragons() -> CompletedHand {
        completed_with_melds(
            &["1m", "2m", "3m", "5s", "5s"],
            vec![
                claimed_pung(dragon(Honor::Red), Seat::East),
                claimed_pung(dragon(Honor::Green), Seat::South),
                claimed_pung(dragon(Honor::White), Seat::West),
            ],
        )
    }

    /// A four-meld full flush (dots): three chows and the 6d pung
    /// claimed from South.
    fn four_meld_full_flush() -> CompletedHand {
        completed_with_melds(
            &["1d", "1d"],
            vec![
                chow(Suit::Dots, 1, Seat::East),
                chow(Suit::Dots, 3, Seat::North),
                chow(Suit::Dots, 7, Seat::East),
                claimed_pung(TileKind::Suited(Suit::Dots, 6), Seat::South),
            ],
        )
    }

    // -- T2.3.2: liability (FR-N2/A8) ---------------------------------

    #[test]
    fn great_dragons_third_pung_claimed_from_west_makes_west_liable() {
        // Tsumo great dragons, all three dragon pungs claimed; the
        // third (last-completed) from West's discard → West pays the
        // full self-drawn amount.
        let hand = claimed_great_dragons();
        let decomposition = decomposition_of(&hand);
        let ctx = ctx(&hand, &decomposition, tsumo());
        assert_eq!(liability(&ctx, &Ruleset::default()), Some(Seat::West));
    }

    #[test]
    fn great_dragons_all_concealed_is_not_liable() {
        // Every dragon pung in the concealed part: each completes at
        // the win moment — none was claimed. No liability.
        let hand = completed_with_melds(
            &[
                "Red", "Red", "Red", "Green", "Green", "Green", "White", "White", "White", "E",
                "E", "5s", "5s", "5s",
            ],
            Vec::new(),
        );
        let decomposition = decomposition_of(&hand);
        let ctx = ctx(&hand, &decomposition, tsumo());
        assert_eq!(liability(&ctx, &Ruleset::default()), None);
    }

    #[test]
    fn great_dragons_concealed_third_pung_is_not_liable() {
        // Two claimed dragon pungs, the third (White) in the concealed
        // part: it completes at the win moment — after both claimed
        // pungs — so the last-completed dragon pung is concealed. No
        // liability.
        let hand = completed_with_melds(
            &["White", "White", "White", "1m", "2m", "3m", "5s", "5s"],
            vec![
                claimed_pung(dragon(Honor::Red), Seat::East),
                claimed_pung(dragon(Honor::Green), Seat::South),
            ],
        );
        let decomposition = decomposition_of(&hand);
        let ctx = ctx(&hand, &decomposition, tsumo());
        assert_eq!(liability(&ctx, &Ruleset::default()), None);
    }

    #[test]
    fn great_dragons_last_completed_claimed_kong_is_liable() {
        // A face-up claimed kong is a claimed dragon set: the
        // last-completed dragon set is the White kong claimed from
        // North → North is liable.
        let hand = completed_with_melds(
            &["1m", "2m", "3m", "5s", "5s"],
            vec![
                claimed_pung(dragon(Honor::Red), Seat::East),
                claimed_pung(dragon(Honor::Green), Seat::South),
                Meld {
                    kind: MeldKind::Kong { concealed: false },
                    tile: dragon(Honor::White),
                    source: Some(Seat::North),
                },
            ],
        );
        let decomposition = decomposition_of(&hand);
        let ctx = ctx(&hand, &decomposition, tsumo());
        assert_eq!(liability(&ctx, &Ruleset::default()), Some(Seat::North));
    }

    #[test]
    fn great_dragons_ron_never_liable() {
        // The same claimed hand won by ron: the discarder still pays;
        // there is never liability on a ron.
        let hand = claimed_great_dragons();
        let decomposition = decomposition_of(&hand);
        let ctx = ctx(&hand, &decomposition, ron(Seat::North));
        assert_eq!(liability(&ctx, &Ruleset::default()), None);
    }

    #[test]
    fn twelve_tile_fourth_set_claimed_from_south_makes_south_liable() {
        // Full-flush tsumo, all four sets exposed; the fourth
        // (last-completed) is the 6d pung claimed from South.
        let hand = four_meld_full_flush();
        let decomposition = decomposition_of(&hand);
        let ctx = ctx(&hand, &decomposition, tsumo());
        assert_eq!(liability(&ctx, &Ruleset::default()), Some(Seat::South));
    }

    #[test]
    fn twelve_tile_fourth_set_concealed_is_not_liable() {
        // The fourth set (the 2d pung) is in the concealed part — it
        // completes at the win moment, not exposed. No liability.
        let hand = completed_with_melds(
            &["2d", "2d", "2d", "5d", "5d"],
            vec![
                chow(Suit::Dots, 1, Seat::East),
                chow(Suit::Dots, 4, Seat::North),
                chow(Suit::Dots, 7, Seat::East),
            ],
        );
        let decomposition = decomposition_of(&hand);
        let ctx = ctx(&hand, &decomposition, tsumo());
        assert_eq!(liability(&ctx, &Ruleset::default()), None);
    }

    #[test]
    fn twelve_tile_fourth_set_unclaimed_kong_is_not_liable() {
        // The fourth set is a face-up kong added from the winner's own
        // pung — exposed but unclaimed (source: None). No liability.
        let hand = completed_with_melds(
            &["5d", "5d"],
            vec![
                claimed_pung(TileKind::Suited(Suit::Dots, 1), Seat::East),
                claimed_pung(TileKind::Suited(Suit::Dots, 2), Seat::North),
                claimed_pung(TileKind::Suited(Suit::Dots, 3), Seat::East),
                Meld {
                    kind: MeldKind::Kong { concealed: false },
                    tile: TileKind::Suited(Suit::Dots, 4),
                    source: None,
                },
            ],
        );
        let decomposition = decomposition_of(&hand);
        let ctx = ctx(&hand, &decomposition, tsumo());
        assert_eq!(liability(&ctx, &Ruleset::default()), None);
    }

    #[test]
    fn twelve_tile_ron_never_liable() {
        // The four-meld full-flush hand won by ron: no liability.
        let hand = four_meld_full_flush();
        let decomposition = decomposition_of(&hand);
        let ctx = ctx(&hand, &decomposition, ron(Seat::East));
        assert_eq!(liability(&ctx, &Ruleset::default()), None);
    }

    #[test]
    fn liability_patterns_are_gated_by_the_ruleset() {
        // The claimed great-dragons scenario under modified liability
        // tables: the same hand carries no liability when the pattern
        // is off.
        let hand = claimed_great_dragons();
        let decomposition = decomposition_of(&hand);
        let ctx = ctx(&hand, &decomposition, tsumo());
        let rules = rules_with(|r| {
            r.liability = Liability::from([LiabilityPattern::TwelveTile]);
        });
        assert_eq!(liability(&ctx, &rules), None);
        let rules = rules_with(|r| r.liability = Liability::new());
        assert_eq!(liability(&ctx, &rules), None);
    }

    // -- T2.3.2: the false-win penalty (FR-N1) ------------------------

    /// The offender-relative array is zero-sum.
    fn assert_zero_sum(penalty: &[Points; 4]) {
        assert_eq!(penalty.iter().map(|p| p.quarter_points()).sum::<i64>(), 0);
    }

    #[test]
    fn pay_cap_to_all_default_rules() {
        // Default: base 8, cap 13, full spicy → the cap is 8192
        // points (32768 quarter units). The offender pays it to each
        // of the other three.
        let penalty = false_win_penalty(&Ruleset::default());
        assert_eq!(
            penalty,
            [
                Points::new(-98304),
                Points::new(32768),
                Points::new(32768),
                Points::new(32768),
            ]
        );
        assert_zero_sum(&penalty);
    }

    #[test]
    fn pay_cap_to_all_half_spicy() {
        // Half spicy: the cap is 384 points (1536 quarter units).
        let rules = rules_with(|r| r.spicy = Spicy::Half);
        let penalty = false_win_penalty(&rules);
        assert_eq!(
            penalty,
            [
                Points::new(-4608),
                Points::new(1536),
                Points::new(1536),
                Points::new(1536),
            ]
        );
        assert_zero_sum(&penalty);
    }

    #[test]
    fn one_limit_hand_base_12_full_spicy() {
        // base 12, cap 13, full: the cap is 12 × 2^10 = 12288 points
        // (49152 quarter units), split three ways — 4096 points
        // (16384 quarter units) each, exact (validate rule 5).
        let rules = rules_with(|r| {
            r.false_win_penalty = FalseWin::OneLimitHand;
            r.base_points_3_fan = 12;
        });
        let penalty = false_win_penalty(&rules);
        assert_eq!(
            penalty,
            [
                Points::new(-49152),
                Points::new(16384),
                Points::new(16384),
                Points::new(16384),
            ]
        );
        assert_zero_sum(&penalty);
    }

    #[test]
    #[should_panic = "OneLimitHand requires a validated ruleset (base % 12 == 0) for an exact /3 split"]
    fn one_limit_hand_unvalidated_base_panics() {
        // base 8 (the Ruleset::default) fails validate rule 5 (base %
        // 12 == 0): the /3 split would truncate to a non-zero-sum
        // penalty in release — the assert rejects it in every build.
        let rules = rules_with(|r| {
            r.false_win_penalty = FalseWin::OneLimitHand;
            r.base_points_3_fan = 8;
        });
        let _ = false_win_penalty(&rules);
    }

    #[test]
    fn one_limit_hand_base_12_half_spicy() {
        // base 12, cap 13, half: the cap is 384 × 12/8 = 576 points
        // (2304 quarter units) — 768 quarter units (192 points) each.
        let rules = rules_with(|r| {
            r.false_win_penalty = FalseWin::OneLimitHand;
            r.base_points_3_fan = 12;
            r.spicy = Spicy::Half;
        });
        let penalty = false_win_penalty(&rules);
        assert_eq!(
            penalty,
            [
                Points::new(-2304),
                Points::new(768),
                Points::new(768),
                Points::new(768),
            ]
        );
        assert_zero_sum(&penalty);
    }
}
