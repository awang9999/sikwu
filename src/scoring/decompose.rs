//! Winning-hand shape decomposition (FR-V1): pure functions that break
//! a [`CompletedHand`] into its winning structure — the standard
//! 4-sets + pair form ([`decompose_standard`]) and the special shapes
//! ([`decompose_special`]).
//!
//! The search runs over the concealed part's 34-kind multiset in
//! canonical kind order (the order of [`TileKind::all`] restricted to
//! the non-flower kinds); the melds are fixed sets. Both functions are
//! total: a non-winning hand simply yields an empty vector. They are
//! microsecond-scale (NFR-5).

use std::collections::HashSet;

use crate::meld::{Meld, MeldKind};
use crate::tile::{Honor, NON_FLOWER_KINDS, Suit, TileKind, kind_at, kind_index};

use super::CompletedHand;

/// One way a completed hand can form the standard structure: four
/// sets plus a pair (the eye).
///
/// `sets` holds all four sets — the fixed meld sets first (in
/// [`CompletedHand::melds`] completion order), then the concealed sets
/// in the order the search finds them (lowest kind first). A hand can
/// have several distinct decompositions — e.g. three consecutive
/// ranks held three times each is either three chows or three pungs;
/// [`decompose_standard`] returns each distinct one exactly once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decomposition {
    /// The four sets: meld sets in completion order, then the
    /// concealed sets in ascending kind order.
    pub sets: Vec<SetShape>,
    /// The pair (eye) tile.
    pub pair: TileKind,
}

/// A set inside a [`Decomposition`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetShape {
    /// A chow, named by its start tile — the three ascending tiles of
    /// one suit beginning at `start` (a rank 1–7 suited tile).
    Chow(TileKind),
    /// A pung (three of a kind).
    Pung(TileKind),
    /// A kong (four of a kind). Produced only from kong melds: a
    /// 4-of-a-kind in the concealed part of a standard hand never
    /// stands alone as a set — it splits into a pung plus a chow
    /// member, or into the pair.
    Kong(TileKind),
}

/// Decompose a completed hand into the standard 4-sets + pair
/// structure.
///
/// The melds are fixed sets; the concealed part must form
/// `4 − melds.len()` sets plus the pair. Recursive backtracking over
/// the sorted 34-kind multiset: at each step the first non-zero kind
/// must be the start of a chow, a pung, or the pair. Returns one
/// [`Decomposition`] per distinct decomposition (empty if the hand is
/// not a standard win); the result order is the search order, which is
/// deterministic.
pub fn decompose_standard(hand: &CompletedHand) -> Vec<Decomposition> {
    debug_assert!(
        hand.melds.len() <= 4,
        "a completed hand has at most four melds"
    );
    let mut counts = [0u8; NON_FLOWER_KINDS];
    for (kind, count) in hand.concealed.iter() {
        counts[kind_index(kind)] = count;
    }
    let meld_sets: Vec<SetShape> = hand.melds.iter().map(meld_set_shape).collect();
    let sets_remaining = 4 - hand.melds.len();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    backtrack(
        &mut counts,
        sets_remaining,
        &mut found,
        None,
        &meld_sets,
        &mut seen,
        &mut out,
    );
    out
}

/// Decompose a completed hand into special shapes (FR-V1).
///
/// Four kongs is checked only when melds are present (it is the only
/// special shape that uses melds); the other three require no melds
/// and 14 concealed tiles (guaranteed by the [`CompletedHand`]
/// invariant). Returns at most one element — the four shapes are
/// mutually exclusive on real hands (seven pairs needs every count
/// even, thirteen orphans 12 singletons, nine gates a single suit,
/// four kongs four kong melds).
pub fn decompose_special(hand: &CompletedHand) -> Vec<SpecialShape> {
    let mut out = Vec::new();
    if !hand.melds.is_empty() {
        if four_kongs(hand) {
            out.push(SpecialShape::FourKongs);
        }
        return out;
    }
    let counts = concealed_counts(hand);
    if seven_pairs(&counts) {
        out.push(SpecialShape::SevenPairs);
    }
    if thirteen_orphans(&counts) {
        out.push(SpecialShape::ThirteenOrphans);
    }
    if nine_gates(&counts) {
        out.push(SpecialShape::NineGates);
    }
    out
}

