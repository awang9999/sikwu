//! Scoring core (Epic 2): pure functions that score a completed hand —
//! no engine dependency (the biggest rules-risk area, per
//! `docs/architecture.md`).
//!
//! Story 2.1 (this module + [`decompose`]): the winning-hand shapes
//! (FR-V1). A [`CompletedHand`] captures a winner's tiles at the
//! winning moment — the concealed multiset plus the exposed melds in
//! completion order. [`decompose::decompose_standard`] breaks it into
//! the standard 4-sets + pair structure;
//! [`decompose::decompose_special`] recognizes the special shapes
//! (seven pairs, thirteen orphans, nine gates, four kongs). Later
//! stories (fan table, payout, penalties) build on these shapes and
//! take the win context — winds, flowers, win source, flags — as data.

pub mod decompose;
pub mod fans;
pub mod payout;
pub mod penalties;

use std::fmt;

use crate::hand::Hand;
use crate::meld::Meld;

/// A winner's completed hand: the concealed tiles plus the exposed
/// melds (in completion order — see the `meld` module).
///
/// **Tile-count invariant** (enforced by [`CompletedHand::new`]):
///
/// ```text
/// concealed tile count = 14 − 3×(#chow) − 3×(#pung) − 3×(#kong)
/// ```
///
/// i.e. `14 − 3×melds.len()`: every meld frees exactly 3 tiles from
/// the concealed count, kong included. A kong is physically 4 tiles,
/// but its fourth tile is the kong-replacement draw, which is already
/// part of the winner's 14-tile total — tile conservation gives the
/// winner 14 + (#kong) tiles in hand + melds, so a kong consumes 4 of
/// those while accounting for only 3 of the canonical 14. Equivalently,
/// a completed hand is always 4 sets + 1 pair with the melds as fixed
/// sets: with `m` melds the concealed part holds `3×(4 − m) + 2` tiles
/// — 14 with no melds, 8 with two kong melds, 2 with four (the
/// four-kongs shape, FR-V1).
///
/// Note: the T2.1.1 spec line writes `14 − 3×chow − 3×pung − 4×kong`;
/// read literally it rejects the spec's own acceptance states (two
/// kong melds → 6, but the acceptance hand has 8 concealed tiles;
/// four kongs → −2, but four kongs has a 2-tile concealed pair). The
/// `3×kong` form above is the one consistent with the acceptance
/// tests and with tile conservation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedHand {
    /// The concealed tiles. Flowers never enter a concealed hand (see
    /// [`Hand`]).
    pub concealed: Hand,
    /// The exposed melds, in completion order. At most four.
    pub melds: Vec<Meld>,
}

/// A structural error when building a [`CompletedHand`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CompletedHandError {
    /// More than four melds: a completed hand is 4 sets + 1 pair, so
    /// it has at most four sets (the four-kongs extreme).
    TooManyMelds {
        /// The number of melds supplied.
        actual: usize,
    },
    /// The concealed tile count is not
    /// `14 − 3×(#chow) − 3×(#pung) − 3×(#kong)` (equivalently
    /// `14 − 3×melds.len()`): the tiles do not form a completed hand —
    /// e.g. a 13-tile in-turn hand.
    InvalidConcealedCount {
        /// The concealed tile count the invariant requires.
        expected: usize,
        /// The concealed tile count actually supplied.
        actual: usize,
    },
}

impl fmt::Display for CompletedHandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyMelds { actual } => {
                write!(f, "a completed hand has at most four melds (got {actual})")
            }
            Self::InvalidConcealedCount { expected, actual } => write!(
                f,
                "concealed tile count {actual} does not match the completed-hand invariant (expected {expected})"
            ),
        }
    }
}

impl std::error::Error for CompletedHandError {}

