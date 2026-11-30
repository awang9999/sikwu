//! The table's house rules: one [`Ruleset`] value (FR-R1).
//!
//! Every configurable rule of the game is a field of [`Ruleset`] with a
//! documented default; the engine and the scoring code read *only* the
//! `Ruleset` — no variant behavior is hard-coded (FR-R1). A `Ruleset`
//! is built from [`Default`] with per-field overrides, then checked
//! with [`Ruleset::validate`] before it drives an engine.
//!
//! The [`Default`] impl is the most common home-table Cantonese rules;
//! it matches the FR-R1 table field by field (see the per-field
//! comments and `tests::default_matches_fr_r1_table`).
//!
//! Wire format (NFR-4, T6.1.1): [`Ruleset`] and the value enums
//! serialize with serde — fields as-is (snake_case), enum variants
//! as their snake_case names (`"full"`, `"discarder_half"`,
//! `"great_dragons"`, …). These are the **stable wire names from
//! T6.1.1 onward** — a change is a breaking format change, not a
//! compatible update (the committed `testdata/scoring/` fixtures use
//! exactly these names).

use std::collections::BTreeSet;
use std::fmt;

/// The spicy table that converts total faan to points (FR-S4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Spicy {
    /// Full spicy: `2^fan` for every fan (0→1, 3→8, 13→8192).
    Full,
    /// Half spicy: `2^fan` up to 4 faan (0→1, …, 4→16), then doubling
    /// every two faan with odd faan worth 1.5× the previous
    /// (5→24, 6→32, …, 13→384).
    Half,
}

/// Who pays on a ron (FR-S5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum RonPayer {
    /// The discarder pays the full amount (全銃). The FR-S5 default.
    DiscarderAll,
    /// The discarder pays half; the other two pay a quarter each (半銃).
    /// Exact in quarter-point arithmetic (Conventions, money
    /// arithmetic).
    DiscarderHalf,
}

/// The false-win (詐糊) penalty (FR-N1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum FalseWin {
    /// The offender pays the cap amount to **each** of the other three
    /// players (−3×cap total). The FR-N1 default.
    PayCapToAll,
    /// The offender pays the cap amount in total, split evenly across
    /// the other three players. Under Full spicy (the default) the cap
    /// amount is `base_points_3_fan × 2^(fan_cap − 3)`; a power of two
    /// is never divisible by 3, so the /3 split is exact only when the
    /// base is a multiple of 3. [`Ruleset::validate`] enforces
    /// `base % 12 == 0` (rule 5) as a table-independent guard —
    /// deliberately conservative: under `Spicy::Half` with an odd
    /// `fan_cap` the cap carries a factor of 3, so some bases the rule
    /// rejects are in fact exact (Q10).
    OneLimitHand,
}

/// A liability (包牌) pattern (FR-N2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum LiabilityPattern {
    /// Great dragons (大三元): the discarder of the tile that completed
    /// the winner's last-completed dragon pung pays the full self-drawn
    /// amount; a concealed completion carries no liability (FR-N2, A8).
    GreatDragons,
    /// Twelve-tile (十二章): for a full-flush self-draw whose fourth
    /// (last-completed) same-suit set is exposed, the discarder of the
    /// tile that completed it pays the full amount (FR-N2).
    TwelveTile,
    /// Home extension (off by default, Q4): the same rule applied to a
    /// completed great-winds pung.
    GreatWinds,
    /// Home extension (off by default, Q4): the same rule applied to a
    /// completed all-honors hand.
    AllHonors,
    /// Home extension (off by default, Q4): the same rule applied to a
    /// completed full-flush set in general.
    FullFlush,
}

/// The set of liability patterns the table plays; see
/// [`Ruleset::liability`].
///
/// Wire shape (NFR-4, T6.1.1): a JSON array of snake_case pattern
/// names in sorted (wire) order — the set's own serialization (the
/// committed fixture shape). Stable from T6.1.1 onward (a change is
/// a breaking format change).
pub type Liability = BTreeSet<LiabilityPattern>;

