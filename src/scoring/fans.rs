//! Fan table and hand-shape fan collection (FR-S1, FR-S2).
//!
//! This is the data-driven fan table of `docs/architecture.md` §9.2:
//! every fan is a [`FanDef`] — name, value, category, exclusion list,
//! and a pure predicate over the win context ([`FaanContext`]) — and
//! [`collect_fans`] evaluates the table, applies the FR-S2 exclusions,
//! and applies the limit-hand formula.
//!
//! **Pass scope (Epic 2, pass B).** [`FAN_TABLE`] currently holds the
//! *hand-shape* entries only (FR-S1 hand shapes plus the limit hands).
//! The wind/dragon, flower, and win-condition entries — and
//! `total_fan` / `meets_minimum` / the payout layer — land in a later
//! pass and are simply absent from the table. [`collect_fans`] is
//! already structured for them:
//!
//! - A limit hand is scored on **Hand + WinCondition only** (FR-S2):
//!   [`collect_fans`] returns the highest limit fan plus any matched
//!   `WinCondition` entries. Until the win-condition entries exist the
//!   limit result is exactly one fan.
//! - The dragon-pung subsumption (FR-S2: small/great dragons already
//!   include their dragon-pung faan) is enforced through
//!   [`FanDef::excludes`] as soon as the dragon-pung entries land; the
//!   mechanism is already exercised by full flush subsuming mixed one
//!   suit.
//!
//! **The winning context.** [`FaanContext`] carries everything a fan
//! can depend on. [`WinSource`] and [`WinFlags`] are plain data the
//! engine fills in Epic 3/4 (tsumo/ron detection, kong and flower
//! replacements, heavenly/earthly, last tile); scoring treats them as
//! opaque inputs and never re-derives them.
//!
//! **Recorded assumptions (pass B, for domain review):**
//!
//! - *Small dragons* (5) is two dragon pungs plus the pair of the
//!   third dragon — the hand one tile away from great dragons;
//!   *great dragons* (8) is three dragon pungs, any pair. This is the
//!   reading the task's acceptance notes pin ("small dragons scores 5
//!   (not 5+2)" — the 2 dragon pungs; "great dragons scores 8 (not
//!   8+3)" — the 3 dragon pungs); the pair of a great-dragons hand is
//!   not constrained, and the two patterns are mutually exclusive.
//! - *Small winds* (6) is three wind pungs plus a wind pair
//!   (necessarily the fourth wind, one tile away from great winds).
//!   If the reference table intends "three wind pungs, any pair", the
//!   pair check in `pred_small_winds` is the single line to drop; the
//!   positive fixture (a wind pair) scores under either reading.
//! - *All orphans* (10) is 1s and 9s of **any** suit, no honors — a
//!   single suit holds only 8 such tiles, so a 14-tile hand cannot be
//!   one-suit.
//! - *Four concealed pungs* (10) counts four concealed pung/kong sets;
//!   the pair never counts (not even on a tsumo onto the pair).
//! - [`FanDef`] carries a `limit` flag beyond the task's struct sketch
//!   so the limit formula does not have to infer limit-ness from
//!   `value`.
//!
//! **Dual representations.** Some hands admit both a standard
//! decomposition and a special shape (four kongs is also four kong
//! sets + a pair; nine gates with a middle tile also standard
//! decomposes). The set-based predicates below see the four-kongs
//! shape through either representation, so the caller's [`BestShape`]
//! choice (FR-V6 best scoring) cannot change the collected faan.

use std::collections::HashSet;
use std::fmt;

use crate::hand::Seat;
use crate::meld::MeldKind;
use crate::tile::{Flower, Honor, NON_FLOWER_KINDS, TileKind, kind_at, kind_index};

use super::CompletedHand;
use super::decompose::{Decomposition, SetShape, SpecialShape};

/// How the winning tile was obtained (the win-condition data for the
/// FR-S1 win-condition fan).
///
/// Plain data: the engine constructs it in Epic 3/4; the
/// win-condition fan predicates (a later pass) consume it. Scoring
/// never re-derives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WinSource {
    /// Self-draw: the winning tile was drawn by the winner (including
    /// kong- and flower-replacement draws — see [`WinFlags`]).
    Tsumo,
    /// Win on a discard claimed from another seat.
    Ron {
        /// The discarder — the seat whose discard (or kong tile) was
        /// won. The HK "打手" (the one who "deals in" the winning
        /// discard); the payer under the DiscarderAll/DiscarderHalf
        /// models.
        dealer_in: Seat,
        /// `true` if the "discard" was a kong tile — the tile added to
        /// (or, for a robbed concealed kong, declared in) the
        /// konger's kong — rather than a normal discard.
        via_rob_kong: bool,
    },
}

/// The winning-condition flags (FR-S1 win conditions).
///
/// Plain data: the engine fills these from its own state in Epic 3/4
/// (turn position, draw source, kong tracking); the win-condition fan
/// predicates (a later pass) consume them. Scoring treats them as
/// opaque inputs and never re-derives them. All-false
/// ([`Default`]) is a plain mid-hand win with no special condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct WinFlags {
    /// The winning tile was the last tile of the hand: the last
    /// live-wall draw, or the final discard (the last-catch fan).
    pub last_tile: bool,
    /// The winning tile was a kong-replacement draw (a tail draw after
    /// a kong declaration — the win-on-kong fan).
    pub on_kong_replacement: bool,
    /// The winning tile was a kong-replacement draw of a kong — a
    /// double kong (8 faan). Implies [`WinFlags::on_kong_replacement`].
    pub on_kong_replacement_of_kong: bool,
    /// The winning tile was a flower-replacement draw. Per the
    /// reference table it counts as a kong replacement for the
    /// win-on-kong fan (and, like every tsumo, implies self-draw).
    pub on_flower_replacement: bool,
    /// Heavenly hand (天糊): the dealer won on the initial deal,
    /// before any discard (13 faan, a limit entry in a later pass).
    pub heavenly: bool,
    /// Earthly hand (地糊): a non-dealer won on the dealer's first
    /// discard (13 faan, a limit entry in a later pass).
    pub earthly: bool,
    /// The win was by robbing a kong (the rob-the-kong fan). Mirrors
    /// [`WinSource::Ron::via_rob_kong`] from the win-condition side.
    pub robbed_kong: bool,
}

