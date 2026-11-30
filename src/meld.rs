//! Exposed melds: chows, pungs, kongs (FR-B1, FR-N2).
//!
//! A [`Meld`] is a completed set a player has exposed on the table. It
//! records the shape ([`MeldKind`]), the tile kind the meld is of
//! ([`Meld::tile`]), and the provenance — the seat whose discard
//! completed the meld ([`Meld::source`]), or `None` for melds declared
//! from the player's own hand.
//!
//! **Completion order.** The per-player `Vec<Meld>` in engine state is
//! kept in the order the melds were completed (the order they were
//! declared). That order is what liability (FR-N2) and the
//! concealed-hand checks depend on: the liability algorithm walks the
//! vector to find the *last-completed* dragon pung (great dragons) or
//! same-suit set (twelve-tile), and whether a concealed kong broke
//! menzen is judged by its position in the order. `Meld` itself
//! carries no order index — the vector's position is the record.

use std::fmt;

use crate::hand::Seat;
#[cfg(feature = "serde")]
use crate::tile::Honor;
use crate::tile::TileKind;

/// A chow (順子): three ascending tiles of one suit, validated at
/// construction by [`Chow::try_new`].
///
/// Wire format (NFR-4, T6.1.1): the three tile names in ascending
/// order (`["1d","2d","3d"]`). Deserialization re-runs
/// [`Chow::try_new`], so a deserialized chow is always a legal chow
/// (a non-consecutive or mixed-suit triple is rejected at the
/// boundary). Stable from T6.1.1 onward (a change is a breaking
/// format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chow([TileKind; 3]);

/// A chow candidate that failed [`Chow::try_new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InvalidChow {
    /// One of the three tiles is not a suited tile (an honor or a
    /// flower).
    NotSuited,
    /// The three suited tiles are not all of the same suit.
    MixedSuits,
    /// The ranks are not three consecutive ascending ranks. Covers
    /// descending runs, the 8-9-1 wrap, duplicates, and gaps.
    NotConsecutive,
}

impl fmt::Display for InvalidChow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InvalidChow::NotSuited => f.write_str("chow tiles must all be suited"),
            InvalidChow::MixedSuits => f.write_str("chow tiles must all be of the same suit"),
            InvalidChow::NotConsecutive => {
                f.write_str("chow ranks must be three consecutive ascending ranks")
            }
        }
    }
}

impl std::error::Error for InvalidChow {}

impl Chow {
    /// Validate and build a chow from three tiles.
    ///
    /// The tiles must all be suited, all of one suit, and three
    /// consecutive ranks in ascending order (e.g. `2d 3d 4d`). Anything
    /// else is rejected: a descending run, the 8-9-1 wrap, mixed suits,
    /// honors or flowers, duplicates, and gaps. Ranks are 1–9 by the
    /// [`TileKind`] invariant, so `8 9 1` fails the consecutiveness
    /// check rather than an out-of-bounds access. Checks run in the
    /// order [`InvalidChow`] is documented: suited-ness, then suit
    /// equality, then consecutiveness.
    pub fn try_new(tiles: [TileKind; 3]) -> Result<Self, InvalidChow> {
        let [a, b, c] = tiles;
        let (suit_a, rank_a) = match a {
            TileKind::Suited(s, r) => (s, r),
            _ => return Err(InvalidChow::NotSuited),
        };
        let (suit_b, rank_b) = match b {
            TileKind::Suited(s, r) => (s, r),
            _ => return Err(InvalidChow::NotSuited),
        };
        let (suit_c, rank_c) = match c {
            TileKind::Suited(s, r) => (s, r),
            _ => return Err(InvalidChow::NotSuited),
        };
        if suit_a != suit_b || suit_a != suit_c {
            return Err(InvalidChow::MixedSuits);
        }
        if rank_b != rank_a + 1 || rank_c != rank_b + 1 {
            return Err(InvalidChow::NotConsecutive);
        }
        Ok(Self(tiles))
    }

    /// The three tiles of the chow, in ascending rank order.
    pub const fn tiles(&self) -> [TileKind; 3] {
        self.0
    }
}

// Serde (NFR-4, T6.1.1): the three tile-name strings, ascending (the
// chow's own order) — see the struct docs. Deserialization is exact
// (exactly three names, each parseable, and the triple must pass
// `Chow::try_new`): a chow out of the wire is always a legal chow.
#[cfg(feature = "serde")]
impl serde::Serialize for Chow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeTuple as _;
        let mut seq = serializer.serialize_tuple(3)?;
        for tile in self.0 {
            seq.serialize_element(&tile.to_string())?;
        }
        seq.end()
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Chow {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ThreeNames;
        impl<'de> serde::de::Visitor<'de> for ThreeNames {
            type Value = Chow;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a chow as three ascending same-suit tile names")
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Chow, A::Error> {
                let mut tiles = [TileKind::Honor(Honor::East); 3];
                for tile in &mut tiles {
                    let name = seq.next_element::<String>()?.ok_or_else(|| {
                        serde::de::Error::custom("a chow is exactly three tile names")
                    })?;
                    *tile = name.parse().map_err(serde::de::Error::custom)?;
                }
                if seq.next_element::<String>()?.is_some() {
                    return Err(serde::de::Error::custom(
                        "a chow is exactly three tile names",
                    ));
                }
                // Re-validate through the same constructor the crate
                // uses: a deserialized chow is always a legal chow.
                Chow::try_new(tiles).map_err(serde::de::Error::custom)
            }
        }
        deserializer.deserialize_seq(ThreeNames)
    }
}