/// Every house rule of the table, in one struct (FR-R1).
///
/// Wire format (NFR-4, T6.1.1): the fields as-is (snake_case); the
/// enum fields carry their snake_case variant names (module docs).
/// Stable from T6.1.1 onward (a change is a breaking format change).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Ruleset {
    /// Minimum faan for a win (起糊): a hand below this cannot win
    /// (FR-V2). 0 admits chicken hands. Default 3 (FR-R1).
    pub min_fan: u8,
    /// Cap on total faan (封頂): the total is clamped to this value
    /// (FR-S3). Common house caps: 8, 10. Default 13 (FR-R1).
    pub fan_cap: u8,
    /// The spicy table (FR-S4). Default: `Full` — assumption, FR-R1
    /// lists the variants without naming a default (open question).
    pub spicy: Spicy,
    /// Base stake: the points value of a 3-faan hand (FR-S6: 8 = 二五雞,
    /// 16 = 五一, 32 = 一二蚊). Must be positive and a multiple of 4 —
    /// the exact-split requirement, see [`InvalidRuleset::BasePointsNotMultipleOfFour`]
    /// and `Ruleset::validate`. Default 8 (FR-R1).
    pub base_points_3_fan: i32,
    /// Who pays on a ron (FR-S5). Default: `DiscarderAll` (FR-S5).
    pub ron_payer: RonPayer,
    /// Whether the dealer keeps the deal after a draw (FR-M2). Default:
    /// `true` (FR-R1).
    pub dealer_stays_on_draw: bool,
    /// Whether all eligible winners win on one discard (一炮多響) or
    /// only the nearest one does (截糊) (FR-P3). Default: `true`
    /// (FR-R1, A7).
    pub multiple_winners: bool,
    /// Whether seven pairs is a winning shape (FR-V1). Default: `true`
    /// (FR-R1).
    pub seven_pairs: bool,
    /// Whether a concealed kong breaks the concealed-hand (門前清)
    /// condition for scoring. Default: `false` (FR-R1).
    pub concealed_kong_breaks_concealed_hand: bool,
    /// Whether Thirteen Orphans may rob a concealed kong (FR-K4).
    /// Default: `true` (FR-R1, HKMA exception).
    pub orphans_may_rob_concealed_kong: bool,
    /// Which liability (包牌) patterns the table plays (FR-N2).
    /// Default: great dragons + twelve-tile; the home extensions are
    /// off (FR-R1, A4).
    ///
    /// Wire shape (NFR-4, T6.1.1): the set as a JSON array of
    /// snake_case pattern names (the committed fixture shape, e.g.
    /// `["great_dragons","twelve_tile"]`) — the `BTreeSet`'s own
    /// serialization, so the set's sorted order is the wire order.
    pub liability: Liability,
    /// Size of the dead wall in tiles (FR-W3). Default: 14 for a
    /// 144-tile wall (FR-R1, A2).
    pub dead_wall: usize,
    /// The false-win penalty (FR-N1). Default: `PayCapToAll` (FR-R1).
    pub false_win_penalty: FalseWin,
    /// Whether the boat rule (過水) applies (FR-P5). Default: `true`
    /// (FR-R1).
    pub boat_rule: bool,
    /// Whether claims on the dealer's first discard are allowed (FR-P7).
    /// Default: `true` (FR-R1).
    pub claim_dealers_first_discard: bool,
}