/// The winning shape the hand is scored on (FR-V6).
///
/// A 14-tile hand can admit several standard decompositions and special
/// shapes; the caller (the engine, a later pass) scores each candidate
/// and passes the best-scoring one here.
///
/// Some hands admit **both** a standard decomposition and a special
/// shape (four kongs is also four kong sets + a pair; nine gates with a
/// middle tile also standard decomposes). The set-based predicates in
/// this module see the four-kongs shape through either representation,
/// so the choice cannot change the collected faan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BestShape<'a> {
    /// The best-scoring standard 4-sets + pair decomposition.
    Standard(&'a Decomposition),
    /// The special shape recognized for the hand.
    Special(&'a SpecialShape),
}

/// The win context every fan predicate is evaluated against.
///
/// Everything a fan can depend on: the completed hand, the winning
/// shape it is scored on, the winds, the winner's exposed flowers, and
/// the win source plus flags. The engine builds it in Epic 3/4;
/// scoring is a pure function of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaanContext<'a> {
    /// The winner's completed hand: the concealed multiset plus the
    /// exposed melds in completion order.
    pub hand: &'a CompletedHand,
    /// The winning shape the hand is scored on (FR-V6).
    pub best: BestShape<'a>,
    /// The winner's seat wind.
    pub seat_wind: Honor,
    /// The prevailing (round) wind.
    pub round_wind: Honor,
    /// The winner's exposed flowers (their flower rack).
    pub flowers: &'a [Flower],
    /// How the winning tile was obtained.
    pub source: WinSource,
    /// The winning-condition flags.
    pub flags: WinFlags,
    /// Whether a concealed kong broke the winner's fully-concealed
    /// (門前清) hand — consumed by the win-condition fan in a later
    /// pass together with the `Ruleset` (the hkmahjong.org rule makes
    /// the concealed-hand fan conditional on it).
    pub concealed_kong_broke_menzen: bool,
}

/// A fan, identified by a stable name for fixtures.
///
/// Pass B defines the hand-shape fans; the wind/dragon, flower, and
/// win-condition fan variants are added in a later pass. The
/// [`fmt::Display`] strings are the canonical fixture names —
/// snake_case, stable from here on (Conventions, `docs/tasks.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FanName {
    /// 平胡 — all four sets are chows (1 faan).
    AllChows,
    /// 碰碰和 — all four sets are pungs or kongs (3 faan).
    AllPungs,
    /// 混一色 — one suit plus at least one honor (3 faan).
    MixedOneSuit,
    /// 清一色 — all tiles one suit, no honors (7 faan). Subsumes
    /// [`FanName::MixedOneSuit`].
    FullFlush,
    /// 混幺九 — every tile a terminal (1/9) or an honor, with at
    /// least one of each (1 faan).
    MixedOrphans,
    /// 小三元 — two dragon pungs and the pair of the third dragon
    /// (5 faan).
    SmallDragons,
    /// 大三元 — three dragon pungs, any pair (8 faan).
    GreatDragons,
    /// 小風 — three wind pungs and a wind pair (6 faan).
    SmallWinds,
    /// 七對 — seven pairs, no melds (4 faan).
    SevenPairs,
    /// 字一色 — every tile an honor (10 faan, limit).
    AllHonors,
    /// 四暗刻 — four concealed pungs or kongs (10 faan, limit).
    FourConcealedPungs,
    /// 清幺九 — every tile a 1 or 9 (any suit), no honors (10 faan,
    /// limit).
    AllOrphans,
    /// 九蓮寶燈 — nine gates (10 faan, limit).
    NineGates,
    /// 大風 — a pung or kong of each of the four winds (13 faan,
    /// limit).
    GreatWinds,
    /// 四槓 — four kongs (13 faan, limit).
    FourKongs,
    /// 十三幺 — thirteen orphans (13 faan, limit).
    ThirteenOrphans,
}

impl fmt::Display for FanName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AllChows => "all_chows",
            Self::AllPungs => "all_pungs",
            Self::MixedOneSuit => "mixed_one_suit",
            Self::FullFlush => "full_flush",
            Self::MixedOrphans => "mixed_orphans",
            Self::SmallDragons => "small_dragons",
            Self::GreatDragons => "great_dragons",
            Self::SmallWinds => "small_winds",
            Self::SevenPairs => "seven_pairs",
            Self::AllHonors => "all_honors",
            Self::FourConcealedPungs => "four_concealed_pungs",
            Self::AllOrphans => "all_orphans",
            Self::NineGates => "nine_gates",
            Self::GreatWinds => "great_winds",
            Self::FourKongs => "four_kongs",
            Self::ThirteenOrphans => "thirteen_orphans",
        })
    }
}

/// The four fan categories (FR-S1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FanCategory {
    /// Hand-shape fans: the shape of the completed hand.
    Hand,
    /// Wind and dragon fans (a later pass).
    WindDragon,
    /// Flower fans (a later pass).
    Flower,
    /// Win-condition fans (a later pass).
    WinCondition,
}

