//! Tile vocabulary for the full 144-tile Hong Kong set (FR-T1, FR-T2).
//!
//! There are 42 *kinds* ([`TileKind`]): 27 suited (3 suits × ranks 1–9),
//! 7 honors (4 winds + 3 dragons), and 8 flowers (4 seasons + 4 plants).
//! The 34 non-flower kinds have 4 copies each (136 tiles); each flower
//! appears once (8 tiles) — 144 concrete tiles ([`TileId`]) total.
//!
//! Identity is stable and canonical: `TileId`s 0–143 in this order —
//! dots 0–35 (rank-major, 4 copies per rank), bamboo 36–71,
//! characters 72–107, honors 108–135 (E, S, W, N, Red, Green, White ×4),
//! flowers 136–143 (Spring, Summer, Autumn, Winter, Plum, Orchid,
//! Chrysanthemum, Bamboo — the [`Flower`] enum order). The order is
//! pinned by `tests::canonical_tile_id_order_is_pinned`; changing it is
//! a breaking format decision.
//!
//! Names (used by the [`std::fmt::Display`] impl, [`str::parse`], the
//! fixtures, and — from T6.1.1 (NFR-4) — the serde wire format of
//! [`TileKind`]):
//! suits `1d`–`9d` (dots), `1s`–`9s` (bamboo), `1m`–`9m` (characters);
//! winds `E`, `S`, `W`, `N`; dragons `Red`, `Green`, `White`; flowers
//! `Spring`, `Summer`, `Autumn`, `Winter`, `Plum`, `Orchid`,
//! `Chrysanthemum`, `Bamboo`. Case is significant: `s` (bamboo) ≠ `S`
//! (south wind). The names are the stable wire names: a change is a
//! breaking format decision.

use std::fmt;
use std::str::FromStr;

/// A suited tile's suit.
///
/// The derived order (Dots < Bamboo < Characters) matches the
/// canonical kind order (see [`TileKind`]). Wire names (NFR-4,
/// T6.1.1): `"dots"`, `"bamboo"`, `"characters"` — stable from
/// T6.1.1 onward (a change is a breaking format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Suit {
    /// Dots (circles) — tile names `1d`–`9d`.
    Dots,
    /// Bamboo — tile names `1s`–`9s`.
    Bamboo,
    /// Characters — tile names `1m`–`9m`.
    Characters,
}

/// An honor tile kind: a wind or a dragon. Four copies of each.
///
/// The derived order (East, South, West, North, Red, Green, White)
/// matches the canonical kind order (see [`TileKind`]). Wire names
/// (NFR-4, T6.1.1): `"east"`…`"white"` (snake_case variant names) —
/// stable from T6.1.1 onward (a change is a breaking format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Honor {
    /// East wind — name `E`.
    East,
    /// South wind — name `S`.
    South,
    /// West wind — name `W`.
    West,
    /// North wind — name `N`.
    North,
    /// Red dragon — name `Red`.
    Red,
    /// Green dragon — name `Green`.
    Green,
    /// White dragon — name `White`.
    White,
}

/// A flower (bonus) tile: a season or a plant. One copy of each; flowers
/// never enter a concealed hand (see `hand` module).
///
/// The derived order (Spring…Bamboo) matches the canonical kind order
/// (see [`TileKind`]). Wire names (NFR-4, T6.1.1): `"spring"`…
/// `"bamboo"` (snake_case variant names) — stable from T6.1.1 onward
/// (a change is a breaking format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Flower {
    /// Spring — name `Spring`.
    Spring,
    /// Summer — name `Summer`.
    Summer,
    /// Autumn — name `Autumn`.
    Autumn,
    /// Winter — name `Winter`.
    Winter,
    /// Plum — name `Plum`.
    Plum,
    /// Orchid — name `Orchid`.
    Orchid,
    /// Chrysanthemum — name `Chrysanthemum`.
    Chrysanthemum,
    /// Bamboo (plant, not the bamboo suit) — name `Bamboo`.
    Bamboo,
}