/// A special winning shape that does not use the standard 4-sets +
/// pair structure (FR-V1).
///
/// Each shape is fully determined by the tiles, so the variants carry
/// no payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpecialShape {
    /// Seven pairs: 14 concealed tiles forming 7 pairs, no melds. A
    /// quadruple counts as two pairs (FR-S7 — Cantonese convention).
    SevenPairs,
    /// Thirteen orphans: all 13 terminal/honor kinds present, exactly
    /// one duplicated, no melds.
    ThirteenOrphans,
    /// Nine gates: one suit only, counts at least `1112345678999`,
    /// the 14th tile in the same suit, no melds.
    NineGates,
    /// Four kongs: four kong melds plus a 2-tile concealed pair.
    FourKongs,
}

/// The set a meld contributes to a [`Decomposition`].
fn meld_set_shape(meld: &Meld) -> SetShape {
    match meld.kind {
        // `tiles()` is ascending, so the first tile is the start.
        MeldKind::Chow(chow) => SetShape::Chow(chow.tiles()[0]),
        MeldKind::Pung => SetShape::Pung(meld.tile),
        MeldKind::Kong { .. } => SetShape::Kong(meld.tile),
    }
}

/// The concealed part as a count array over the 34 non-flower kinds.
fn concealed_counts(hand: &CompletedHand) -> [u8; NON_FLOWER_KINDS] {
    let mut counts = [0u8; NON_FLOWER_KINDS];
    for (kind, count) in hand.concealed.iter() {
        counts[kind_index(kind)] = count;
    }
    counts
}

/// Backtrack over the concealed multiset, always processing the first
/// non-zero kind: it must be the start of a chow, a pung, or the
/// pair.
///
/// `counts` is the remaining concealed multiset; `sets_remaining` the
/// concealed sets still to find; `found` the concealed sets found so
/// far; `pair` the pair once chosen. Distinct results are recorded in
/// `out` (deduplicated on the canonical key in `seen`).
fn backtrack(
    counts: &mut [u8; NON_FLOWER_KINDS],
    sets_remaining: usize,
    found: &mut Vec<SetShape>,
    pair: Option<TileKind>,
    meld_sets: &[SetShape],
    seen: &mut HashSet<(Vec<(u8, usize)>, usize)>,
    out: &mut Vec<Decomposition>,
) {
    let Some(i) = (0..NON_FLOWER_KINDS).find(|&i| counts[i] > 0) else {
        // Nothing left: a success only with all sets found and a pair.
        // (The invariant makes the other cases unreachable: the tile
        // count is exactly 3×sets + 2.)
        if sets_remaining == 0 {
            if let Some(pair) = pair {
                let mut sets = meld_sets.to_vec();
                sets.extend_from_slice(found);
                if seen.insert(key_of(&sets, pair)) {
                    out.push(Decomposition { sets, pair });
                }
            }
        }
        return;
    };
    let kind = kind_at(i);
    if sets_remaining > 0 {
        // Chow: only suited, and the run must stay within the suit
        // (rank ≤ 7 — at 8 or 9, i+2 would cross into the next suit).
        if let TileKind::Suited(_, rank) = kind {
            if rank <= 7 && counts[i + 1] > 0 && counts[i + 2] > 0 {
                counts[i] -= 1;
                counts[i + 1] -= 1;
                counts[i + 2] -= 1;
                found.push(SetShape::Chow(kind));
                backtrack(
                    counts,
                    sets_remaining - 1,
                    found,
                    pair,
                    meld_sets,
                    seen,
                    out,
                );
                found.pop();
                counts[i] += 1;
                counts[i + 1] += 1;
                counts[i + 2] += 1;
            }
        }
        // Pung.
        if counts[i] >= 3 {
            counts[i] -= 3;
            found.push(SetShape::Pung(kind));
            backtrack(
                counts,
                sets_remaining - 1,
                found,
                pair,
                meld_sets,
                seen,
                out,
            );
            found.pop();
            counts[i] += 3;
        }
    }
    // Pair.
    if pair.is_none() && counts[i] >= 2 {
        counts[i] -= 2;
        backtrack(
            counts,
            sets_remaining,
            found,
            Some(kind),
            meld_sets,
            seen,
            out,
        );
        counts[i] += 2;
    }
}