/// The shape of an exposed meld.
///
/// Wire names (NFR-4, T6.1.1): `"chow"` (with its three tiles),
/// `"pung"`, `"kong"` (with its `concealed` flag) — externally
/// tagged, snake_case, stable from T6.1.1 onward (a change is a
/// breaking format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum MeldKind {
    /// A chow: three ascending tiles of one suit, validated by
    /// [`Chow::try_new`].
    Chow(Chow),
    /// A pung: three of a kind, claimed from a discard.
    Pung,
    /// A kong: four of a kind.
    ///
    /// `concealed: true` — declared from the konger's own hand; the
    /// tiles stay face-down and are hidden from other players'
    /// observations (FR-K4).
    /// `concealed: false` — face-up: either claimed from a discard
    /// ([`Meld::source`] is the discarder) or added to the konger's
    /// own exposed pung ([`Meld::source`] is `None`).
    Kong {
        /// Whether the kong is face-down (`true`, declared from the
        /// konger's own hand) or face-up (`false`, claimed or added).
        concealed: bool,
    },
}

/// An exposed meld with provenance (FR-B1).
///
/// [`Meld::tile`] is the tile kind the meld is of: for a pung or kong,
/// the kind of the set itself; for a chow, the tile the chow was
/// claimed on — one of the three tiles in the [`MeldKind::Chow`]
/// (invariant upheld by the engine at claim resolution, T4.1.1).
///
/// [`Meld::source`] records which seat's discard completed the meld:
///
/// - chow, pung, and a face-up kong claimed from a discard: `Some` —
///   the discarder;
/// - a kong declared from the konger's own hand (added or concealed):
///   `None`.
///
/// Provenance plus completion order (see the module docs) is what
/// liability (FR-N2) and the concealed-hand checks need: the engine
/// keeps each player's melds in a `Vec<Meld>` ordered by completion.
///
/// Wire format (NFR-4, T6.1.1): the fields as-is (`kind`, `tile`,
/// `source`) — stable from T6.1.1 onward (a change is a breaking
/// format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Meld {
    /// The shape of the meld.
    pub kind: MeldKind,
    /// The tile kind the meld is of (for a chow: the claimed discard).
    pub tile: TileKind,
    /// The seat that discarded the tile this meld was claimed from;
    /// `None` for melds declared from the player's own hand.
    pub source: Option<Seat>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::{Flower, Honor, Suit};

    fn suited(suit: Suit, rank: u8) -> TileKind {
        TileKind::Suited(suit, rank)
    }

    fn all_suits() -> [Suit; 3] {
        [Suit::Dots, Suit::Bamboo, Suit::Characters]
    }

    #[test]
    fn every_valid_run_is_accepted_in_every_suit() {
        for suit in all_suits() {
            for start in 1..=7u8 {
                let tiles = [
                    suited(suit, start),
                    suited(suit, start + 1),
                    suited(suit, start + 2),
                ];
                let chow = Chow::try_new(tiles).unwrap_or_else(|e| panic!("suit {suit:?}: {e}"));
                assert_eq!(chow.tiles(), tiles);
            }
        }
    }

    #[test]
    fn wrapping_8_9_1_rejected() {
        for suit in all_suits() {
            let tiles = [suited(suit, 8), suited(suit, 9), suited(suit, 1)];
            assert_eq!(
                Chow::try_new(tiles),
                Err(InvalidChow::NotConsecutive),
                "suit {suit:?}"
            );
        }
    }

    #[test]
    fn suit_mix_rejected() {
        let cases = [
            [
                suited(Suit::Dots, 1),
                suited(Suit::Dots, 2),
                suited(Suit::Characters, 3),
            ],
            [
                suited(Suit::Bamboo, 5),
                suited(Suit::Characters, 6),
                suited(Suit::Bamboo, 7),
            ],
            [
                suited(Suit::Dots, 8),
                suited(Suit::Characters, 9),
                suited(Suit::Dots, 1),
            ],
        ];
        for tiles in cases {
            assert_eq!(
                Chow::try_new(tiles),
                Err(InvalidChow::MixedSuits),
                "tiles {tiles:?}"
            );
        }
    }

    #[test]
    fn descending_and_non_monotone_rejected() {
        let cases = [
            [
                suited(Suit::Dots, 3),
                suited(Suit::Dots, 2),
                suited(Suit::Dots, 1),
            ],
            [
                suited(Suit::Characters, 9),
                suited(Suit::Characters, 8),
                suited(Suit::Characters, 7),
            ],
            // Non-monotone but not descending.
            [
                suited(Suit::Bamboo, 1),
                suited(Suit::Bamboo, 3),
                suited(Suit::Bamboo, 2),
            ],
        ];
        for tiles in cases {
            assert_eq!(
                Chow::try_new(tiles),
                Err(InvalidChow::NotConsecutive),
                "tiles {tiles:?}"
            );
        }
    }

    #[test]
    fn non_suited_tiles_rejected() {
        let honors = [
            TileKind::Honor(Honor::East),
            TileKind::Honor(Honor::South),
            TileKind::Honor(Honor::West),
        ];
        let dragons = [TileKind::Honor(Honor::Red); 3];
        let flowers = [
            TileKind::Flower(Flower::Spring),
            TileKind::Flower(Flower::Summer),
            TileKind::Flower(Flower::Autumn),
        ];
        let mixed = [
            suited(Suit::Characters, 1),
            TileKind::Honor(Honor::Red),
            TileKind::Honor(Honor::Green),
        ];
        for tiles in [honors, dragons, flowers, mixed] {
            assert_eq!(
                Chow::try_new(tiles),
                Err(InvalidChow::NotSuited),
                "tiles {tiles:?}"
            );
        }
    }

    #[test]
    fn duplicates_and_gaps_rejected() {
        let cases = [
            [
                suited(Suit::Characters, 5),
                suited(Suit::Characters, 5),
                suited(Suit::Characters, 6),
            ],
            [suited(Suit::Dots, 5); 3],
            [
                suited(Suit::Bamboo, 2),
                suited(Suit::Bamboo, 4),
                suited(Suit::Bamboo, 6),
            ],
        ];
        for tiles in cases {
            assert_eq!(
                Chow::try_new(tiles),
                Err(InvalidChow::NotConsecutive),
                "tiles {tiles:?}"
            );
        }
    }

    #[test]
    fn checks_run_in_documented_order() {
        // Not suited beats mixed suits (a suited pair plus an honor).
        let tiles = [
            suited(Suit::Dots, 1),
            suited(Suit::Dots, 2),
            TileKind::Honor(Honor::East),
        ];
        assert_eq!(Chow::try_new(tiles), Err(InvalidChow::NotSuited));
        // Mixed suits beats consecutiveness (consecutive ranks, mixed
        // suits).
        let tiles = [
            suited(Suit::Dots, 1),
            suited(Suit::Bamboo, 2),
            suited(Suit::Characters, 3),
        ];
        assert_eq!(Chow::try_new(tiles), Err(InvalidChow::MixedSuits));
    }

    #[test]
    fn meld_carries_shape_and_provenance() {
        let chow = Chow::try_new([
            suited(Suit::Characters, 2),
            suited(Suit::Characters, 3),
            suited(Suit::Characters, 4),
        ])
        .unwrap();
        // A chow claimed from West's discard.
        let meld = Meld {
            kind: MeldKind::Chow(chow),
            tile: suited(Suit::Characters, 3),
            source: Some(Seat::West),
        };
        assert!(matches!(meld.kind, MeldKind::Chow(_)));
        assert_eq!(meld.tile, suited(Suit::Characters, 3));
        assert_eq!(meld.source, Some(Seat::West));

        // A concealed kong is self-declared: no source.
        let kong = Meld {
            kind: MeldKind::Kong { concealed: true },
            tile: TileKind::Honor(Honor::Green),
            source: None,
        };
        assert!(matches!(kong.kind, MeldKind::Kong { concealed: true }));
        assert_eq!(kong.source, None);

        // A face-up kong can be a claim (source set) or an added kong
        // (source None).
        let open = Meld {
            kind: MeldKind::Kong { concealed: false },
            tile: TileKind::Honor(Honor::White),
            source: Some(Seat::North),
        };
        assert_eq!(open.source, Some(Seat::North));
        let added = Meld {
            kind: MeldKind::Kong { concealed: false },
            tile: TileKind::Honor(Honor::White),
            source: None,
        };
        assert_eq!(added.source, None);
    }

    #[test]
    fn meld_kinds_are_distinct_and_comparable() {
        let chow = MeldKind::Chow(
            Chow::try_new([
                suited(Suit::Dots, 1),
                suited(Suit::Dots, 2),
                suited(Suit::Dots, 3),
            ])
            .unwrap(),
        );
        let pung = MeldKind::Pung;
        let kong_open = MeldKind::Kong { concealed: false };
        let kong_concealed = MeldKind::Kong { concealed: true };
        assert_ne!(chow, pung);
        assert_ne!(pung, kong_open);
        assert_ne!(kong_open, kong_concealed);
        assert_eq!(kong_open, kong_open);
    }
}
