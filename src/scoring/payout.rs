//! Payout (FR-S4, FR-S5): faan → points, and the distribution of the
//! win's money (architecture §9.4–9.5).
//!
//! All money is [`Points`] — `i64` **quarter-points** (Conventions,
//! money arithmetic) — so every standard split (the DiscarderHalf
//! half/quarter, the tsumo half) is an exact integer division or a
//! typed [`PayoutError`]. No rounding is ever performed.
//!
//! [`payout`] converts a post-cap faan total (the output of
//! [`crate::scoring::fans::total_fan`]) to a [`Payout`]: the FR-S4
//! points and the per-seat transfers per FR-S5. [`apply_liability`]
//! redirects a tsumo payout to a liable seat (包牌, FR-N2, §9.3). This
//! module takes the faan total as data — it never collects fans.

use std::fmt;

use crate::hand::Seat;
use crate::rules::{RonPayer, Ruleset, Spicy};

use super::fans::WinSource;

/// Money in **quarter-point** units (Conventions, money arithmetic):
/// one quarter of a point. The quarter is the finest unit any standard
/// split can require (the DiscarderHalf quarter split), so every exact
/// payout is representable without rounding.
///
/// Wire format (NFR-4, T6.1.1): the point value as an `f64` —
/// [`Points::to_json`], exact for every `.25` step — and
/// deserialization from the same representation: the value must be a
/// multiple of a quarter point (and within the `i64` quarter range),
/// otherwise it is rejected; no rounding is ever performed
/// (Conventions, money arithmetic). Stable from T6.1.1 onward (a
/// change is a breaking format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Points(i64);

impl Points {
    /// Constructs a value from its quarter-point count (`points × 4`;
    /// negative for a payment).
    pub const fn new(quarter_points: i64) -> Self {
        Self(quarter_points)
    }

    /// The value in quarter-point units.
    pub const fn quarter_points(self) -> i64 {
        self.0
    }

    /// The value in points as an `f64` — exact for every `.25` step
    /// (a power-of-two division of an exactly-representable integer).
    /// The documented conversion for JSON output (NFR-4, T6.1.1).
    pub fn to_json(self) -> f64 {
        self.0 as f64 / 4.0
    }
}

// Serde (NFR-4, T6.1.1): the point value as an f64, via the
// documented `to_json` conversion (exact at .25 steps).
#[cfg(feature = "serde")]
impl serde::Serialize for Points {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.to_json())
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Points {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let points = f64::deserialize(deserializer)?;
        // Back to quarter points: ×4 is a power-of-two scaling, so no
        // rounding is introduced. The result must be a whole number
        // of quarter points inside the i64 range — anything else is
        // rejected (no rounding is ever performed; Conventions, money
        // arithmetic). `i64::MAX as f64` rounds to exactly 2^63, so
        // `quarters >= i64::MAX as f64` rejects 2^63 itself (one
        // above i64::MAX); `i64::MIN as f64` is exactly -2^63, so
        // `quarters < i64::MIN as f64` rejects everything below
        // i64::MIN.
        let quarters = points * 4.0;
        if !quarters.is_finite()
            || quarters.fract() != 0.0
            || quarters < i64::MIN as f64
            || quarters >= i64::MAX as f64
        {
            return Err(serde::de::Error::custom(format!(
                "points value {points} is not an exact quarter-point value"
            )));
        }
        Ok(Points(quarters as i64))
    }
}

/// Exact quarter-point addition (the multi-winner ron sums each
/// winner's payout transfer, T4.1.1). No rounding — the quarter unit
/// is the finest split unit, so the sum is exact.
impl std::ops::Add for Points {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Points(self.0 + rhs.0)
    }
}

impl std::ops::AddAssign for Points {
    fn add_assign(&mut self, rhs: Self) {
        self.0 += rhs.0;
    }
}

/// The full spicy table (FR-S4): `2^fan` for fan 0–13.
const FULL_SPICY: [i32; 14] = [
    1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192,
];

/// The half spicy table (FR-S4): `2^fan` through 4 faan, then doubling
/// every two faan, odd faan worth 1.5× the previous (5→24, 13→384).
const HALF_SPICY: [i32; 14] = [1, 2, 4, 8, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384];

/// The spicy table value of `fan` (FR-S4).
///
/// `fan` is the post-cap total, bounded to 13 by `Ruleset::validate`
/// rule 2; values above 13 clamp to the 13-fan entry (unreachable in a
/// validated game).
pub fn spicy_points(fan: u8, spicy: Spicy) -> i32 {
    let index = fan.min(13) as usize;
    match spicy {
        Spicy::Full => FULL_SPICY[index],
        Spicy::Half => HALF_SPICY[index],
    }
}