/// The canonical, order-independent key of a decomposition: the sets
/// as (variant, kind index) pairs sorted, plus the pair's kind index.
///
/// The backtracking can reach the same set multiset by different
/// branch orders — a hand holding both a chow and a pung of the same
/// kind (or a pair and a set) admits both orderings — so distinctness
/// is judged on this key.
fn key_of(sets: &[SetShape], pair: TileKind) -> (Vec<(u8, usize)>, usize) {
    let mut keys: Vec<(u8, usize)> = sets
        .iter()
        .map(|set| match set {
            SetShape::Chow(tile) => (0, kind_index(*tile)),
            SetShape::Pung(tile) => (1, kind_index(*tile)),
            SetShape::Kong(tile) => (2, kind_index(*tile)),
        })
        .collect();
    keys.sort_unstable();
    (keys, kind_index(pair))
}

/// Seven pairs: every count is even (a quad counts as two pairs,
/// FR-S7) and no kind appears more than four times (the 144-tile set
/// holds four of each kind). With 14 tiles (guaranteed by the
/// [`CompletedHand`] invariant) that is exactly 7 pairs.
fn seven_pairs(counts: &[u8; NON_FLOWER_KINDS]) -> bool {
    counts.iter().all(|&count| count <= 4 && count % 2 == 0)
}

/// The 13 terminal/honor kinds of thirteen orphans.
const ORPHAN_KINDS: [TileKind; 13] = [
    TileKind::Suited(Suit::Characters, 1),
    TileKind::Suited(Suit::Characters, 9),
    TileKind::Suited(Suit::Bamboo, 1),
    TileKind::Suited(Suit::Bamboo, 9),
    TileKind::Suited(Suit::Dots, 1),
    TileKind::Suited(Suit::Dots, 9),
    TileKind::Honor(Honor::East),
    TileKind::Honor(Honor::South),
    TileKind::Honor(Honor::West),
    TileKind::Honor(Honor::North),
    TileKind::Honor(Honor::Red),
    TileKind::Honor(Honor::Green),
    TileKind::Honor(Honor::White),
];

/// Thirteen orphans: each of the 13 terminal/honor kinds present,
/// exactly one of them duplicated, and no other kind at all (14
/// tiles).
fn thirteen_orphans(counts: &[u8; NON_FLOWER_KINDS]) -> bool {
    let mut present = 0;
    let mut duplicated = 0;
    for (index, &count) in counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        if count > 2
            || !ORPHAN_KINDS
                .iter()
                .any(|orphan| kind_index(*orphan) == index)
        {
            return false;
        }
        present += 1;
        if count == 2 {
            duplicated += 1;
        }
    }
    present == 13 && duplicated == 1
}

/// Nine gates: exactly one suit present, with counts at least
/// `1112345678999` — ranks 1 and 9 at least three copies, the middle
/// ranks at least one. With 14 tiles (guaranteed by the
/// [`CompletedHand`] invariant) the 14th tile is necessarily in that
/// suit.
fn nine_gates(counts: &[u8; NON_FLOWER_KINDS]) -> bool {
    let minimum = [3u8, 1, 1, 1, 1, 1, 1, 1, 3];
    for suit in 0..3 {
        let base = suit * 9;
        let single_suit = counts
            .iter()
            .enumerate()
            .all(|(i, &count)| count == 0 || (base..base + 9).contains(&i));
        if single_suit && (0..9).all(|rank| counts[base + rank] >= minimum[rank]) {
            return true;
        }
    }
    false
}