impl Default for Ruleset {
    fn default() -> Self {
        Self {
            min_fan: 3,                                  // FR-R1
            fan_cap: 13,                                 // FR-R1
            spicy: Spicy::Full,                          // assumption; FR-R1 names no default
            base_points_3_fan: 8,                        // FR-R1 (二五雞)
            ron_payer: RonPayer::DiscarderAll,           // FR-S5 (default)
            dealer_stays_on_draw: true,                  // FR-R1
            multiple_winners: true,                      // FR-R1
            seven_pairs: true,                           // FR-R1
            concealed_kong_breaks_concealed_hand: false, // FR-R1
            orphans_may_rob_concealed_kong: true,        // FR-R1
            liability: Liability::from([
                LiabilityPattern::GreatDragons, // FR-R1
                LiabilityPattern::TwelveTile,   // FR-R1 (extensions off, A4)
            ]),
            dead_wall: 14,                            // FR-R1
            false_win_penalty: FalseWin::PayCapToAll, // FR-R1
            boat_rule: true,                          // FR-R1
            claim_dealers_first_discard: true,        // FR-R1
        }
    }
}

/// A [`Ruleset`] that failed [`Ruleset::validate`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum InvalidRuleset {
    /// `min_fan > fan_cap`: no hand could ever win.
    MinFanAboveCap {
        /// The offending `min_fan`.
        min_fan: u8,
        /// The offending `fan_cap`.
        fan_cap: u8,
    },
    /// `fan_cap > 13`: 13 is the highest canonical cap — the FR-S3
    /// default and the top of the common caps (8/10/13). Pre-clamp
    /// totals can exceed the cap (they are clamped, FR-S3), so a larger
    /// cap is reachable; this engine simply doesn't support it.
    FanCapTooHigh {
        /// The offending `fan_cap`.
        fan_cap: u8,
    },
    /// `base_points_3_fan <= 0`: a non-positive base stake is
    /// unplayable (FR-S6).
    BasePointsNonPositive {
        /// The offending `base_points_3_fan`.
        base_points_3_fan: i32,
    },
    /// `base_points_3_fan % 4 != 0`: the exact-split requirement — see
    /// `validate`'s docs for the rationale (Conventions, money
    /// arithmetic).
    BasePointsNotMultipleOfFour {
        /// The offending `base_points_3_fan`.
        base_points_3_fan: i32,
    },
    /// `false_win == OneLimitHand` with `base_points_3_fan % 12 != 0`:
    /// the OneLimitHand penalty splits the cap amount evenly across
    /// three players (FR-N1; T2.3.2). Under Full spicy the cap is
    /// `base × 2^(fan_cap − 3)` — a power of two is never divisible by
    /// 3, so the split is exact only when the base is a multiple of 3.
    /// Rule 5 enforces `% 12` (with rule 4) as a table-independent
    /// guard, conservatively over-restrictive for `Spicy::Half` with
    /// an odd `fan_cap` (Q10).
    OneLimitHandBaseNotDivisibleByThree {
        /// The offending `base_points_3_fan`.
        base_points_3_fan: i32,
    },
    /// `dead_wall >= 144`: the dead wall would consume the entire wall,
    /// leaving no live tiles (FR-W3; the `wall` module rejects it too).
    DeadWallTooLarge {
        /// The offending `dead_wall`.
        dead_wall: usize,
    },
}

impl fmt::Display for InvalidRuleset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InvalidRuleset::MinFanAboveCap { min_fan, fan_cap } => {
                write!(f, "min_fan ({min_fan}) is above fan_cap ({fan_cap})")
            }
            InvalidRuleset::FanCapTooHigh { fan_cap } => {
                write!(f, "fan_cap ({fan_cap}) is above the 13-faan maximum")
            }
            InvalidRuleset::BasePointsNonPositive { base_points_3_fan } => {
                write!(
                    f,
                    "base_points_3_fan ({base_points_3_fan}) must be positive"
                )
            }
            InvalidRuleset::BasePointsNotMultipleOfFour { base_points_3_fan } => {
                write!(
                    f,
                    "base_points_3_fan ({base_points_3_fan}) must be a multiple of 4"
                )
            }
            InvalidRuleset::OneLimitHandBaseNotDivisibleByThree { base_points_3_fan } => {
                write!(
                    f,
                    "base_points_3_fan ({base_points_3_fan}) must be a multiple of 12 for OneLimitHand (exact /3 penalty split)"
                )
            }
            InvalidRuleset::DeadWallTooLarge { dead_wall } => {
                write!(f, "dead wall of {dead_wall} is >= 144 tiles")
            }
        }
    }
}