/// One entry of the fan table: a fan's definition and its predicate.
#[derive(Clone, Copy)]
pub struct FanDef {
    /// The fan's identity (stable fixture name via [`fmt::Display`]).
    pub name: FanName,
    /// The fan's value in faan.
    pub value: u8,
    /// The fan's category (FR-S1).
    pub category: FanCategory,
    /// Whether this fan is a **limit** pattern (FR-S2, §9): when a
    /// limit fan matches, the hand's contribution is the highest limit
    /// value only — all other hand patterns are excluded and no
    /// wind/dragon or flower fan counts. The reference table's limit
    /// patterns are exactly its 10+ faan entries; the flag records
    /// that explicitly instead of inferring it from `value`.
    pub limit: bool,
    /// Fans this fan **subsumes** (FR-S2 exclusions): when this fan
    /// matches, each listed fan is dropped from the collected set even
    /// if its own predicate matched. (Pass B: full flush subsumes
    /// mixed one suit. Small/great dragons subsume the dragon-pung
    /// fans — their `excludes` lists are filled in when the
    /// dragon-pung entries land in a later pass.)
    pub excludes: &'static [FanName],
    /// The fan's predicate, evaluated against the win context.
    pub pred: fn(&FaanContext) -> bool,
}

// ---------------------------------------------------------------------
// Shared tile / set helpers
// ---------------------------------------------------------------------

/// Whether `kind` is a terminal (a suited 1 or 9).
fn is_terminal(kind: TileKind) -> bool {
    matches!(kind, TileKind::Suited(_, rank) if rank == 1 || rank == 9)
}

/// Whether `kind` is an honor (a wind or a dragon).
fn is_honor(kind: TileKind) -> bool {
    matches!(kind, TileKind::Honor(_))
}

/// Whether `kind` is a wind.
fn is_wind(kind: TileKind) -> bool {
    matches!(
        kind,
        TileKind::Honor(Honor::East | Honor::South | Honor::West | Honor::North)
    )
}

/// The 0–2 index of a dragon honor; `None` for winds.
fn dragon_index(honor: Honor) -> Option<usize> {
    match honor {
        Honor::Red => Some(0),
        Honor::Green => Some(1),
        Honor::White => Some(2),
        _ => None,
    }
}

/// The 0–3 index of a wind honor; `None` for dragons.
fn wind_index(honor: Honor) -> Option<usize> {
    match honor {
        Honor::East => Some(0),
        Honor::South => Some(1),
        Honor::West => Some(2),
        Honor::North => Some(3),
        _ => None,
    }
}

/// Tile counts over the 34 non-flower kinds of the winner's complete
/// hand: the concealed multiset plus the exposed melds expanded (a
/// chow contributes its three tiles, a pung three copies of its tile,
/// a kong four).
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

/// How many of the three suits are present, and whether any honor is
/// present.
fn suit_and_honor_presence(counts: &[u8; NON_FLOWER_KINDS]) -> (u8, bool) {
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
    (suits, honors)
}

/// One set of the winning structure, with whether it is concealed.
#[derive(Debug, Clone, Copy)]
struct SetView {
    /// The set's shape.
    shape: SetShape,
    /// Whether the set is face-down: a pung found in the concealed
    /// part (completed by a draw, including the winning tile) or a
    /// kong declared from the konger's own hand.
    concealed: bool,
}

/// The winning structure as four sets: the sets of a standard
/// decomposition, or — for the four-kongs special shape (the same hand
/// seen as a special shape) — the four kong melds. `None` for the other
/// special shapes, which have no 4-sets structure.
///
/// In a standard decomposition the first `melds.len()` sets are the
/// fixed meld sets in completion order: a kong is concealed only when
/// it was declared from the konger's own hand (a pung meld is always a
/// claim, and a face-up kong is face-up by definition). The remaining
/// sets were found in the concealed part and are face-down by
/// construction.
fn set_views(ctx: &FaanContext) -> Option<[SetView; 4]> {
    let melds = &ctx.hand.melds;
    let views: Vec<SetView> = match ctx.best {
        BestShape::Standard(decomposition) => decomposition
            .sets
            .iter()
            .enumerate()
            .map(|(i, set)| SetView {
                shape: *set,
                concealed: if i < melds.len() {
                    matches!(melds[i].kind, MeldKind::Kong { concealed: true })
                } else {
                    true
                },
            })
            .collect(),
        BestShape::Special(SpecialShape::FourKongs) => melds
            .iter()
            .map(|meld| SetView {
                shape: SetShape::Kong(meld.tile),
                concealed: matches!(meld.kind, MeldKind::Kong { concealed: true }),
            })
            .collect(),
        BestShape::Special(_) => return None,
    };
    Some(
        views
            .try_into()
            .expect("a standard decomposition / four-kongs shape has exactly four sets"),
    )
}

/// The pair (eye) of the winning structure, where it has one: the pair
/// of a standard decomposition, or the two concealed tiles of a
/// four-kongs hand (guaranteed to be one kind by the shape check).
fn winning_pair(ctx: &FaanContext) -> Option<TileKind> {
    match ctx.best {
        BestShape::Standard(decomposition) => Some(decomposition.pair),
        BestShape::Special(SpecialShape::FourKongs) => ctx
            .hand
            .concealed
            .iter()
            .find(|&(_, count)| count > 0)
            .map(|(kind, _)| kind),
        BestShape::Special(_) => None,
    }
}

/// For each of the four winds, whether the set structure contains a
/// pung or kong of it.
fn wind_set_flags(views: &[SetView; 4]) -> [bool; 4] {
    let mut flags = [false; 4];
    for view in views {
        if let SetShape::Pung(tile) | SetShape::Kong(tile) = view.shape {
            if let TileKind::Honor(h) = tile {
                if let Some(index) = wind_index(h) {
                    flags[index] = true;
                }
            }
        }
    }
    flags
}

/// For each of the three dragons, whether the set structure contains a
/// pung or kong of it.
fn dragon_set_flags(views: &[SetView; 4]) -> [bool; 3] {
    let mut flags = [false; 3];
    for view in views {
        if let SetShape::Pung(tile) | SetShape::Kong(tile) = view.shape {
            if let TileKind::Honor(h) = tile {
                if let Some(index) = dragon_index(h) {
                    flags[index] = true;
                }
            }
        }
    }
    flags
}