/// The money movement of a win (FR-S4, FR-S5).
///
/// Wire format (NFR-4, T6.1.1): the fields as-is (`points`,
/// `transfers`); every entry is a `Points` value (an `f64` point
/// value, struct docs) — stable from T6.1.1 onward.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Payout {
    /// The hand's point value (FR-S4) in quarter-point units:
    /// `spicy_table[total_fan] × (base_points_3_fan / 8)`. On a ron
    /// this is the winner's net gain; on a tsumo the winner gains
    /// `3/2 × points` (the tsumo multiplier, §9.5).
    pub points: Points,
    /// Each seat's net change, indexed by [`Seat::index`]: the winner's
    /// entry is positive, the payers' negative. Always zero-sum.
    pub transfers: [Points; 4],
}

/// A payout the quarter-point arithmetic cannot express exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PayoutError {
    /// A standard split is inexact: `amount_quarters` is not divisible
    /// by `divisor`. No rounding is performed (Conventions, money
    /// arithmetic) — the combination is rejected at the boundary. See
    /// the base-4 note on [`payout`].
    InexactSplit {
        /// The dividend of the failed split, in quarter-points.
        amount_quarters: i64,
        /// The divisor the split requires (2 for a half split, 4 for a
        /// quarter split).
        divisor: u8,
    },
}

impl fmt::Display for PayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PayoutError::InexactSplit {
                amount_quarters,
                divisor,
            } => write!(
                f,
                "inexact split: {amount_quarters} quarter-points is not divisible by {divisor} (no rounding is performed)"
            ),
        }
    }
}

impl std::error::Error for PayoutError {}

/// The four seats in play order (the [`Seat::index`] order).
const ALL_SEATS: [Seat; 4] = [Seat::East, Seat::South, Seat::West, Seat::North];

/// Convert a post-cap faan total to a payout (FR-S4, FR-S5, §9.4–9.5).
///
/// `points = spicy_table[total_fan] × (base_points_3_fan / 8)`,
/// computed in exact quarter-point units (`spicy × base / 2`), then
/// distributed zero-sum per FR-S5:
///
/// - Ron + [`RonPayer::DiscarderAll`]: the discarder pays the full
///   amount.
/// - Ron + [`RonPayer::DiscarderHalf`]: the discarder pays half; the
///   other two pay quarters each.
/// - Tsumo: each of the other three pays half the amount (the winner
///   gains `3/2 × points` — the tsumo multiplier, §9.5).
///
/// `winner` is a parameter because [`WinSource`] carries only the
/// discarder (a ron), not the winner: [`Payout::transfers`] is indexed
/// by absolute seat, the space [`apply_liability`] and the engine work
/// in.
///
/// **The base-4 inexactness decision (T2.3.1 note).** `validate`
/// rule 4 admits `base_points_3_fan ≡ 4 (mod 8)` (4, 12, 20, …). For
/// such a base the DiscarderHalf quarter split of a 0-fan (chicken,
/// `min_fan < 3`) win is inexact: the total is `spicy × base / 2`
/// quarter units and only the 0-fan spicy value (1) is odd — e.g. base
/// 4 gives 2 quarter points, whose quarter split is 0.5 quarter
/// points. This function **rejects that combination at the boundary**
/// with [`PayoutError::InexactSplit`] rather than tightening rule 4 to
/// `% 8`: rule 4 is the table-independent exactness guard for the
/// total and half splits, and a chicken hand is the one edge where the
/// quarter split breaks — a typed rejection at the single point where
/// the inexactness can occur beats a globally stricter stake rule. No
/// rounding is ever performed: every split is an exact division or an
/// error (an unvalidated ruleset — e.g. `base % 4 != 0` — is caught by
/// the same check).
pub fn payout(
    winner: Seat,
    total_fan: u8,
    rules: &Ruleset,
    source: &WinSource,
) -> Result<Payout, PayoutError> {
    let base = rules.base_points_3_fan as i64;
    let spicy = spicy_points(total_fan, rules.spicy) as i64;
    // Quarter units: points × 4 = spicy × base / 2. Exact for every
    // validated ruleset (rule 4: base % 4 == 0).
    let total = split(spicy * base, 2)?;
    let mut transfers = [Points::new(0); 4];
    transfers[winner.index()] = Points(total);
    match source {
        WinSource::Tsumo => {
            let half = split(total, 2)?;
            for seat in ALL_SEATS {
                if seat != winner {
                    transfers[seat.index()] = Points(-half);
                }
            }
            transfers[winner.index()] = Points(3 * half);
        }
        WinSource::Ron { dealer_in, .. } => {
            let dealer_in = *dealer_in;
            assert!(winner != dealer_in, "the winner cannot be the discarder");
            match rules.ron_payer {
                RonPayer::DiscarderAll => {
                    transfers[dealer_in.index()] = Points(-total);
                }
                RonPayer::DiscarderHalf => {
                    let half = split(total, 2)?;
                    let quarter = split(total, 4)?;
                    transfers[dealer_in.index()] = Points(-half);
                    for seat in ALL_SEATS {
                        if seat != winner && seat != dealer_in {
                            transfers[seat.index()] = Points(-quarter);
                        }
                    }
                }
            }
        }
    }
    Ok(Payout {
        points: Points(total),
        transfers,
    })
}