/// The 42 distinct tiles of the 144-tile set.
///
/// Invariant: `Suited` ranks are 1–9. Every constructor in this crate
/// (`TileKind::all`, [`FromStr`]) upholds it; direct construction must
/// too.
///
/// The derived [`PartialOrd`] / [`Ord`] is the **canonical kind order**
/// (the order of [`TileKind::all`]): suited < honors < flowers, and
/// within each block the same order as there (rank-major dots, bamboo,
/// characters; E, S, W, N, Red, Green, White; Spring…Bamboo). The
/// engine's boat-rule bookkeeping (`BTreeSet<TileKind>`, Epic 3) relies
/// on it being total and deterministic.
///
/// Wire format (NFR-4, T6.1.1): the **pinned name string** — the same
/// names as [`std::fmt::Display`], [`str::parse`], and the fixtures
/// (`"1d"`, `"W"`, `"Red"`, `"Spring"`, …). A structural encoding
/// (variant + fields) would be shorter but is not the stable,
/// documented name that fixtures and clients use, so the name string
/// is the wire format (see the serde impls below). Stable from T6.1.1
/// onward (a change is a breaking format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TileKind {
    /// A suited tile: suit + rank 1–9. Four copies.
    Suited(Suit, u8),
    /// An honor tile (wind or dragon). Four copies.
    Honor(Honor),
    /// A flower tile. One copy.
    Flower(Flower),
}

/// A concrete tile instance in the 144-tile set (FR-T2).
///
/// The `u16` is the canonical ID, 0–143 (see the module docs for the
/// pinned order). Values outside 0–143 are invalid: `Wall::new` (the
/// `wall` module) rejects them, and [`TileId::kind`] panics on them —
/// the invariant is upheld at the construction boundary, not re-checked
/// per access.
///
/// Wire format (NFR-4, T6.1.1): the canonical ID number (`u16`,
/// 0–143). Rationale — **lossless round-trip**: two rivers may both
/// hold `1d` copies, and a name-only serialization cannot recover
/// which physical copy was where. [`TileKind`] carries the human
/// name; [`TileId`] carries the stable identity. IDs outside 0–143
/// are rejected at deserialization (the same boundary rule as the
/// `wall` module and [`TileId::kind`]). Stable from T6.1.1 onward (a
/// change is a breaking format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId(pub u16);

/// A tile name that could not be parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParseError {
    /// The string does not match any tile name (names are case-sensitive
    /// and exactly `1d`–`9d`, `1s`–`9s`, `1m`–`9m`, `E`, `S`, `W`, `N`,
    /// `Red`, `Green`, `White`, or one of the 8 flower names).
    Unknown,
    /// A suited name's rank digit is not 1–9 (e.g. `"0d"`).
    BadRank,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Unknown => write!(f, "unknown tile name"),
            ParseError::BadRank => write!(f, "tile rank must be 1-9"),
        }
    }
}

impl std::error::Error for ParseError {}

const HONORS: [Honor; 7] = [
    Honor::East,
    Honor::South,
    Honor::West,
    Honor::North,
    Honor::Red,
    Honor::Green,
    Honor::White,
];

const FLOWERS: [Flower; 8] = [
    Flower::Spring,
    Flower::Summer,
    Flower::Autumn,
    Flower::Winter,
    Flower::Plum,
    Flower::Orchid,
    Flower::Chrysanthemum,
    Flower::Bamboo,
];

/// The number of non-flower kinds (27 suited + 7 honors). The first 34 of
/// the 42 canonical kind indices are non-flower kinds.
pub(crate) const NON_FLOWER_KINDS: usize = 34;

/// The canonical index (0–41) of a kind in the module's kind order.
pub(crate) fn kind_index(kind: TileKind) -> usize {
    match kind {
        TileKind::Suited(suit, rank) => {
            assert!((1..=9).contains(&rank), "tile rank must be 1-9");
            suit as usize * 9 + (rank as usize - 1)
        }
        TileKind::Honor(honor) => NON_FLOWER_KINDS - 7 + honor as usize,
        TileKind::Flower(flower) => NON_FLOWER_KINDS + flower as usize,
    }
}

