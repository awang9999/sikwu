//! The concealed hand: a multiset of non-flower tiles, plus the
//! [`Seat`] primitive every per-player structure is indexed by.
//!
//! [`Hand`] stores one count per non-flower [`TileKind`]
//! — 27 suited + 7 honors = 34 kinds — as a `[u8; 34]` array. Flowers
//! never enter a concealed hand: they are exposed immediately on being
//! drawn (FR-D2), so the multiset is over the 34 non-flower kinds and
//! [`Hand::add`] / [`Hand::remove`] reject flower kinds as a structural
//! invariant.
//!
//! `Hand` is a pure multiset: it enforces only "no flowers" and "no
//! underflow". The 13/14 tile size checks and tile conservation (144
//! across wall + hands + rivers + melds + flowers) are engine
//! invariants (Epic 3), deliberately out of scope here — the deal and
//! the turn loop are what establish and maintain them.
//!
//! [`Seat`] lives in this module (rather than `tile`) because a hand is
//! the first per-player object in the crate: the deal produces
//! `[Hand; 4]` in seat order and this module is the natural home for
//! the four seat positions. It is the shared domain primitive (player
//! index, seat wind) that later modules — meld, claims, scoring —
//! index by, so it is kept small and dependency-free here.

use crate::tile::NON_FLOWER_KINDS;
use crate::tile::{TileKind, kind_at, kind_index};

/// One of the four seat positions — also the player index: East = 0,
/// South = 1, West = 2, North = 3. Seat order is counter-clockwise
/// play order; the seat winds are the [`Honor`](crate::tile::Honor)
/// wind of the same name.
///
/// Wire names (NFR-4, T6.1.1): `"east"`, `"south"`, `"west"`,
/// `"north"` (snake_case variant names) — stable from T6.1.1 onward
/// (a change is a breaking format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Seat {
    /// East — player index 0.
    East,
    /// South — player index 1.
    South,
    /// West — player index 2.
    West,
    /// North — player index 3.
    North,
}

impl Seat {
    /// The seat at the given player index, or `None` for values ≥ 4.
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::East),
            1 => Some(Self::South),
            2 => Some(Self::West),
            3 => Some(Self::North),
            _ => None,
        }
    }

    /// The player index of the seat (0–3).
    pub const fn index(self) -> usize {
        match self {
            Self::East => 0,
            Self::South => 1,
            Self::West => 2,
            Self::North => 3,
        }
    }

    /// The seat immediately after this one in counter-clockwise play
    /// order — the seat that acts next (East → South → West → North →
    /// East). The chow-eligible seat for a discard is the discarder's
    /// `next` (FR-P4: the discarder sits to the claimant's left).
    pub const fn next(self) -> Self {
        Self::from_index((self.index() + 1) % 4).expect("a seat index is in 0..4")
    }
}

/// A structural error when modifying a [`Hand`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HandError {
    /// A flower tile was added to (or removed from) the hand. Flowers
    /// never enter a concealed hand (FR-D2) — the multiset is over the
    /// 34 non-flower kinds only.
    Flower,
    /// The kind is not in the hand (count 0) — removing would underflow.
    NotInHand,
}

impl std::fmt::Display for HandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HandError::Flower => f.write_str("flower tiles never enter a concealed hand"),
            HandError::NotInHand => f.write_str("the tile kind is not in the hand"),
        }
    }
}

impl std::error::Error for HandError {}

/// A concealed hand: a multiset of non-flower tiles over the 34
/// non-flower kinds (see the module docs for what is deliberately not
/// enforced here).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hand([u8; 34]);

impl Default for Hand {
    fn default() -> Self {
        Self::new()
    }
}

impl Hand {
    /// An empty hand (no tiles).
    pub const fn new() -> Self {
        Self([0; 34])
    }

    /// Add one tile of `kind` to the hand.
    ///
    /// Returns [`HandError::Flower`] for flower kinds — the structural
    /// invariant, not an error in the caller's data. Note that there is
    /// no 4-copy limit here: the wall contains only 4 copies of each
    /// kind, so a hand holding 5 of one kind is a conservation bug
    /// caught by the engine (Epic 3), not a `Hand` violation.
    pub fn add(&mut self, kind: TileKind) -> Result<(), HandError> {
        match kind {
            TileKind::Flower(_) => Err(HandError::Flower),
            kind => {
                self.0[kind_index(kind)] += 1;
                Ok(())
            }
        }
    }