// ---------------------------------------------------------------------
// The hand-shape predicates (FR-S1)
// ---------------------------------------------------------------------

/// 平胡 (all chows, 1 faan): all four sets are chows.
fn pred_all_chows(ctx: &FaanContext) -> bool {
    set_views(ctx).is_some_and(|views| {
        views
            .iter()
            .all(|view| matches!(view.shape, SetShape::Chow(_)))
    })
}

/// 碰碰和 (all pungs, 3 faan): all four sets are pungs or kongs.
fn pred_all_pungs(ctx: &FaanContext) -> bool {
    set_views(ctx).is_some_and(|views| {
        views
            .iter()
            .all(|view| matches!(view.shape, SetShape::Pung(_) | SetShape::Kong(_)))
    })
}

/// 混一色 (mixed one suit, 3 faan): all tiles one suit plus at least
/// one honor. (An all-honor hand is [`FanName::AllHonors`]; the two
/// predicates are mutually exclusive — the FR-S2 subsumption is
/// recorded in [`FanDef::excludes`] regardless.)
fn pred_mixed_one_suit(ctx: &FaanContext) -> bool {
    let (suits, honors) = suit_and_honor_presence(&hand_tile_counts(ctx.hand));
    suits == 1 && honors
}

/// 清一色 (full flush, 7 faan): all tiles one suit, no honors.
fn pred_full_flush(ctx: &FaanContext) -> bool {
    let (suits, honors) = suit_and_honor_presence(&hand_tile_counts(ctx.hand));
    suits == 1 && !honors
}

/// 混幺九 (mixed orphans, 1 faan): every tile a terminal (1 or 9) or
/// an honor, with at least one suited tile and at least one honor —
/// an all-honor hand is [`FanName::AllHonors`] and an all-terminal
/// hand is [`FanName::AllOrphans`].
fn pred_mixed_orphans(ctx: &FaanContext) -> bool {
    let counts = hand_tile_counts(ctx.hand);
    let mut has_suited = false;
    let mut has_honor = false;
    for (index, &count) in counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let kind = kind_at(index);
        if is_honor(kind) {
            has_honor = true;
        } else if !is_terminal(kind) {
            return false;
        }
        has_suited = true;
    }
    has_suited && has_honor
}

/// 小三元 (small dragons, 5 faan): a pung or kong of two dragons and
/// the pair of the third — the hand one tile away from great dragons.
/// Mutually exclusive with [`pred_great_dragons`].
fn pred_small_dragons(ctx: &FaanContext) -> bool {
    let (Some(views), Some(pair)) = (set_views(ctx), winning_pair(ctx)) else {
        return false;
    };
    let Some(pair_dragon) = dragon_index_of(pair) else {
        return false;
    };
    dragon_set_flags(&views)
        .iter()
        .enumerate()
        .all(|(index, &pung)| pung == (index != pair_dragon))
}

/// 大三元 (great dragons, 8 faan): a pung or kong of each of the three
/// dragons; the pair is unconstrained. Mutually exclusive with
/// [`pred_small_dragons`].
fn pred_great_dragons(ctx: &FaanContext) -> bool {
    set_views(ctx).is_some_and(|views| dragon_set_flags(&views).iter().all(|&pung| pung))
}

/// 小風 (small winds, 6 faan): a pung or kong of three winds and a
/// wind pair (necessarily the fourth wind, one tile away from great
/// winds).
///
/// **Assumption (pass B):** the pair must be a wind. If the reference
/// table intends "three wind pungs, any pair", drop the pair check;
/// the positive fixture scores under either reading.
fn pred_small_winds(ctx: &FaanContext) -> bool {
    let (Some(views), Some(pair)) = (set_views(ctx), winning_pair(ctx)) else {
        return false;
    };
    let wind_sets = wind_set_flags(&views);
    wind_sets.iter().filter(|&&present| present).count() >= 3 && is_wind(pair)
}

/// 七對 (seven pairs, 4 faan): the hand is the seven-pairs special
/// shape.
fn pred_seven_pairs(ctx: &FaanContext) -> bool {
    matches!(ctx.best, BestShape::Special(SpecialShape::SevenPairs))
}

/// 字一色 (all honors, 10 faan, limit): every tile an honor.
fn pred_all_honors(ctx: &FaanContext) -> bool {
    let counts = hand_tile_counts(ctx.hand);
    counts[..NON_FLOWER_KINDS - 7]
        .iter()
        .all(|&count| count == 0)
}

/// 四暗刻 (four concealed pungs, 10 faan, limit): all four sets are
/// pungs or kongs and every one of them is concealed — a pung found in
/// the concealed part (completed by a draw, including the winning
/// tile) or a kong declared from the konger's own hand
/// (`MeldKind::Kong { concealed: true }`). A pung claimed from a
/// discard — or a face-up kong, whether claimed or added — breaks the
/// pattern. The pair never counts as a set.
fn pred_four_concealed_pungs(ctx: &FaanContext) -> bool {
    set_views(ctx).is_some_and(|views| {
        views.iter().all(|view| {
            view.concealed && matches!(view.shape, SetShape::Pung(_) | SetShape::Kong(_))
        })
    })
}

/// 清幺九 (all orphans, 10 faan, limit): every tile a 1 or 9 (any
/// suit), no honors. A single suit holds only 8 such tiles, so the 14
/// tiles come from all three suits.
fn pred_all_orphans(ctx: &FaanContext) -> bool {
    let counts = hand_tile_counts(ctx.hand);
    counts
        .iter()
        .enumerate()
        .all(|(index, &count)| count == 0 || is_terminal(kind_at(index)))
}