/// The kind at canonical index 0–41; panics on out-of-range indices.
///
/// Index layout: 0–26 suited (9 per suit), 27–33 honors, 34–41 flowers.
pub(crate) fn kind_at(index: usize) -> TileKind {
    if index < 27 {
        let suit = match index / 9 {
            0 => Suit::Dots,
            1 => Suit::Bamboo,
            _ => Suit::Characters,
        };
        TileKind::Suited(suit, (index % 9 + 1) as u8)
    } else if index < NON_FLOWER_KINDS {
        TileKind::Honor(HONORS[index - 27])
    } else {
        TileKind::Flower(FLOWERS[index - NON_FLOWER_KINDS])
    }
}

/// The kind of a canonical ID, or `None` if the ID is outside 0–143.
pub(crate) fn kind_of_id(id: u16) -> Option<TileKind> {
    (id < 144).then(|| {
        if id < 136 {
            kind_at((id / 4) as usize)
        } else {
            kind_at(NON_FLOWER_KINDS + (id - 136) as usize)
        }
    })
}

impl TileKind {
    /// All 42 kinds in canonical order: dots ranks 1–9, bamboo 1–9,
    /// characters 1–9, honors (E, S, W, N, Red, Green, White), then
    /// flowers (Spring, Summer, Autumn, Winter, Plum, Orchid,
    /// Chrysanthemum, Bamboo).
    pub const fn all() -> [TileKind; 42] {
        [
            TileKind::Suited(Suit::Dots, 1),
            TileKind::Suited(Suit::Dots, 2),
            TileKind::Suited(Suit::Dots, 3),
            TileKind::Suited(Suit::Dots, 4),
            TileKind::Suited(Suit::Dots, 5),
            TileKind::Suited(Suit::Dots, 6),
            TileKind::Suited(Suit::Dots, 7),
            TileKind::Suited(Suit::Dots, 8),
            TileKind::Suited(Suit::Dots, 9),
            TileKind::Suited(Suit::Bamboo, 1),
            TileKind::Suited(Suit::Bamboo, 2),
            TileKind::Suited(Suit::Bamboo, 3),
            TileKind::Suited(Suit::Bamboo, 4),
            TileKind::Suited(Suit::Bamboo, 5),
            TileKind::Suited(Suit::Bamboo, 6),
            TileKind::Suited(Suit::Bamboo, 7),
            TileKind::Suited(Suit::Bamboo, 8),
            TileKind::Suited(Suit::Bamboo, 9),
            TileKind::Suited(Suit::Characters, 1),
            TileKind::Suited(Suit::Characters, 2),
            TileKind::Suited(Suit::Characters, 3),
            TileKind::Suited(Suit::Characters, 4),
            TileKind::Suited(Suit::Characters, 5),
            TileKind::Suited(Suit::Characters, 6),
            TileKind::Suited(Suit::Characters, 7),
            TileKind::Suited(Suit::Characters, 8),
            TileKind::Suited(Suit::Characters, 9),
            TileKind::Honor(Honor::East),
            TileKind::Honor(Honor::South),
            TileKind::Honor(Honor::West),
            TileKind::Honor(Honor::North),
            TileKind::Honor(Honor::Red),
            TileKind::Honor(Honor::Green),
            TileKind::Honor(Honor::White),
            TileKind::Flower(Flower::Spring),
            TileKind::Flower(Flower::Summer),
            TileKind::Flower(Flower::Autumn),
            TileKind::Flower(Flower::Winter),
            TileKind::Flower(Flower::Plum),
            TileKind::Flower(Flower::Orchid),
            TileKind::Flower(Flower::Chrysanthemum),
            TileKind::Flower(Flower::Bamboo),
        ]
    }

    /// The number of copies of this kind in the 144-tile set: 4 for
    /// suited and honor kinds, 1 for flowers.
    pub const fn copies(&self) -> u8 {
        match self {
            TileKind::Suited(..) | TileKind::Honor(..) => 4,
            TileKind::Flower(..) => 1,
        }
    }