/// Four kongs: four kong melds, and the 2 concealed tiles (guaranteed
/// by the [`CompletedHand`] invariant) are one kind — the pair.
fn four_kongs(hand: &CompletedHand) -> bool {
    hand.melds.len() == 4
        && hand
            .melds
            .iter()
            .all(|meld| matches!(meld.kind, MeldKind::Kong { .. }))
        && hand
            .concealed
            .iter()
            .filter(|&(_, count)| count > 0)
            .count()
            == 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand::{Hand, Seat};
    use crate::meld::{Meld, MeldKind};
    use crate::scoring::{CompletedHand, CompletedHandError};
    use crate::tile::{Honor, TileKind};

    fn hand_from(names: &[&str]) -> Hand {
        let mut hand = Hand::new();
        for name in names {
            let kind: TileKind = name.parse().expect("valid tile name");
            hand.add(kind).expect("the hand accepts the tile");
        }
        hand
    }

    fn completed(names: &[&str]) -> CompletedHand {
        CompletedHand::new(hand_from(names), Vec::new()).expect("14 concealed tiles, no melds")
    }

    fn kong(tile: TileKind, concealed: bool, source: Option<Seat>) -> Meld {
        Meld {
            kind: MeldKind::Kong { concealed },
            tile,
            source,
        }
    }

    fn m(rank: u8) -> TileKind {
        TileKind::Suited(Suit::Characters, rank)
    }

    // --- T2.1.1: standard 4-sets + pair -------------------------------

    #[test]
    fn plain_all_chows_hand_decomposes() {
        // Four chows and a pair, no melds: decomposes, and only one
        // way (each chow's start tile is unique in the hand).
        let hand = completed(&[
            "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "1s", "2s", "3s", "1d", "1d",
        ]);
        assert_eq!(
            decompose_standard(&hand),
            vec![Decomposition {
                sets: vec![
                    SetShape::Chow(TileKind::Suited(Suit::Bamboo, 1)),
                    SetShape::Chow(m(1)),
                    SetShape::Chow(m(4)),
                    SetShape::Chow(m(7)),
                ],
                pair: TileKind::Suited(Suit::Dots, 1),
            }]
        );
        // A plain hand is not a special shape either.
        assert!(decompose_special(&hand).is_empty());
    }

    #[test]
    fn two_distinct_decompositions_both_returned() {
        // 777m 888m 999m: the chow/pung overlap family — the 9 tiles
        // are either three 789m chows or three pungs (7m/8m/9m).
        // Plus SSS and a pair of Easts: exactly two decompositions.
        let hand = completed(&[
            "7m", "7m", "7m", "8m", "8m", "8m", "9m", "9m", "9m", "S", "S", "S", "E", "E",
        ]);
        assert_eq!(
            decompose_standard(&hand),
            vec![
                Decomposition {
                    sets: vec![
                        SetShape::Chow(m(7)),
                        SetShape::Chow(m(7)),
                        SetShape::Chow(m(7)),
                        SetShape::Pung(TileKind::Honor(Honor::South)),
                    ],
                    pair: TileKind::Honor(Honor::East),
                },
                Decomposition {
                    sets: vec![
                        SetShape::Pung(m(7)),
                        SetShape::Pung(m(8)),
                        SetShape::Pung(m(9)),
                        SetShape::Pung(TileKind::Honor(Honor::South)),
                    ],
                    pair: TileKind::Honor(Honor::East),
                },
            ]
        );
    }

    #[test]
    fn two_kong_melds_concealed_part_is_two_sets_plus_pair() {
        let melds = vec![
            kong(TileKind::Honor(Honor::East), true, None),
            kong(TileKind::Honor(Honor::South), false, Some(Seat::East)),
        ];
        let completed = CompletedHand::new(
            hand_from(&["1m", "2m", "3m", "4m", "5m", "6m", "7m", "7m"]),
            melds,
        )
        .expect("8 concealed tiles with two kong melds");
        assert_eq!(
            decompose_standard(&completed),
            vec![Decomposition {
                sets: vec![
                    SetShape::Kong(TileKind::Honor(Honor::East)),
                    SetShape::Kong(TileKind::Honor(Honor::South)),
                    SetShape::Chow(m(1)),
                    SetShape::Chow(m(4)),
                ],
                pair: m(7),
            }]
        );
    }

    #[test]
    fn non_winning_14_tile_hand_decomposes_to_empty() {
        // Three pungs, a pair, and three unconnectable singles.
        let hand = completed(&[
            "1m", "3m", "3m", "3m", "5m", "7m", "7m", "7m", "9m", "3d", "3d", "3d", "E", "E",
        ]);
        assert!(decompose_standard(&hand).is_empty());
        assert!(decompose_special(&hand).is_empty());
    }

    // --- T2.1.2: special shapes ---------------------------------------

    #[test]
    fn seven_pairs_with_quad_is_positive() {
        // A quad counts as two pairs (FR-S7): quad + five pairs = 7.
        let hand = completed(&[
            "1m", "1m", "1m", "1m", "2s", "2s", "3s", "3s", "4d", "4d", "5d", "5d", "6m", "6m",
        ]);
        assert_eq!(decompose_special(&hand), vec![SpecialShape::SevenPairs]);
        // Not a standard hand either (one pung at most).
        assert!(decompose_standard(&hand).is_empty());
    }

    #[test]
    fn seven_pairs_near_miss_is_empty() {
        // Five pairs plus two singles (one pair broken).
        let hand = completed(&[
            "1m", "1m", "1m", "1m", "2s", "2s", "3s", "3s", "4d", "4d", "5d", "5d", "6m", "7m",
        ]);
        assert!(decompose_special(&hand).is_empty());
    }

    #[test]
    fn thirteen_orphans_is_positive() {
        let hand = completed(&[
            "1m", "1m", "9m", "1s", "9s", "1d", "9d", "E", "S", "W", "N", "Red", "Green", "White",
        ]);
        assert_eq!(
            decompose_special(&hand),
            vec![SpecialShape::ThirteenOrphans]
        );
    }

    #[test]
    fn thirteen_orphans_with_middle_tile_is_empty() {
        // 9d replaced by 5m: a terminal kind is missing.
        let hand = completed(&[
            "1m", "1m", "9m", "1s", "9s", "1d", "5m", "E", "S", "W", "N", "Red", "Green", "White",
        ]);
        assert!(decompose_special(&hand).is_empty());
    }

    #[test]
    fn nine_gates_is_positive() {
        // 1112345678999m with the 14th tile (5m) in the same suit.
        let hand = completed(&[
            "1m", "1m", "1m", "2m", "3m", "4m", "5m", "5m", "6m", "7m", "8m", "9m", "9m", "9m",
        ]);
        assert_eq!(decompose_special(&hand), vec![SpecialShape::NineGates]);
    }

    #[test]
    fn nine_gates_with_off_suit_tile_is_empty() {
        // The 14th tile (1s) is not in the suit.
        let hand = completed(&[
            "1m", "1m", "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "9m", "9m", "1s",
        ]);
        assert!(decompose_special(&hand).is_empty());
    }

    #[test]
    fn four_kongs_is_positive() {
        let melds = [
            kong(TileKind::Honor(Honor::East), true, None),
            kong(TileKind::Honor(Honor::South), false, Some(Seat::West)),
            kong(TileKind::Honor(Honor::Red), true, None),
            kong(TileKind::Honor(Honor::Green), false, Some(Seat::North)),
        ]
        .to_vec();
        let completed = CompletedHand::new(hand_from(&["1m", "1m"]), melds)
            .expect("2 concealed tiles with four kong melds");
        assert_eq!(decompose_special(&completed), vec![SpecialShape::FourKongs]);
        // Four kongs is also the standard structure: four sets + pair.
        assert_eq!(
            decompose_standard(&completed),
            vec![Decomposition {
                sets: vec![
                    SetShape::Kong(TileKind::Honor(Honor::East)),
                    SetShape::Kong(TileKind::Honor(Honor::South)),
                    SetShape::Kong(TileKind::Honor(Honor::Red)),
                    SetShape::Kong(TileKind::Honor(Honor::Green)),
                ],
                pair: m(1),
            }]
        );
    }

    #[test]
    fn four_kongs_with_concealed_singles_is_empty() {
        let melds = [
            kong(TileKind::Honor(Honor::East), true, None),
            kong(TileKind::Honor(Honor::South), true, None),
            kong(TileKind::Honor(Honor::Red), true, None),
            kong(TileKind::Honor(Honor::Green), true, None),
        ]
        .to_vec();
        // Two different concealed kinds: no pair.
        let completed = CompletedHand::new(hand_from(&["1m", "2m"]), melds)
            .expect("2 concealed tiles with four kong melds");
        assert!(decompose_special(&completed).is_empty());
        assert!(decompose_standard(&completed).is_empty());
    }

    #[test]
    fn meld_carrying_seven_pairs_multiset_rejected_at_boundary() {
        // Seven pairs with a meld is not a completed hand: the
        // invariant (11 concealed with one meld) rejects it before
        // any shape check runs.
        let err = CompletedHand::new(
            hand_from(&[
                "1m", "1m", "1m", "1m", "2s", "2s", "3s", "3s", "4d", "4d", "5d", "5d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: m(6),
                source: Some(Seat::East),
            }],
        )
        .unwrap_err();
        assert_eq!(
            err,
            CompletedHandError::InvalidConcealedCount {
                expected: 11,
                actual: 12
            }
        );
    }
}