/// 九蓮寶燈 (nine gates, 10 faan, limit): the hand is the nine-gates
/// special shape.
fn pred_nine_gates(ctx: &FaanContext) -> bool {
    matches!(ctx.best, BestShape::Special(SpecialShape::NineGates))
}

/// 大風 (great winds, 13 faan, limit): a pung or kong of each of the
/// four winds.
fn pred_great_winds(ctx: &FaanContext) -> bool {
    set_views(ctx).is_some_and(|views| wind_set_flags(&views).iter().all(|&pung| pung))
}

/// 四槓 (four kongs, 13 faan, limit): the hand is the four-kongs
/// shape — as the special shape, or (the same hand) as the standard
/// structure of four kong sets.
fn pred_four_kongs(ctx: &FaanContext) -> bool {
    matches!(ctx.best, BestShape::Special(SpecialShape::FourKongs))
        || set_views(ctx).is_some_and(|views| {
            views
                .iter()
                .all(|view| matches!(view.shape, SetShape::Kong(_)))
        })
}

/// 十三幺 (thirteen orphans, 13 faan, limit): the hand is the
/// thirteen-orphans special shape.
fn pred_thirteen_orphans(ctx: &FaanContext) -> bool {
    matches!(ctx.best, BestShape::Special(SpecialShape::ThirteenOrphans))
}

/// The 0–2 dragon index of a tile kind; `None` for suited tiles and
/// winds.
fn dragon_index_of(kind: TileKind) -> Option<usize> {
    match kind {
        TileKind::Honor(h) => dragon_index(h),
        _ => None,
    }
}

/// The fan table (FR-S1, FR-S2) — pass B: the hand-shape entries.
///
/// The order is the reference table's (the non-limit shapes first,
/// then the limit hands); [`collect_fans`] reports fans in this order.
/// The wind/dragon, flower, and win-condition entries land in a later
/// pass.
pub const FAN_TABLE: &[FanDef] = &[
    FanDef {
        name: FanName::AllChows,
        value: 1,
        category: FanCategory::Hand,
        limit: false,
        excludes: &[],
        pred: pred_all_chows,
    },
    FanDef {
        name: FanName::AllPungs,
        value: 3,
        category: FanCategory::Hand,
        limit: false,
        excludes: &[],
        pred: pred_all_pungs,
    },
    FanDef {
        name: FanName::MixedOneSuit,
        value: 3,
        category: FanCategory::Hand,
        limit: false,
        excludes: &[],
        pred: pred_mixed_one_suit,
    },
    FanDef {
        name: FanName::FullFlush,
        value: 7,
        category: FanCategory::Hand,
        limit: false,
        excludes: &[FanName::MixedOneSuit],
        pred: pred_full_flush,
    },
    FanDef {
        name: FanName::MixedOrphans,
        value: 1,
        category: FanCategory::Hand,
        limit: false,
        excludes: &[],
        pred: pred_mixed_orphans,
    },
    FanDef {
        name: FanName::SmallDragons,
        value: 5,
        category: FanCategory::Hand,
        limit: false,
        excludes: &[],
        pred: pred_small_dragons,
    },
    FanDef {
        name: FanName::GreatDragons,
        value: 8,
        category: FanCategory::Hand,
        limit: false,
        excludes: &[],
        pred: pred_great_dragons,
    },
    FanDef {
        name: FanName::SmallWinds,
        value: 6,
        category: FanCategory::Hand,
        limit: false,
        excludes: &[],
        pred: pred_small_winds,
    },
    FanDef {
        name: FanName::SevenPairs,
        value: 4,
        category: FanCategory::Hand,
        limit: false,
        excludes: &[],
        pred: pred_seven_pairs,
    },
    FanDef {
        name: FanName::AllHonors,
        value: 10,
        category: FanCategory::Hand,
        limit: true,
        excludes: &[],
        pred: pred_all_honors,
    },
    FanDef {
        name: FanName::FourConcealedPungs,
        value: 10,
        category: FanCategory::Hand,
        limit: true,
        excludes: &[],
        pred: pred_four_concealed_pungs,
    },
    FanDef {
        name: FanName::AllOrphans,
        value: 10,
        category: FanCategory::Hand,
        limit: true,
        excludes: &[],
        pred: pred_all_orphans,
    },
    FanDef {
        name: FanName::NineGates,
        value: 10,
        category: FanCategory::Hand,
        limit: true,
        excludes: &[],
        pred: pred_nine_gates,
    },
    FanDef {
        name: FanName::GreatWinds,
        value: 13,
        category: FanCategory::Hand,
        limit: true,
        excludes: &[],
        pred: pred_great_winds,
    },
    FanDef {
        name: FanName::FourKongs,
        value: 13,
        category: FanCategory::Hand,
        limit: true,
        excludes: &[],
        pred: pred_four_kongs,
    },
    FanDef {
        name: FanName::ThirteenOrphans,
        value: 13,
        category: FanCategory::Hand,
        limit: true,
        excludes: &[],
        pred: pred_thirteen_orphans,
    },
];