    /// The canonical ID of the first copy of this kind (0–142); the
    /// copies occupy `base_id` through `base_id + copies() - 1`.
    fn base_id(self) -> u16 {
        match self {
            TileKind::Flower(flower) => 136 + flower as u16,
            kind => kind_index(kind) as u16 * 4,
        }
    }
}

impl TileId {
    /// All 144 tile IDs in canonical order: for each kind in
    /// [`TileKind::all`], its `copies()` IDs in a run.
    pub fn all() -> [TileId; 144] {
        let mut out = [TileId(0); 144];
        let mut i = 0;
        for kind in TileKind::all() {
            for copy in 0..kind.copies() {
                out[i] = TileId(kind.base_id() + copy as u16);
                i += 1;
            }
        }
        out
    }

    /// The kind of this tile. Panics if the ID is outside 0–143 — that
    /// is a construction bug; `Wall::new` (the `wall` module) is the
    /// validating boundary.
    pub fn kind(&self) -> TileKind {
        kind_of_id(self.0)
            .unwrap_or_else(|| panic!("TileId({}) is not a canonical ID in 0..144", self.0))
    }
}

impl fmt::Display for TileKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TileKind::Suited(suit, rank) => {
                let letter = match suit {
                    Suit::Dots => 'd',
                    Suit::Bamboo => 's',
                    Suit::Characters => 'm',
                };
                write!(f, "{rank}{letter}")
            }
            TileKind::Honor(honor) => {
                let name = match honor {
                    Honor::East => "E",
                    Honor::South => "S",
                    Honor::West => "W",
                    Honor::North => "N",
                    Honor::Red => "Red",
                    Honor::Green => "Green",
                    Honor::White => "White",
                };
                f.write_str(name)
            }
            TileKind::Flower(flower) => {
                let name = match flower {
                    Flower::Spring => "Spring",
                    Flower::Summer => "Summer",
                    Flower::Autumn => "Autumn",
                    Flower::Winter => "Winter",
                    Flower::Plum => "Plum",
                    Flower::Orchid => "Orchid",
                    Flower::Chrysanthemum => "Chrysanthemum",
                    Flower::Bamboo => "Bamboo",
                };
                f.write_str(name)
            }
        }
    }
}

// Serde (NFR-4, T6.1.1): the pinned name string is the wire format —
// the same names as Display / FromStr / the fixtures (Conventions in
// docs/tasks.md). `FromStr` is the single parsing point, so the
// deserialization boundary carries the same validation (and the same
// error text) as `name.parse::<TileKind>()`.
#[cfg(feature = "serde")]
impl serde::Serialize for TileKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for TileKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        name.parse::<TileKind>().map_err(serde::de::Error::custom)
    }
}

// Serde (NFR-4, T6.1.1): the canonical ID number (see the struct
// docs for the lossless-round-trip rationale). Non-canonical IDs are
// rejected here rather than stored: `TileId` values only ever come
// from the canonical order in a validated game.
#[cfg(feature = "serde")]
impl serde::Serialize for TileId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u16(self.0)
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for TileId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = u16::deserialize(deserializer)?;
        if id > 143 {
            return Err(serde::de::Error::custom(format!(
                "TileId {id} is not a canonical ID (0..144)"
            )));
        }
        Ok(TileId(id))
    }
}