/// Redirect a tsumo payout to a liable seat (包牌, FR-N2, §9.3).
///
/// **Tsumo payouts only** — the engine applies this after [`payout`]
/// for a self-drawn win (with the liable seat from
/// [`super::penalties::liability`]); a ron payout must never pass
/// through here (on a ron the discarder still pays and there is no
/// liability).
///
/// - `None`: no liability — the standard three-way split stands
///   (a no-op).
/// - `Some(seat)`: the liable seat pays the full self-drawn amount —
///   the winner's total (`3/2 × points`) — in place of the three-way
///   split: the other two seats are released, the winner's gain is
///   unchanged. The result stays zero-sum.
pub fn apply_liability(payout: &mut Payout, liable: Option<Seat>) {
    let Some(liable) = liable else {
        return;
    };
    // Contract: a tsumo-shaped payout — exactly one positive entry
    // (the winner's gain) and three equal negatives. A ron-shaped
    // payout here is a misuse of the API; fail fast in debug.
    let positives = payout
        .transfers
        .iter()
        .filter(|p| p.quarter_points() > 0)
        .count();
    let negatives: Vec<i64> = payout
        .transfers
        .iter()
        .filter(|p| p.quarter_points() <= 0)
        .map(|p| p.quarter_points())
        .collect();
    debug_assert!(
        positives == 1 && negatives.len() == 3 && negatives.iter().all(|v| *v == negatives[0]),
        "apply_liability expects a tsumo-shaped payout: exactly one positive entry and three equal negatives"
    );
    // The winner's gain — the unique positive entry of a tsumo split —
    // is the full amount the liable seat takes on.
    let full = payout
        .transfers
        .iter()
        .find(|p| p.quarter_points() > 0)
        .expect("a tsumo payout pays the winner")
        .quarter_points();
    for (index, transfer) in payout.transfers.iter_mut().enumerate() {
        if transfer.quarter_points() > 0 {
            continue; // The winner: unchanged.
        }
        *transfer = if index == liable.index() {
            Points(-full)
        } else {
            Points::new(0)
        };
    }
}