/// Collect the fans that score for the context (FR-S1, FR-S2).
///
/// Evaluates every predicate of [`FAN_TABLE`], applies the exclusions
/// (a matched fan subsumes the fans listed in its [`FanDef::excludes`]),
/// and applies the limit-hand formula:
///
/// - **A limit fan matched** — the hand's contribution is the
///   **highest** limit value only: all other hand patterns are
///   excluded, and no wind/dragon or flower fan counts (FR-S2: a limit
///   hand is scored on Hand + WinCondition only). Win-condition fans
///   still stack on the limit — the win-condition entries land in a
///   later pass, so today the limit result is exactly one fan. When two
///   limit fans tie on value, the first in table order is reported.
/// - **No limit fan matched** — every matched fan (all categories)
///   scores additively, in table order.
///
/// The result is a `(name, value)` list; for a limit hand it is the
/// limit fan first, then any win-condition fans in table order.
pub fn collect_fans(ctx: &FaanContext) -> Vec<(FanName, u8)> {
    let matched: Vec<&FanDef> = FAN_TABLE.iter().filter(|def| (def.pred)(ctx)).collect();

    // Exclusions (FR-S2): a matched fan subsumes the fans it lists.
    let subsumed: HashSet<FanName> = matched
        .iter()
        .flat_map(|def| def.excludes)
        .copied()
        .collect();
    let matched: Vec<&FanDef> = matched
        .iter()
        .copied()
        .filter(|def| !subsumed.contains(&def.name))
        .collect();

    // Limit-hand formula (FR-S2): the highest limit value only. The
    // fold keeps the first fan of the maximum value (table order is
    // the tie-break).
    let limit: Option<&FanDef> = matched.iter().fold(None, |highest, def| {
        if !def.limit {
            return highest;
        }
        match highest {
            Some(current) if current.value >= def.value => Some(current),
            _ => Some(def),
        }
    });

    match limit {
        Some(highest) => {
            let mut out = vec![(highest.name, highest.value)];
            // Win-condition fans stack on a limit hand (FR-S2); none
            // exist until the later pass. The name guard keeps a
            // win-condition limit entry (heavenly/earthly, later pass)
            // from being listed twice.
            out.extend(
                matched
                    .iter()
                    .filter(|def| def.name != highest.name)
                    .filter(|def| def.category == FanCategory::WinCondition)
                    .map(|def| (def.name, def.value)),
            );
            out
        }
        None => matched.iter().map(|def| (def.name, def.value)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hand::Hand;
    use crate::meld::Meld;
    use crate::scoring::decompose::{decompose_special, decompose_standard};

    fn hand_from(names: &[&str]) -> Hand {
        let mut hand = Hand::new();
        for name in names {
            let kind: TileKind = name.parse().expect("valid tile name");
            hand.add(kind).expect("the hand accepts the tile");
        }
        hand
    }

    /// A completed hand of 14 concealed tiles and no melds.
    fn completed(names: &[&str]) -> CompletedHand {
        CompletedHand::new(hand_from(names), Vec::new()).expect("14 concealed tiles, no melds")
    }

    /// Collect the fans for `hand` scored on `best`, with neutral
    /// winds (East seat / East round), no flowers, tsumo, and no flags.
    fn collect_fans_for<'a>(hand: &'a CompletedHand, best: BestShape<'a>) -> Vec<(FanName, u8)> {
        collect_fans(&FaanContext {
            hand,
            best,
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[],
            source: WinSource::Tsumo,
            flags: WinFlags::default(),
            concealed_kong_broke_menzen: false,
        })
    }

    /// Collect the fans for a standard-decomposable hand, scored on its
    /// first decomposition (unique for every test hand below).
    fn collect_standard(hand: &CompletedHand) -> Vec<(FanName, u8)> {
        let decompositions = decompose_standard(hand);
        assert!(
            !decompositions.is_empty(),
            "hand must standard-decompose: {hand:?}"
        );
        collect_fans_for(hand, BestShape::Standard(&decompositions[0]))
    }

    /// Collect the fans for a special-shape hand, asserting the shape is
    /// exactly `shape`.
    fn collect_special(hand: &CompletedHand, shape: &SpecialShape) -> Vec<(FanName, u8)> {
        let special = decompose_special(hand);
        assert_eq!(special, vec![*shape]);
        collect_fans_for(hand, BestShape::Special(&special[0]))
    }

    fn kong(tile: TileKind, concealed: bool, source: Option<Seat>) -> Meld {
        Meld {
            kind: MeldKind::Kong { concealed },
            tile,
            source,
        }
    }

    fn red() -> TileKind {
        TileKind::Honor(Honor::Red)
    }

    fn green() -> TileKind {
        TileKind::Honor(Honor::Green)
    }

    fn white() -> TileKind {
        TileKind::Honor(Honor::White)
    }

    // --- table shape (domain-review fixtures) -------------------------

    #[test]
    fn fan_table_values_and_flags_match_the_reference() {
        let expected: &[(FanName, u8, bool)] = &[
            (FanName::AllChows, 1, false),
            (FanName::AllPungs, 3, false),
            (FanName::MixedOneSuit, 3, false),
            (FanName::FullFlush, 7, false),
            (FanName::MixedOrphans, 1, false),
            (FanName::SmallDragons, 5, false),
            (FanName::GreatDragons, 8, false),
            (FanName::SmallWinds, 6, false),
            (FanName::SevenPairs, 4, false),
            (FanName::AllHonors, 10, true),
            (FanName::FourConcealedPungs, 10, true),
            (FanName::AllOrphans, 10, true),
            (FanName::NineGates, 10, true),
            (FanName::GreatWinds, 13, true),
            (FanName::FourKongs, 13, true),
            (FanName::ThirteenOrphans, 13, true),
        ];
        assert_eq!(FAN_TABLE.len(), expected.len());
        for (def, &(name, value, limit)) in FAN_TABLE.iter().zip(expected) {
            assert_eq!(def.name, name);
            assert_eq!(def.value, value);
            assert_eq!(def.limit, limit);
            assert_eq!(def.category, FanCategory::Hand);
        }
        // The FR-S2 subsumption is recorded on the table.
        let full_flush = FAN_TABLE
            .iter()
            .find(|def| def.name == FanName::FullFlush)
            .expect("full flush is in the table");
        assert_eq!(full_flush.excludes, &[FanName::MixedOneSuit]);
    }

    #[test]
    fn fan_names_have_stable_display_strings() {
        let expected: &[(FanName, &str)] = &[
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
        ];
        for &(name, string) in expected {
            assert_eq!(name.to_string(), string);
        }
    }

    // --- one positive per fan -----------------------------------------

    #[test]
    fn all_chows_scores_one() {
        let hand = completed(&[
            "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "1s", "2s", "3s", "1d", "1d",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(fans, vec![(FanName::AllChows, 1)]);
    }

    #[test]
    fn all_pungs_scores_three() {
        // One claimed pung keeps the hand from also being four
        // concealed pungs (a fully concealed all-pungs hand is four
        // concealed pungs — every set is face-down).
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "1m", "1m", "4s", "4s", "4s", "E", "E", "E", "2m", "2m",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Dots, 7),
                source: Some(Seat::West),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let fans = collect_standard(&completed);
        assert_eq!(fans, vec![(FanName::AllPungs, 3)]);
    }

    #[test]
    fn mixed_one_suit_scores_three() {
        let hand = completed(&[
            "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "E", "E", "E", "S", "S",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(fans, vec![(FanName::MixedOneSuit, 3)]);
    }

    #[test]
    fn full_flush_does_not_also_score_mixed_one_suit() {
        // All dots: full flush (7) — the mixed-one-suit predicate is
        // false (no honors), and the FR-S2 subsumption is recorded on
        // the table regardless.
        let hand = completed(&[
            "1d", "2d", "3d", "4d", "5d", "6d", "7d", "8d", "9d", "1d", "1d", "1d", "2d", "2d",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(fans, vec![(FanName::FullFlush, 7)]);
    }

    #[test]
    fn mixed_orphans_scores_one_alongside_all_pungs() {
        // Terminals and honors: no chow of 1s/9s/honors exists, so the
        // hand is all pungs as well — both fans stack (no limit). One
        // claimed pung keeps four concealed pungs out.
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "1m", "1m", "9m", "9m", "9m", "1s", "1s", "1s", "E", "E",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Bamboo, 9),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let fans = collect_standard(&completed);
        assert_eq!(
            fans,
            vec![(FanName::AllPungs, 3), (FanName::MixedOrphans, 1),]
        );
    }

    #[test]
    fn small_dragons_scores_five_not_five_plus_the_dragon_pungs() {
        // Two dragon pungs + the pair of the third dragon + two chows:
        // exactly small dragons. (The dragon-pung entries land in a
        // later pass and are subsumed via `excludes` there; the chows
        // keep all pungs out, so the list is a single entry.)
        let hand = completed(&[
            "Red", "Red", "Red", "Green", "Green", "Green", "White", "White", "1m", "2m", "3m",
            "4d", "5d", "6d",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(fans, vec![(FanName::SmallDragons, 5)]);
    }

    #[test]
    fn great_dragons_scores_eight_not_eight_plus_the_dragon_pungs() {
        // Three dragon pungs + a chow + a non-dragon pair: great
        // dragons only — small dragons is excluded (it needs exactly
        // two dragon pungs with the pair of the third).
        let hand = completed(&[
            "Red", "Red", "Red", "Green", "Green", "Green", "White", "White", "White", "1m", "2m",
            "3m", "4d", "4d",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(fans, vec![(FanName::GreatDragons, 8)]);
    }

    #[test]
    fn small_winds_scores_six_alongside_mixed_one_suit() {
        // Three wind pungs + a chow + the pair of the fourth wind. The
        // hand is necessarily one suit plus honors, so mixed one suit
        // stacks (non-limit fans are additive; the reference table
        // lists no subsumption here).
        let hand = completed(&[
            "E", "E", "E", "S", "S", "S", "W", "W", "W", "1m", "2m", "3m", "N", "N",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(
            fans,
            vec![(FanName::MixedOneSuit, 3), (FanName::SmallWinds, 6),]
        );
    }

    #[test]
    fn small_winds_requires_three_wind_pungs() {
        // Two wind pungs: no small winds (and nothing else scores).
        let hand = completed(&[
            "E", "E", "E", "S", "S", "S", "1m", "2m", "3m", "4d", "5d", "6d", "N", "N",
        ]);
        let fans = collect_standard(&hand);
        assert!(fans.is_empty(), "expected no fan, got {fans:?}");
    }

    #[test]
    fn small_winds_requires_a_wind_pair() {
        // Three wind pungs but a non-wind pair: no small winds under
        // the recorded pass-B assumption (flagged for domain review).
        // Mixed one suit still scores — the hand is one suit plus
        // honors.
        let hand = completed(&[
            "E", "E", "E", "S", "S", "S", "W", "W", "W", "1m", "2m", "3m", "4m", "4m",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(fans, vec![(FanName::MixedOneSuit, 3)]);
    }

    #[test]
    fn seven_pairs_scores_four() {
        // Quad counts as two pairs (FR-S7); three suits, no honors.
        let hand = completed(&[
            "1m", "1m", "1m", "1m", "2s", "2s", "3s", "3s", "4d", "4d", "5d", "5d", "6m", "6m",
        ]);
        let fans = collect_special(&hand, &SpecialShape::SevenPairs);
        assert_eq!(fans, vec![(FanName::SevenPairs, 4)]);
    }

    #[test]
    fn all_honors_limit_scores_ten_not_ten_plus_seven_pairs() {
        // Seven pairs of honors: all honors (10, limit) subsumes seven
        // pairs (4) — the limit formula returns the limit fan alone.
        let hand = completed(&[
            "E", "E", "S", "S", "W", "W", "N", "N", "Red", "Red", "Green", "Green", "White",
            "White",
        ]);
        let fans = collect_special(&hand, &SpecialShape::SevenPairs);
        assert_eq!(fans, vec![(FanName::AllHonors, 10)]);
    }

    #[test]
    fn four_concealed_pungs_via_concealed_kongs_scores_ten() {
        // Two concealed kong melds + two pungs in the concealed part:
        // all four sets are concealed pungs/kongs — the limit fan, and
        // all pungs (3) is excluded by the limit formula.
        let completed = CompletedHand::new(
            hand_from(&["1m", "1m", "1m", "9m", "9m", "9m", "4d", "4d"]),
            vec![kong(red(), true, None), kong(green(), true, None)],
        )
        .expect("8 concealed tiles with two kong melds");
        let fans = collect_standard(&completed);
        assert_eq!(fans, vec![(FanName::FourConcealedPungs, 10)]);
    }

    #[test]
    fn a_face_up_kong_breaks_four_concealed_pungs() {
        // The same tiles, but the green kong is face-up (claimed):
        // one exposed set — only all pungs scores.
        let completed = CompletedHand::new(
            hand_from(&["1m", "1m", "1m", "9m", "9m", "9m", "4d", "4d"]),
            vec![
                kong(red(), true, None),
                kong(green(), false, Some(Seat::South)),
            ],
        )
        .expect("8 concealed tiles with two kong melds");
        let fans = collect_standard(&completed);
        assert_eq!(fans, vec![(FanName::AllPungs, 3)]);
    }

    #[test]
    fn all_orphans_limit_scores_ten() {
        // 1s and 9s across the suits, no honors: all orphans (10,
        // limit) subsumes all pungs (3). One claimed pung keeps four
        // concealed pungs (the other 10-fan limit, which would tie and
        // win by table order) out.
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "1m", "1m", "9m", "9m", "9m", "1s", "1s", "1s", "1d", "1d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Bamboo, 9),
                source: Some(Seat::North),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let fans = collect_standard(&completed);
        assert_eq!(fans, vec![(FanName::AllOrphans, 10)]);
    }

    #[test]
    fn nine_gates_limit_scores_ten_not_ten_plus_full_flush() {
        // Nine gates (10, limit) subsumes full flush (7) — the limit
        // formula returns the limit fan alone.
        let hand = completed(&[
            "1m", "1m", "1m", "2m", "3m", "4m", "5m", "5m", "6m", "7m", "8m", "9m", "9m", "9m",
        ]);
        let fans = collect_special(&hand, &SpecialShape::NineGates);
        assert_eq!(fans, vec![(FanName::NineGates, 10)]);
    }

    #[test]
    fn limit_overlap_takes_the_highest() {
        // Four wind pungs + a pair: great winds (13, limit) AND all
        // honors (10, limit) match — the limit formula reports the
        // highest only (13, not 13 + 10), and all pungs (3) is
        // excluded with the rest.
        let hand = completed(&[
            "E", "E", "E", "S", "S", "S", "W", "W", "W", "N", "N", "N", "Red", "Red",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(fans, vec![(FanName::GreatWinds, 13)]);
    }

    #[test]
    fn four_kongs_limit_scores_thirteen_via_special_shape() {
        // Four kong melds (mixed face-up/concealed) + a pair, scored
        // on the special shape: four kongs (13, limit) subsumes all
        // pungs (3) and mixed one suit (3, winds + characters).
        let completed = CompletedHand::new(
            hand_from(&["1m", "1m"]),
            vec![
                kong(red(), false, Some(Seat::North)),
                kong(green(), false, Some(Seat::East)),
                kong(white(), false, Some(Seat::South)),
                kong(TileKind::Honor(Honor::East), true, None),
            ],
        )
        .expect("2 concealed tiles with four kong melds");
        let fans = collect_special(&completed, &SpecialShape::FourKongs);
        assert_eq!(fans, vec![(FanName::FourKongs, 13)]);
    }

    #[test]
    fn four_kongs_limit_scores_thirteen_via_standard_shape() {
        // The same hand scored on its standard decomposition (four
        // kong sets + pair): the dual representation must not change
        // the collected faan.
        let completed = CompletedHand::new(
            hand_from(&["1m", "1m"]),
            vec![
                kong(red(), false, Some(Seat::North)),
                kong(green(), false, Some(Seat::East)),
                kong(white(), false, Some(Seat::South)),
                kong(TileKind::Honor(Honor::East), true, None),
            ],
        )
        .expect("2 concealed tiles with four kong melds");
        let fans = collect_standard(&completed);
        assert_eq!(fans, vec![(FanName::FourKongs, 13)]);
    }

    #[test]
    fn thirteen_orphans_limit_scores_thirteen() {
        // Thirteen orphans (13, limit) subsumes mixed orphans (1, which
        // the tiles satisfy) — the limit fan alone.
        let hand = completed(&[
            "1m", "1m", "9m", "1s", "9s", "1d", "9d", "E", "S", "W", "N", "Red", "Green", "White",
        ]);
        let fans = collect_special(&hand, &SpecialShape::ThirteenOrphans);
        assert_eq!(fans, vec![(FanName::ThirteenOrphans, 13)]);
    }

    // --- collection behavior ------------------------------------------

    #[test]
    fn non_limit_fans_stack_additively_in_table_order() {
        // All pungs of characters + an honor pair: all pungs (3) and
        // mixed one suit (3) both score, in table order. One claimed
        // pung keeps four concealed pungs out. The pungs (1/4/7 of a
        // suit) admit no chow reading, so the decomposition is the
        // all-pungs one (FR-V6 scores every candidate; the helper
        // takes the first).
        let completed = CompletedHand::new(
            hand_from(&["1m", "1m", "1m", "7m", "7m", "7m", "E", "E", "E", "S", "S"]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Characters, 4),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let fans = collect_standard(&completed);
        assert_eq!(
            fans,
            vec![(FanName::AllPungs, 3), (FanName::MixedOneSuit, 3),]
        );
    }

    #[test]
    fn a_plain_hand_scores_nothing() {
        // Three chows + an honor pung + a pair: no hand-shape fan
        // (a chicken hand, 0 faan).
        let hand = completed(&[
            "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "E", "E", "E", "2d", "2d",
        ]);
        let fans = collect_standard(&hand);
        assert!(fans.is_empty(), "expected no fan, got {fans:?}");
    }
}