impl FromStr for TileKind {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = s.as_bytes();
        if bytes.len() == 2 {
            let rank = match bytes[0] {
                b'1'..=b'9' => bytes[0] - b'0',
                b'0' => return Err(ParseError::BadRank),
                _ => return Err(ParseError::Unknown),
            };
            let suit = match bytes[1] {
                b'd' => Suit::Dots,
                b's' => Suit::Bamboo,
                b'm' => Suit::Characters,
                _ => return Err(ParseError::Unknown),
            };
            return Ok(TileKind::Suited(suit, rank));
        }
        let honor = match s {
            "E" => Honor::East,
            "S" => Honor::South,
            "W" => Honor::West,
            "N" => Honor::North,
            "Red" => Honor::Red,
            "Green" => Honor::Green,
            "White" => Honor::White,
            _ => {
                let flower = match s {
                    "Spring" => Flower::Spring,
                    "Summer" => Flower::Summer,
                    "Autumn" => Flower::Autumn,
                    "Winter" => Flower::Winter,
                    "Plum" => Flower::Plum,
                    "Orchid" => Flower::Orchid,
                    "Chrysanthemum" => Flower::Chrysanthemum,
                    "Bamboo" => Flower::Bamboo,
                    _ => return Err(ParseError::Unknown),
                };
                return Ok(TileKind::Flower(flower));
            }
        };
        Ok(TileKind::Honor(honor))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pins the canonical ID order (Conventions in docs/tasks.md): dots
    /// 0–35 rank-major, bamboo 36–71, characters 72–107, honors 108–135,
    /// flowers 136–143 in enum order.
    #[test]
    fn canonical_tile_id_order_is_pinned() {
        let all = TileId::all();
        for (ids, suit) in [
            (0usize..36, Suit::Dots),
            (36..72, Suit::Bamboo),
            (72..108, Suit::Characters),
        ] {
            for id in ids {
                let expected_rank = (id % 36) / 4 + 1;
                assert_eq!(all[id], TileId(id as u16), "position {id}");
                assert_eq!(
                    all[id].kind(),
                    TileKind::Suited(suit, expected_rank as u8),
                    "position {id}"
                );
            }
        }
        for (i, honor) in HONORS.iter().enumerate() {
            for copy in 0..4 {
                let id = 108 + i * 4 + copy;
                assert_eq!(all[id].kind(), TileKind::Honor(*honor), "id {id}");
            }
        }
        for (i, flower) in FLOWERS.iter().enumerate() {
            assert_eq!(
                all[136 + i].kind(),
                TileKind::Flower(*flower),
                "id {}",
                136 + i
            );
        }
    }