    /// Remove one tile of `kind` from the hand.
    ///
    /// Returns [`HandError::Flower`] for flower kinds (they cannot be
    /// in the hand) and [`HandError::NotInHand`] if the hand holds no
    /// copy of the kind (underflow).
    pub fn remove(&mut self, kind: TileKind) -> Result<(), HandError> {
        match kind {
            TileKind::Flower(_) => Err(HandError::Flower),
            kind => {
                let index = kind_index(kind);
                if self.0[index] == 0 {
                    return Err(HandError::NotInHand);
                }
                self.0[index] -= 1;
                Ok(())
            }
        }
    }

    /// The number of copies of `kind` in the hand. Always 0 for flower
    /// kinds (they cannot be in the hand).
    pub fn get(&self, kind: TileKind) -> u8 {
        match kind {
            TileKind::Flower(_) => 0,
            kind => self.0[kind_index(kind)],
        }
    }

    /// The total number of tiles in the hand (the sum of the counts).
    ///
    /// The 13/14 size checks are the engine's (Epic 3), not this
    /// module's — see the module docs.
    pub fn len(&self) -> usize {
        self.0.iter().map(|&count| count as usize).sum()
    }

    /// Whether the hand holds no tiles.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Iterate over the kinds present, each with its count, in
    /// canonical kind order (the order of [`TileKind::all`]
    /// restricted to the 34 non-flower kinds). Kinds with count 0 are
    /// omitted.
    ///
    /// Re-adding the iterated tiles to an empty hand reconstructs the
    /// original multiset exactly.
    pub fn iter(&self) -> impl Iterator<Item = (TileKind, u8)> + '_ {
        (0..NON_FLOWER_KINDS)
            .filter(move |&index| self.0[index] != 0)
            .map(|index| (kind_at(index), self.0[index]))
    }
}