impl CompletedHand {
    /// Build a completed hand, enforcing the tile-count invariant at
    /// the boundary (see the struct docs).
    ///
    /// The concealed part must hold exactly `14 − 3×melds.len()` tiles
    /// and there may be at most four melds. A 13-tile in-turn hand is
    /// rejected here — it is not a completed hand; the engine builds a
    /// `CompletedHand` only at a winning terminal.
    pub fn new(concealed: Hand, melds: Vec<Meld>) -> Result<Self, CompletedHandError> {
        if melds.len() > 4 {
            return Err(CompletedHandError::TooManyMelds {
                actual: melds.len(),
            });
        }
        let expected = 14 - 3 * melds.len();
        if concealed.len() != expected {
            return Err(CompletedHandError::InvalidConcealedCount {
                expected,
                actual: concealed.len(),
            });
        }
        Ok(Self { concealed, melds })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand::{Hand, Seat};
    use crate::meld::{Chow, Meld, MeldKind};
    use crate::tile::{Honor, Suit, TileKind};

    fn hand_from(names: &[&str]) -> Hand {
        let mut hand = Hand::new();
        for name in names {
            let kind: TileKind = name.parse().expect("valid tile name");
            hand.add(kind).expect("the hand accepts the tile");
        }
        hand
    }

    fn kong(tile: TileKind) -> Meld {
        Meld {
            kind: MeldKind::Kong { concealed: true },
            tile,
            source: None,
        }
    }

    fn four_kong_melds() -> Vec<Meld> {
        [
            TileKind::Honor(Honor::East),
            TileKind::Honor(Honor::South),
            TileKind::Honor(Honor::Red),
            TileKind::Honor(Honor::Green),
        ]
        .map(kong)
        .to_vec()
    }

    /// A 13-tile in-turn hand: the full characters suit plus a pair of
    /// Easts and a pair of Red dragons.
    fn thirteen_tiles() -> Hand {
        hand_from(&[
            "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "E", "E", "Red", "Red",
        ])
    }

    #[test]
    fn thirteen_tile_input_rejected_at_boundary() {
        // No melds: a completed hand needs 14 concealed tiles.
        let err = CompletedHand::new(thirteen_tiles(), Vec::new()).unwrap_err();
        assert_eq!(
            err,
            CompletedHandError::InvalidConcealedCount {
                expected: 14,
                actual: 13
            }
        );
    }

    #[test]
    fn concealed_count_must_match_the_melds() {
        // One chow meld: 11 concealed required, 13 supplied.
        let chow = Meld {
            kind: MeldKind::Chow(
                Chow::try_new([
                    TileKind::Suited(Suit::Characters, 1),
                    TileKind::Suited(Suit::Characters, 2),
                    TileKind::Suited(Suit::Characters, 3),
                ])
                .unwrap(),
            ),
            tile: TileKind::Suited(Suit::Characters, 2),
            source: Some(Seat::South),
        };
        let err = CompletedHand::new(thirteen_tiles(), vec![chow]).unwrap_err();
        assert_eq!(
            err,
            CompletedHandError::InvalidConcealedCount {
                expected: 11,
                actual: 13
            }
        );
    }

    #[test]
    fn four_kong_melds_leave_a_two_tile_pair() {
        // The invariant's extreme: 14 − 3×4 = 2.
        let completed = CompletedHand::new(hand_from(&["1m", "1m"]), four_kong_melds()).unwrap();
        assert_eq!(completed.concealed.len(), 2);
        assert_eq!(completed.melds.len(), 4);
    }

    #[test]
    fn four_melds_with_too_few_concealed_rejected() {
        let err = CompletedHand::new(Hand::new(), four_kong_melds()).unwrap_err();
        assert_eq!(
            err,
            CompletedHandError::InvalidConcealedCount {
                expected: 2,
                actual: 0
            }
        );
    }

    #[test]
    fn five_melds_rejected() {
        let mut melds = four_kong_melds();
        melds.push(kong(TileKind::Honor(Honor::White)));
        let err = CompletedHand::new(Hand::new(), melds).unwrap_err();
        assert_eq!(err, CompletedHandError::TooManyMelds { actual: 5 });
    }

    #[test]
    fn error_display_is_descriptive() {
        let too_many = CompletedHandError::TooManyMelds { actual: 5 };
        assert_eq!(
            too_many.to_string(),
            "a completed hand has at most four melds (got 5)"
        );
        let bad_count = CompletedHandError::InvalidConcealedCount {
            expected: 14,
            actual: 13,
        };
        assert_eq!(
            bad_count.to_string(),
            "concealed tile count 13 does not match the completed-hand invariant (expected 14)"
        );
    }
}