    #[test]
    fn all_ids_are_144_and_unique() {
        let all = TileId::all();
        assert_eq!(all.len(), 144);
        let mut seen = [false; 144];
        for id in all {
            assert!((0..144).contains(&id.0), "id {} out of range", id.0);
            assert!(!seen[id.0 as usize], "duplicate id {}", id.0);
            seen[id.0 as usize] = true;
        }
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn kind_multiplicities_are_34_x_4_plus_8_x_1() {
        let mut counts = [0u8; 42];
        for id in TileId::all() {
            counts[kind_index(id.kind())] += 1;
        }
        let kinds = TileKind::all();
        for (kind, &count) in kinds.iter().zip(&counts) {
            assert_eq!(count, kind.copies(), "{kind:?}");
        }
        assert_eq!(counts.iter().filter(|&&c| c == 4).count(), 34);
        assert_eq!(counts.iter().filter(|&&c| c == 1).count(), 8);
    }

    #[test]
    fn ids_and_kinds_are_bijection() {
        let ids = TileId::all();
        for (i, kind) in TileKind::all().iter().enumerate() {
            let occurrences = ids.iter().filter(|id| id.kind() == *kind).count();
            assert_eq!(occurrences as u8, kind.copies(), "kind {i}");
        }
        // Every ID maps into a kind that is itself in TileKind::all().
        let all_kinds: Vec<TileKind> = TileKind::all().to_vec();
        for id in ids {
            assert!(
                all_kinds.contains(&id.kind()),
                "id {} maps out of range",
                id.0
            );
        }
    }

    /// Pins the exact fixture names (Conventions in docs/tasks.md).
    #[test]
    fn names_are_pinned() {
        let expected = [
            "1d",
            "2d",
            "3d",
            "4d",
            "5d",
            "6d",
            "7d",
            "8d",
            "9d",
            "1s",
            "2s",
            "3s",
            "4s",
            "5s",
            "6s",
            "7s",
            "8s",
            "9s",
            "1m",
            "2m",
            "3m",
            "4m",
            "5m",
            "6m",
            "7m",
            "8m",
            "9m",
            "E",
            "S",
            "W",
            "N",
            "Red",
            "Green",
            "White",
            "Spring",
            "Summer",
            "Autumn",
            "Winter",
            "Plum",
            "Orchid",
            "Chrysanthemum",
            "Bamboo",
        ];
        for (kind, name) in TileKind::all().iter().zip(expected) {
            assert_eq!(kind.to_string(), name, "display name for {kind:?}");
        }
    }

    #[test]
    fn display_parse_round_trips_all_42_kinds() {
        for kind in TileKind::all() {
            let name = kind.to_string();
            let parsed: TileKind = name
                .parse()
                .unwrap_or_else(|e| panic!("re-parsing {name:?} failed: {e}"));
            assert_eq!(parsed, kind);
        }
    }

    #[test]
    fn all_suit_ranks_parse() {
        for rank in 1..=9u8 {
            for (letter, suit) in [
                ('d', Suit::Dots),
                ('s', Suit::Bamboo),
                ('m', Suit::Characters),
            ] {
                let name = format!("{rank}{letter}");
                let kind: TileKind = name.parse().unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!(kind, TileKind::Suited(suit, rank));
            }
        }
    }

    #[test]
    fn rank_bounds_rejected() {
        // 0 is not a rank.
        assert_eq!("0d".parse::<TileKind>(), Err(ParseError::BadRank));
        assert_eq!("0s".parse::<TileKind>(), Err(ParseError::BadRank));
        assert_eq!("0m".parse::<TileKind>(), Err(ParseError::BadRank));
        // 10 is three characters: no such name exists.
        assert_eq!("10d".parse::<TileKind>(), Err(ParseError::Unknown));
        assert_eq!("10s".parse::<TileKind>(), Err(ParseError::Unknown));
        assert_eq!("10m".parse::<TileKind>(), Err(ParseError::Unknown));
    }

    #[test]
    fn unknown_names_rejected() {
        for name in [
            "", "X", "e", "s", "D", "1x", "1D", "1d ", " d", "Red ", "red", "East", "spring",
            "SPRING", "Bamboo ", "11m", "99d",
        ] {
            assert_eq!(
                name.parse::<TileKind>(),
                Err(ParseError::Unknown),
                "{name:?}"
            );
        }
    }

    #[test]
    fn case_separates_bamboo_from_south_wind() {
        let south: TileKind = "S".parse().unwrap();
        assert_eq!(south, TileKind::Honor(Honor::South));
        // Lowercase "s" alone is not a tile; "1s" is bamboo.
        assert_eq!("s".parse::<TileKind>(), Err(ParseError::Unknown));
        let bamboo: TileKind = "1s".parse().unwrap();
        assert_eq!(bamboo, TileKind::Suited(Suit::Bamboo, 1));
    }

    #[test]
    fn copies_is_4_or_1() {
        for kind in TileKind::all() {
            match kind {
                TileKind::Flower(_) => assert_eq!(kind.copies(), 1),
                _ => assert_eq!(kind.copies(), 4),
            }
        }
    }

    /// Pins the derived `Ord` to the canonical kind order (it is what
    /// the engine's `BTreeSet<TileKind>` bookkeeping sorts by).
    #[test]
    fn derived_order_is_the_canonical_kind_order() {
        let all = TileKind::all();
        for pair in all.windows(2) {
            assert!(
                pair[0] < pair[1],
                "{:?} must sort before {:?}",
                pair[0],
                pair[1]
            );
        }
        // Spot-check the block boundaries.
        assert!(TileKind::Suited(Suit::Characters, 9) < TileKind::Honor(Honor::East));
        assert!(TileKind::Honor(Honor::White) < TileKind::Flower(Flower::Spring));
    }

    #[test]
    fn kind_of_invalid_id_panics() {
        for bad in [144u16, 999, u16::MAX] {
            let id = TileId(bad);
            let msg = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| id.kind()));
            assert!(msg.is_err(), "TileId({bad}) should panic in kind()");
        }
    }
}