impl std::fmt::Display for Hand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut first = true;
        for (kind, count) in self.iter() {
            for _ in 0..count {
                if !first {
                    f.write_str(" ")?;
                }
                first = false;
                write!(f, "{kind}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::{Flower, Honor, Suit};

    fn suited(suit: Suit, rank: u8) -> TileKind {
        TileKind::Suited(suit, rank)
    }

    /// A realistic 13-tile hand: the full characters suit plus a pair
    /// of Easts and a pair of Red dragons.
    fn thirteen() -> Hand {
        let mut hand = Hand::new();
        for rank in 1..=9u8 {
            hand.add(suited(Suit::Characters, rank)).unwrap();
        }
        for _ in 0..2 {
            hand.add(TileKind::Honor(Honor::East)).unwrap();
        }
        for _ in 0..2 {
            hand.add(TileKind::Honor(Honor::Red)).unwrap();
        }
        hand
    }

    #[test]
    fn new_hand_is_empty() {
        let hand = Hand::new();
        assert!(hand.is_empty());
        assert_eq!(hand.len(), 0);
        assert_eq!(hand.iter().count(), 0);
        for kind in crate::tile::TileKind::all() {
            assert_eq!(hand.get(kind), 0);
        }
    }

    #[test]
    fn add_increments_counts_and_len() {
        let hand = thirteen();
        assert_eq!(hand.len(), 13);
        assert!(!hand.is_empty());
        for rank in 1..=9u8 {
            assert_eq!(hand.get(suited(Suit::Characters, rank)), 1);
        }
        assert_eq!(hand.get(TileKind::Honor(Honor::East)), 2);
        assert_eq!(hand.get(TileKind::Honor(Honor::Red)), 2);
        assert_eq!(hand.get(TileKind::Honor(Honor::Green)), 0);
    }

    #[test]
    fn remove_decrements_counts() {
        let mut hand = thirteen();
        hand.remove(TileKind::Honor(Honor::East)).unwrap();
        assert_eq!(hand.get(TileKind::Honor(Honor::East)), 1);
        assert_eq!(hand.len(), 12);
        hand.remove(suited(Suit::Characters, 5)).unwrap();
        assert_eq!(hand.len(), 11);
        assert!(!hand.is_empty());
    }

    #[test]
    fn double_remove_errors() {
        let mut hand = thirteen();
        hand.remove(TileKind::Honor(Honor::Red)).unwrap();
        hand.remove(TileKind::Honor(Honor::Red)).unwrap();
        assert_eq!(
            hand.remove(TileKind::Honor(Honor::Red)),
            Err(HandError::NotInHand)
        );
        // The hand is unchanged by the failed remove.
        assert_eq!(hand.get(TileKind::Honor(Honor::Red)), 0);
        assert_eq!(hand.len(), 11);
    }

    #[test]
    fn remove_from_empty_errors() {
        let mut hand = Hand::new();
        assert_eq!(
            hand.remove(TileKind::Suited(Suit::Dots, 1)),
            Err(HandError::NotInHand)
        );
        assert!(hand.is_empty());
    }

    #[test]
    fn flower_add_and_remove_rejected() {
        let mut hand = thirteen();
        for flower in [
            Flower::Spring,
            Flower::Summer,
            Flower::Autumn,
            Flower::Winter,
            Flower::Plum,
            Flower::Orchid,
            Flower::Chrysanthemum,
            Flower::Bamboo,
        ] {
            let kind = TileKind::Flower(flower);
            assert_eq!(hand.add(kind), Err(HandError::Flower));
            assert_eq!(hand.remove(kind), Err(HandError::Flower));
            assert_eq!(hand.get(kind), 0);
        }
        // The failed flower adds left the hand untouched.
        assert_eq!(hand.len(), 13);
    }

    #[test]
    fn iter_lists_present_kinds_in_canonical_order() {
        let mut hand = Hand::new();
        // Insert out of order: a high honor, then low suited kinds.
        hand.add(TileKind::Honor(Honor::White)).unwrap();
        hand.add(TileKind::Honor(Honor::White)).unwrap();
        hand.add(suited(Suit::Dots, 1)).unwrap();
        hand.add(suited(Suit::Bamboo, 9)).unwrap();
        hand.add(suited(Suit::Bamboo, 9)).unwrap();
        hand.add(suited(Suit::Bamboo, 9)).unwrap();
        let seen: Vec<(TileKind, u8)> = hand.iter().collect();
        assert_eq!(
            seen,
            vec![
                (suited(Suit::Dots, 1), 1),
                (suited(Suit::Bamboo, 9), 3),
                (TileKind::Honor(Honor::White), 2),
            ]
        );
        assert_eq!(hand.len(), 6);
    }

    #[test]
    fn iter_reconstruction_round_trips() {
        let original = thirteen();
        let mut rebuilt = Hand::new();
        for (kind, count) in original.iter() {
            for _ in 0..count {
                rebuilt.add(kind).unwrap();
            }
        }
        assert_eq!(rebuilt, original);
        assert_eq!(rebuilt.len(), original.len());
    }

    #[test]
    fn a_quad_is_possible_and_beyond_is_the_engines_concern() {
        let mut hand = Hand::new();
        for _ in 0..4 {
            hand.add(suited(Suit::Dots, 5)).unwrap();
        }
        assert_eq!(hand.get(suited(Suit::Dots, 5)), 4);
        // Hand is a pure multiset: a 5th copy is structurally possible
        // (the wall has only 4, so the engine's conservation invariant
        // is what catches such a bug).
        assert_eq!(hand.add(suited(Suit::Dots, 5)), Ok(()));
        assert_eq!(hand.get(suited(Suit::Dots, 5)), 5);
    }

    /// Out-of-range suited ranks must panic even in release builds (a
    /// silent in-bounds alias would corrupt a different kind's slot):
    /// `kind_index` enforces the 1–9 rank invariant with a plain assert.
    #[test]
    #[should_panic]
    fn add_out_of_range_suit_rank_panics() {
        let mut hand = Hand::new();
        let _ = hand.add(TileKind::Suited(Suit::Dots, 10));
    }

    #[test]
    fn seat_index_round_trips() {
        let seats = [Seat::East, Seat::South, Seat::West, Seat::North];
        for (index, seat) in seats.iter().enumerate() {
            assert_eq!(seat.index(), index);
            assert_eq!(Seat::from_index(index), Some(*seat));
        }
        assert_eq!(Seat::from_index(4), None);
        assert_eq!(Seat::from_index(usize::MAX), None);
    }

    #[test]
    fn display_lists_tiles_in_canonical_order() {
        let hand = thirteen();
        assert_eq!(hand.to_string(), "1m 2m 3m 4m 5m 6m 7m 8m 9m E E Red Red");
        assert_eq!(Hand::new().to_string(), "");
    }
}