impl std::error::Error for InvalidRuleset {}

impl Ruleset {
    /// Check the ruleset for contradictory or unplayable values (FR-R1).
    ///
    /// Checks run in this order; the first failure is returned:
    ///
    /// 1. `min_fan <= fan_cap` — otherwise no hand can ever win (FR-V2).
    /// 2. `fan_cap <= 13` — 13 is the highest canonical cap (FR-S3
    ///    default; common caps are 8/10/13). Pre-clamp totals can
    ///    exceed the cap (they are clamped, FR-S3), so a larger cap is
    ///    reachable; this engine doesn't support one.
    /// 3. `base_points_3_fan > 0` — a non-positive base stake is
    ///    unplayable (FR-S6).
    /// 4. `base_points_3_fan % 4 == 0` — the **exact-split
    ///    requirement** (Conventions, money arithmetic). Points are
    ///    `spicy × (base_points_3_fan / 8)` (FR-S4); in quarter-point
    ///    units the total payout is `spicy × base / 2`, the half split
    ///    is `spicy × base / 4`, and the quarter split is
    ///    `spicy × base / 8`. `base % 4 == 0` makes the total and the
    ///    half split integral for every spicy value; the standard
    ///    stakes 8/16/32 (multiples of 8) also make the quarter split
    ///    integral (see `tests::base_multiple_of_four_rationale`).
    ///    For non-standard admitted bases (4, 12, 20, …) the quarter
    ///    split is exact for every spicy ≥ 2, but a 0-fan (chicken)
    ///    win at base ≡ 4 (mod 8) — reachable only with `min_fan < 3`
    ///    — is inexact; the T2.3.1 payout layer must handle that
    ///    admitted combination explicitly.
    /// 5. `false_win == OneLimitHand` implies `base_points_3_fan % 12
    ///    == 0`: that penalty splits the cap amount evenly across three
    ///    players (FR-N1). Under Full spicy (the default) the cap is
    ///    `base × 2^(fan_cap − 3)` and a power of two is never
    ///    divisible by 3, so the split is exact only when the base is a
    ///    multiple of 3; combined with rule 4 that is `% 12` (e.g.
    ///    base 12 → cap 12288 → 4096 each). Rule 5 is a
    ///    table-independent guard, deliberately conservative: under
    ///    `Spicy::Half` with an odd `fan_cap` the cap carries a factor
    ///    of 3, so some bases the rule rejects are in fact exact (e.g.
    ///    base 8, cap 13 → cap 384 → 128 each; Q10). The standard
    ///    stakes 8/16/32 cannot use `OneLimitHand`.
    /// 6. `dead_wall < 144` — the dead wall must leave at least one
    ///    live tile (FR-W3).
    pub fn validate(&self) -> Result<(), InvalidRuleset> {
        if self.min_fan > self.fan_cap {
            return Err(InvalidRuleset::MinFanAboveCap {
                min_fan: self.min_fan,
                fan_cap: self.fan_cap,
            });
        }
        if self.fan_cap > 13 {
            return Err(InvalidRuleset::FanCapTooHigh {
                fan_cap: self.fan_cap,
            });
        }
        if self.base_points_3_fan <= 0 {
            return Err(InvalidRuleset::BasePointsNonPositive {
                base_points_3_fan: self.base_points_3_fan,
            });
        }
        if self.base_points_3_fan % 4 != 0 {
            return Err(InvalidRuleset::BasePointsNotMultipleOfFour {
                base_points_3_fan: self.base_points_3_fan,
            });
        }
        if self.false_win_penalty == FalseWin::OneLimitHand && self.base_points_3_fan % 12 != 0 {
            return Err(InvalidRuleset::OneLimitHandBaseNotDivisibleByThree {
                base_points_3_fan: self.base_points_3_fan,
            });
        }
        if self.dead_wall >= 144 {
            return Err(InvalidRuleset::DeadWallTooLarge {
                dead_wall: self.dead_wall,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FR-R1 is the spec: assert the default table field by field.
    #[test]
    fn default_matches_fr_r1_table() {
        let rules = Ruleset::default();
        assert_eq!(rules.min_fan, 3); // FR-R1
        assert_eq!(rules.fan_cap, 13); // FR-R1
        assert_eq!(rules.spicy, Spicy::Full); // assumption — FR-R1 names no default
        assert_eq!(rules.base_points_3_fan, 8); // FR-R1
        assert_eq!(rules.ron_payer, RonPayer::DiscarderAll); // FR-S5 (default)
        assert!(rules.dealer_stays_on_draw); // FR-R1
        assert!(rules.multiple_winners); // FR-R1
        assert!(rules.seven_pairs); // FR-R1
        assert!(!rules.concealed_kong_breaks_concealed_hand); // FR-R1
        assert!(rules.orphans_may_rob_concealed_kong); // FR-R1
        assert_eq!(
            rules.liability,
            Liability::from([LiabilityPattern::GreatDragons, LiabilityPattern::TwelveTile]),
        ); // FR-R1 (great dragons + twelve-tile; extensions off)
        assert_eq!(rules.dead_wall, 14); // FR-R1
        assert_eq!(rules.false_win_penalty, FalseWin::PayCapToAll); // FR-R1
        assert!(rules.boat_rule); // FR-R1
        assert!(rules.claim_dealers_first_discard); // FR-R1
        // The documented defaults are a valid ruleset.
        assert!(rules.validate().is_ok());
    }

    fn with_changes(f: impl FnOnce(&mut Ruleset)) -> Ruleset {
        let mut rules = Ruleset::default();
        f(&mut rules);
        rules
    }

    #[test]
    fn min_fan_above_cap_rejected() {
        let rules = with_changes(|r| {
            r.min_fan = 5;
            r.fan_cap = 3;
        });
        assert_eq!(
            rules.validate(),
            Err(InvalidRuleset::MinFanAboveCap {
                min_fan: 5,
                fan_cap: 3
            })
        );
    }

    #[test]
    fn min_fan_equal_to_cap_allowed() {
        let rules = with_changes(|r| r.min_fan = 13);
        assert!(rules.validate().is_ok());
    }

    #[test]
    fn fan_cap_above_13_rejected() {
        let rules = with_changes(|r| r.fan_cap = 14);
        assert_eq!(
            rules.validate(),
            Err(InvalidRuleset::FanCapTooHigh { fan_cap: 14 })
        );
    }

    #[test]
    fn common_house_caps_allowed() {
        for cap in [8u8, 10, 13] {
            let rules = with_changes(|r| r.fan_cap = cap);
            assert!(rules.validate().is_ok(), "cap {cap}");
        }
    }

    #[test]
    fn base_points_non_positive_rejected() {
        for base in [0i32, -4, -8] {
            let rules = with_changes(|r| r.base_points_3_fan = base);
            assert_eq!(
                rules.validate(),
                Err(InvalidRuleset::BasePointsNonPositive {
                    base_points_3_fan: base
                }),
                "base {base}"
            );
        }
    }

    #[test]
    fn base_points_not_multiple_of_four_rejected() {
        for base in [1i32, 2, 3, 5, 7, 10, 11] {
            let rules = with_changes(|r| r.base_points_3_fan = base);
            assert_eq!(
                rules.validate(),
                Err(InvalidRuleset::BasePointsNotMultipleOfFour {
                    base_points_3_fan: base
                }),
                "base {base}"
            );
        }
    }

    #[test]
    fn standard_stakes_allowed() {
        for base in [8i32, 16, 32, 64, 12] {
            let rules = with_changes(|r| r.base_points_3_fan = base);
            assert!(rules.validate().is_ok(), "base {base}");
        }
    }

    #[test]
    fn dead_wall_bounds() {
        let rules = with_changes(|r| r.dead_wall = 144);
        assert_eq!(
            rules.validate(),
            Err(InvalidRuleset::DeadWallTooLarge { dead_wall: 144 })
        );
        let rules = with_changes(|r| r.dead_wall = 143);
        assert!(rules.validate().is_ok());
        // dead = 0 is allowed (wall module: no dead wall, streams split
        // the live wall).
        let rules = with_changes(|r| r.dead_wall = 0);
        assert!(rules.validate().is_ok());
    }

    #[test]
    fn first_failure_is_reported_in_documented_order() {
        // Both min_fan > cap and cap > 13: check 1 fires first.
        let rules = with_changes(|r| {
            r.min_fan = 15;
            r.fan_cap = 14;
        });
        assert_eq!(
            rules.validate(),
            Err(InvalidRuleset::MinFanAboveCap {
                min_fan: 15,
                fan_cap: 14
            })
        );
        // Both an invalid base and an invalid dead wall: the base
        // checks (3, 4) fire before the dead wall (5).
        let rules = with_changes(|r| {
            r.base_points_3_fan = 0;
            r.dead_wall = 200;
        });
        assert_eq!(
            rules.validate(),
            Err(InvalidRuleset::BasePointsNonPositive {
                base_points_3_fan: 0
            })
        );
        let rules = with_changes(|r| {
            r.base_points_3_fan = 6;
            r.dead_wall = 200;
        });
        assert_eq!(
            rules.validate(),
            Err(InvalidRuleset::BasePointsNotMultipleOfFour {
                base_points_3_fan: 6
            })
        );
        // OneLimitHand with a base that passes %4 but fails %12, plus
        // an invalid dead wall: check 5 fires before the dead wall (6).
        let rules = with_changes(|r| {
            r.false_win_penalty = FalseWin::OneLimitHand;
            r.dead_wall = 200;
        });
        assert_eq!(
            rules.validate(),
            Err(InvalidRuleset::OneLimitHandBaseNotDivisibleByThree {
                base_points_3_fan: 8
            })
        );
    }

    /// Documents the rationale for the `% 4 == 0` guard (Conventions,
    /// money arithmetic): with `points = spicy × (base / 8)`, the
    /// quarter-unit amounts are total `spicy × base / 2`, half split
    /// `spicy × base / 4`, quarter split `spicy × base / 8`. For every
    /// value of both spicy tables and the standard stakes 8/16/32 all
    /// three are integral — no payout or payer split is ever rounded.
    /// (The `OneLimitHand` /3 split is handled by validate rule 5:
    /// `base % 12 == 0`.)
    #[test]
    fn base_multiple_of_four_rationale() {
        let half_spicy = [1u32, 2, 4, 8, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384];
        let full_spicy = [
            1u32, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192,
        ];
        for &spicy in half_spicy.iter().chain(full_spicy.iter()) {
            for &base in [8i32, 16, 32].iter() {
                // The quarter split is the strictest of the three.
                assert_eq!(
                    (spicy as i32 * base) % 8,
                    0,
                    "quarter split inexact for spicy {spicy}, base {base}"
                );
            }
        }
    }

    /// Validate rule 5: `OneLimitHand`'s /3 split is exact only when
    /// the base is a multiple of 3 (the cap is base × 2^k) — with rule
    /// 4 that is base % 12 (FR-N1; T2.3.2).
    #[test]
    fn one_limit_hand_base_must_divide_by_three() {
        let rules = with_changes(|r| {
            r.false_win_penalty = FalseWin::OneLimitHand;
        });
        assert_eq!(
            rules.validate(),
            Err(InvalidRuleset::OneLimitHandBaseNotDivisibleByThree {
                base_points_3_fan: 8
            })
        );
        // base 12: cap = 12 × 2^10 = 12288 → 4096 each, exact.
        let rules = with_changes(|r| {
            r.false_win_penalty = FalseWin::OneLimitHand;
            r.base_points_3_fan = 12;
        });
        rules.validate().unwrap();
    }
}