/// An exact division — [`PayoutError::InexactSplit`] on a remainder.
/// No rounding, ever (Conventions, money arithmetic).
fn split(value: i64, divisor: u8) -> Result<i64, PayoutError> {
    let d = divisor as i64;
    if value % d != 0 {
        return Err(PayoutError::InexactSplit {
            amount_quarters: value,
            divisor,
        });
    }
    Ok(value / d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules_with(f: impl FnOnce(&mut Ruleset)) -> Ruleset {
        let mut rules = Ruleset::default();
        f(&mut rules);
        rules
    }

    fn ron(dealer_in: Seat) -> WinSource {
        WinSource::Ron {
            dealer_in,
            via_rob_kong: false,
        }
    }

    /// The zero-sum invariant: the transfers net to zero.
    fn assert_zero_sum(payout: &Payout) {
        assert_eq!(
            payout
                .transfers
                .iter()
                .map(|p| p.quarter_points())
                .sum::<i64>(),
            0,
            "transfers {:?} are not zero-sum",
            payout.transfers
        );
    }

    fn transfers_of(payout: &Payout) -> [i64; 4] {
        payout.transfers.map(Points::quarter_points)
    }

    // -- T2.3.1: the spicy tables ------------------------------------

    #[test]
    fn full_spicy_table_is_pinned() {
        let expected = [
            1i32, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192,
        ];
        for (fan, &value) in expected.iter().enumerate() {
            assert_eq!(spicy_points(fan as u8, Spicy::Full), value, "fan {fan}");
        }
    }

    #[test]
    fn half_spicy_table_is_pinned() {
        let expected = [1i32, 2, 4, 8, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384];
        for (fan, &value) in expected.iter().enumerate() {
            assert_eq!(spicy_points(fan as u8, Spicy::Half), value, "fan {fan}");
        }
    }

    #[test]
    fn spicy_points_clamps_above_13() {
        // 13 is the maximum canonical fan (validate rule 2); higher
        // values clamp to the 13-fan entry (unreachable in a
        // validated game).
        assert_eq!(
            spicy_points(13, Spicy::Full),
            spicy_points(200, Spicy::Full)
        );
        assert_eq!(
            spicy_points(13, Spicy::Half),
            spicy_points(200, Spicy::Half)
        );
    }

    #[test]
    fn points_to_json_is_exact_for_quarter_steps() {
        assert_eq!(Points::new(32).to_json(), 8.0);
        assert_eq!(Points::new(48).to_json(), 12.0);
        assert_eq!(Points::new(1).to_json(), 0.25);
        assert_eq!(Points::new(-3).to_json(), -0.75);
        assert_eq!(Points::new(0).to_json(), 0.0);
    }

    // -- T2.3.1: the worked example ----------------------------------

    #[test]
    fn worked_example_ron_discarder_all() {
        // 3 faan, base 8, ron, DiscarderAll → +8/−8/0/0 (quarters
        // +32/−32/0/0): the hand is worth 8 points and the discarder
        // pays the full amount. Winner East, discarder South.
        let rules = Ruleset::default();
        let payout = payout(Seat::East, 3, &rules, &ron(Seat::South)).expect("base 8 is exact");
        assert_eq!(payout.points, Points::new(32));
        assert_eq!(payout.points.to_json(), 8.0);
        assert_eq!(transfers_of(&payout), [32, -32, 0, 0]);
        assert_zero_sum(&payout);
    }

    #[test]
    fn worked_example_tsumo() {
        // The same hand self-drawn → +12/−4/−4/−4 (quarters
        // +48/−16/−16/−16): each of the other three pays half the
        // amount; the winner gains 1.5×.
        let rules = Ruleset::default();
        let payout = payout(Seat::East, 3, &rules, &WinSource::Tsumo).expect("base 8 is exact");
        assert_eq!(payout.points, Points::new(32));
        assert_eq!(transfers_of(&payout), [48, -16, -16, -16]);
        assert_zero_sum(&payout);
    }

    #[test]
    fn discarder_half_two_fan_is_exact() {
        // 2 faan, base 8 → the hand is worth 4.0 points (16 quarter
        // units). DiscarderHalf: the discarder pays −2.0, the other
        // two −1.0 each (quarter units −8/−4/−4 — exact). Winner
        // East, discarder South.
        let rules = rules_with(|r| r.ron_payer = RonPayer::DiscarderHalf);
        let payout = payout(Seat::East, 2, &rules, &ron(Seat::South)).expect("base 8 is exact");
        assert_eq!(payout.points, Points::new(16));
        assert_eq!(transfers_of(&payout), [16, -8, -4, -4]);
        assert_zero_sum(&payout);
    }

    // -- T2.3.1: the full matrix -------------------------------------

    #[test]
    fn exact_zero_sum_across_the_full_matrix() {
        // fan 0–13 × both spicy × both payer modes × bases 8/16, ron
        // and tsumo: every split is exact and zero-sum, with the
        // pinned per-seat amounts.
        for fan in 0..=13u8 {
            for spicy in [Spicy::Full, Spicy::Half] {
                for payer in [RonPayer::DiscarderAll, RonPayer::DiscarderHalf] {
                    for base in [8i32, 16] {
                        let rules = rules_with(|r| {
                            r.spicy = spicy;
                            r.ron_payer = payer;
                            r.base_points_3_fan = base;
                        });
                        let total = spicy_points(fan, spicy) as i64 * base as i64 / 2;

                        let ron_payout = payout(Seat::East, fan, &rules, &ron(Seat::South))
                            .expect("standard stakes are exact");
                        assert_eq!(ron_payout.points, Points::new(total));
                        let expected = match payer {
                            RonPayer::DiscarderAll => [total, -total, 0, 0],
                            RonPayer::DiscarderHalf => [total, -total / 2, -total / 4, -total / 4],
                        };
                        assert_eq!(
                            transfers_of(&ron_payout),
                            expected,
                            "ron fan {fan} {spicy:?} {payer:?} base {base}"
                        );
                        assert_zero_sum(&ron_payout);

                        let tsumo_payout = payout(Seat::East, fan, &rules, &WinSource::Tsumo)
                            .expect("standard stakes are exact");
                        let half = total / 2;
                        assert_eq!(
                            transfers_of(&tsumo_payout),
                            [3 * half, -half, -half, -half],
                            "tsumo fan {fan} {spicy:?} base {base}"
                        );
                        assert_zero_sum(&tsumo_payout);
                    }
                }
            }
        }
    }

    // -- T2.3.1: the base-4 inexactness decision ---------------------

    #[test]
    fn base_four_chicken_discarder_half_is_rejected() {
        // The T2.3.1 note: rule 4 admits base 4, and `min_fan: 0`
        // admits a 0-fan (chicken) win. The hand is worth 0.5 points
        // (2 quarter units); the DiscarderHalf quarter split is 0.5
        // quarter points — inexact. The boundary rejects it rather
        // than rounding.
        let rules = rules_with(|r| {
            r.base_points_3_fan = 4;
            r.ron_payer = RonPayer::DiscarderHalf;
            r.min_fan = 0;
        });
        assert_eq!(
            payout(Seat::East, 0, &rules, &ron(Seat::South)),
            Err(PayoutError::InexactSplit {
                amount_quarters: 2,
                divisor: 4
            })
        );
    }

    #[test]
    fn base_twelve_chicken_discarder_half_is_rejected() {
        // base 12 ≡ 4 (mod 8): the 0-fan total is 6 quarter units —
        // the quarter split (1.5) is inexact too.
        let rules = rules_with(|r| {
            r.base_points_3_fan = 12;
            r.ron_payer = RonPayer::DiscarderHalf;
            r.min_fan = 0;
        });
        assert_eq!(
            payout(Seat::East, 0, &rules, &ron(Seat::South)),
            Err(PayoutError::InexactSplit {
                amount_quarters: 6,
                divisor: 4
            })
        );
    }

    #[test]
    fn base_four_non_chicken_discarder_half_is_exact() {
        // Same base 4, 2 faan: the total is 8 quarter units — the
        // quarter split (2) is exact. The rejection is the chicken
        // combination only.
        let rules = rules_with(|r| {
            r.base_points_3_fan = 4;
            r.ron_payer = RonPayer::DiscarderHalf;
        });
        let payout = payout(Seat::East, 2, &rules, &ron(Seat::South)).expect("exact for 2 faan");
        assert_eq!(payout.points, Points::new(8));
        assert_eq!(transfers_of(&payout), [8, -4, -2, -2]);
        assert_zero_sum(&payout);
    }

    #[test]
    fn unvalidated_base_is_rejected_by_the_same_check() {
        // base 2 fails validate rule 4; the tsumo half split of the
        // 0-fan total (1 quarter unit) is inexact and rejected — no
        // rounding even for a ruleset the caller forgot to validate.
        let rules = rules_with(|r| r.base_points_3_fan = 2);
        assert_eq!(
            payout(Seat::East, 0, &rules, &WinSource::Tsumo),
            Err(PayoutError::InexactSplit {
                amount_quarters: 1,
                divisor: 2
            })
        );
    }

    // -- release-mode invariants --------------------------------------

    #[test]
    #[should_panic = "the winner cannot be the discarder"]
    fn winner_cannot_be_the_discarder_panics() {
        // Unreachable in a real game (a player cannot win on their own
        // discard): in release the assert rejects the ron-shaped input
        // rather than letting the discarder's -total overwrite the
        // winner's +total entry and break the zero-sum invariant.
        let rules = Ruleset::default();
        let _ = payout(Seat::East, 3, &rules, &ron(Seat::East));
    }

    // -- T2.3.1: apply_liability -------------------------------------

    #[test]
    fn apply_liability_none_keeps_the_three_way_split() {
        let rules = Ruleset::default();
        let mut payout = payout(Seat::East, 3, &rules, &WinSource::Tsumo).expect("base 8 is exact");
        let before = payout;
        apply_liability(&mut payout, None);
        assert_eq!(payout, before);
    }

    #[test]
    fn apply_liability_redirects_the_tsumo_split() {
        // 3 faan, base 8, tsumo: +12/−4/−4/−4 (quarters
        // +48/−16/−16/−16). North is liable: North pays the full 48
        // in place of the three-way split; South and West are
        // released; the winner's gain is unchanged.
        let rules = Ruleset::default();
        let mut payout = payout(Seat::East, 3, &rules, &WinSource::Tsumo).expect("base 8 is exact");
        apply_liability(&mut payout, Some(Seat::North));
        assert_eq!(payout.points, Points::new(32));
        assert_eq!(transfers_of(&payout), [48, 0, 0, -48]);
        assert_zero_sum(&payout);
    }
}
