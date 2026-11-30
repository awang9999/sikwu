//! The fan table, fan collection, and faan totals (FR-S1, FR-S2,
//! FR-S3, FR-V2).
//!
//! This is the data-driven fan table of `docs/architecture.md` §9:
//! every fan is a [`FanDef`] — name, value, category, exclusion list,
//! and a pure predicate over the win context ([`FaanContext`]) —
//! [`collect_fans`] evaluates the table, applies the FR-S2 exclusions
//! and the limit-hand formula; [`total_fan`] sums the result and
//! clamps it to the fan cap (FR-S3); [`meets_minimum`] applies the
//! minimum-fan rule (FR-V2).
//!
//! **Pass scope (Epic 2, pass C).** [`FAN_TABLE`] is complete: the
//! hand-shape entries (pass B), the wind/dragon and flower entries
//! (T2.2.2), and the win-condition entries (T2.2.3), including the
//! heavenly/earthly limit entries. The payout layer (spicy tables,
//! points, transfers) and the penalties land in T2.3.x.
//!
//! **Limit-hand scoring (FR-S2).** A limit hand is scored on
//! **Hand + WinCondition only**: [`collect_fans`] returns the highest
//! limit fan plus the matched **non-limit** win-condition entries. A
//! second limit fan (a 13-fan hand shape under a heavenly win, or
//! heavenly under a 13-fan hand shape) is part of the limit's
//! contribution, not an extra entry — it is never listed twice.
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
//! **Recorded decisions (pass C, for domain review):**
//!
//! - *Double wind* (a wind that is both seat and prevailing wind)
//!   scores 2 as **two** 1-fan entries ([`FanName::SeatWind`] +
//!   [`FanName::PrevailingWind`]); there is deliberately no 2-fan
//!   entry (tasks.md assumption A8, T2.2.2).
//! - *正花 / own-wind flower* is the **plant** flower whose number
//!   matches the seat wind ([`FanName::OwnWindFlower`]); *own-wind
//!   season* is the **season** whose number matches the seat wind
//!   ([`FanName::OwnWindSeason`]). Both use the §9.2 numbering —
//!   seasons spring/summer/autumn/winter = 1/2/3/4, plants
//!   plum/orchid/chrysanthemum/bamboo = 1/2/3/4, seat winds
//!   East/South/West/North = 1/2/3/4 — and each is excluded by its
//!   all-four variant ([`FanName::AllFourFlowers`],
//!   [`FanName::AllFourSeasons`]) per FR-S1.
//! - *門前清 (concealed hand)* is not awarded for inherently
//!   concealed shapes (FR-S1: seven pairs, thirteen orphans, nine
//!   gates, four kongs / four concealed pungs). The predicate
//!   determines that from the context's best shape (the four special
//!   shapes) and concealed state (all four sets concealed pungs/kongs
//!   — the four-concealed-pungs limit shape, seen through either
//!   representation); a standard hand otherwise needs no exposed
//!   melds (a concealed kong keeps the hand concealed) and no
//!   concealed kong having broken menzen under the house rule (the
//!   engine applies `Ruleset::concealed_kong_breaks_concealed_hand`
//!   to [`FaanContext::concealed_kong_broke_menzen`; the fan table
//!   sees no `Ruleset`).
//! - *Win on kong* also fires on a flower-replacement draw (the
//!   reference table counts it as a kong replacement —
//!   [`WinFlags::on_flower_replacement`]). *Win by double-kong* (8)
//!   **replaces** the win-on-kong fan rather than stacking with it
//!   (T4.2.1 acceptance: double kong = 8 + 1 self-draw = 9, not
//!   8 + 1 + 1).
//! - [`total_fan`] takes the cap as a parameter (the fan table is
//!   pure scoring data; the caller passes `ruleset.fan_cap`).
//!   [`meets_minimum`] compares the **post-cap** total against
//!   `min_fan`, following the §9 pipeline order (clamp, then
//!   minimum check); under `Ruleset::validate` rule 1
//!   (`min_fan <= fan_cap`) the pre-/post-cap readings are
//!   equivalent.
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
use crate::rules::Ruleset;
use crate::tile::{Flower, Honor, NON_FLOWER_KINDS, TileKind, kind_at, kind_index};

use super::CompletedHand;
use super::decompose::{
    Decomposition, SetShape, SpecialShape, decompose_special, decompose_standard,
};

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
    /// before any discard (13 faan, a limit entry in [`FAN_TABLE`]).
    pub heavenly: bool,
    /// Earthly hand (地糊): a non-dealer won on the dealer's first
    /// discard (13 faan, a limit entry in [`FAN_TABLE`]).
    pub earthly: bool,
    /// The win was by robbing a kong (the [`FanName::RobTheKong`]
    /// fan). Mirrors [`WinSource::Ron::via_rob_kong`] from the
    /// win-condition side.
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
    /// (門前清) hand. The engine (E4) sets it from the facts of the
    /// hand together with
    /// `Ruleset::concealed_kong_breaks_concealed_hand`; the
    /// [`FanName::ConcealedHand`] predicate consumes it directly (the
    /// fan table sees no `Ruleset`).
    pub concealed_kong_broke_menzen: bool,
}

/// A fan, identified by a stable name for fixtures.
///
/// The variants follow [`FAN_TABLE`]'s order: the hand-shape fans
/// (pass B), the wind/dragon fans (T2.2.2), the flower fans
/// (T2.2.2), and the win-condition fans (T2.2.3). The
/// [`fmt::Display`] strings are the canonical fixture names —
/// snake_case, stable from here on (Conventions, `docs/tasks.md`).
///
/// Wire format (NFR-4, T6.1.1): the snake_case variant name — the
/// same string as the [`fmt::Display`] fixture name (`"all_chows"`,
/// `"great_dragons"`, …), so the fan list in a serialized
/// [`FaanTotal`] (or the `items` of a [`crate::phase::Winner`])
/// matches the `testdata/` fixture names exactly. Stable from T6.1.1
/// onward (a change is a breaking format change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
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
    /// 門風 — a pung or kong of the winner's seat wind (1 faan). A
    /// wind that is also the prevailing wind scores this and
    /// [`FanName::PrevailingWind`] — two 1-fan entries, not one
    /// 2-fan entry (T2.2.2, assumption A8).
    SeatWind,
    /// 圈風 — a pung or kong of the prevailing (round) wind (1
    /// faan). See [`FanName::SeatWind`] for the double-wind case.
    PrevailingWind,
    /// A pung or kong of the Red dragon (1 faan). Subsumed by
    /// [`FanName::SmallDragons`] and [`FanName::GreatDragons`].
    RedDragon,
    /// A pung or kong of the Green dragon (1 faan). Subsumed by
    /// [`FanName::SmallDragons`] and [`FanName::GreatDragons`].
    GreenDragon,
    /// A pung or kong of the White dragon (1 faan). Subsumed by
    /// [`FanName::SmallDragons`] and [`FanName::GreatDragons`].
    WhiteDragon,
    /// 無花 — the winner exposed no flowers at all (1 faan).
    NoFlowers,
    /// 正花 — the winner exposed a plant flower (plum/orchid/
    /// chrysanthemum/bamboo) whose number matches the seat wind
    /// (1 faan). Numbering per architecture §9.2: plum=1, orchid=2,
    /// chrysanthemum=3, bamboo=4; East=1, South=2, West=3, North=4.
    OwnWindFlower,
    /// 正季 — the winner exposed a season (spring/summer/autumn/
    /// winter) whose number matches the seat wind (1 faan). Numbering
    /// per architecture §9.2: spring=1, summer=2, autumn=3, winter=4;
    /// East=1, South=2, West=3, North=4.
    OwnWindSeason,
    /// 四花 — the winner exposed all four plant flowers (2 faan).
    /// Subsumes [`FanName::OwnWindFlower`] (FR-S1: not stacked with
    /// the own-wind variants).
    AllFourFlowers,
    /// 四季 — the winner exposed all four seasons (2 faan). Subsumes
    /// [`FanName::OwnWindSeason`] (FR-S1: not stacked with the
    /// own-wind variants).
    AllFourSeasons,
    /// 自摸 — the winning tile was drawn by the winner (1 faan).
    SelfPick,
    /// 門前清 — the hand won fully concealed (1 faan). Not awarded
    /// for inherently concealed shapes (seven pairs, thirteen
    /// orphans, nine gates, four kongs / four concealed pungs —
    /// FR-S1).
    ConcealedHand,
    /// 搶槓 — the win was by robbing a kong (1 faan).
    RobTheKong,
    /// 尾糊 — the winning tile was the last tile of the hand (the
    /// last live-wall draw or the final discard) (1 faan).
    LastCatch,
    /// 槓上糊 — the winning tile was a kong-replacement draw (a
    /// flower replacement counts too, per the reference table) (1
    /// faan). Implies self-draw: both entries score.
    WinOnKong,
    /// 重槓 — the winning tile was a kong-replacement draw of a kong
    /// (a double kong) (8 faan). Implies self-draw; replaces the
    /// win-on-kong fan (no stacking).
    KongOnKong,
    /// 天糊 — the dealer won on the initial deal (13 faan, limit).
    Heavenly,
    /// 地糊 — a non-dealer won on the dealer's first discard (13
    /// faan, limit).
    Earthly,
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
            Self::SeatWind => "seat_wind",
            Self::PrevailingWind => "prevailing_wind",
            Self::RedDragon => "red_dragon",
            Self::GreenDragon => "green_dragon",
            Self::WhiteDragon => "white_dragon",
            Self::NoFlowers => "no_flowers",
            Self::OwnWindFlower => "own_wind_flower",
            Self::OwnWindSeason => "own_wind_season",
            Self::AllFourFlowers => "all_four_flowers",
            Self::AllFourSeasons => "all_four_seasons",
            Self::SelfPick => "self_pick",
            Self::ConcealedHand => "concealed_hand",
            Self::RobTheKong => "rob_the_kong",
            Self::LastCatch => "last_catch",
            Self::WinOnKong => "win_on_kong",
            Self::KongOnKong => "kong_on_kong",
            Self::Heavenly => "heavenly",
            Self::Earthly => "earthly",
        })
    }
}

/// The four fan categories (FR-S1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FanCategory {
    /// Hand-shape fans: the shape of the completed hand.
    Hand,
    /// Wind and dragon fans (a pung/kong of the seat or prevailing
    /// wind; a pung/kong of a dragon).
    WindDragon,
    /// Flower fans (no flowers, own-wind flower/season, all four
    /// flowers/seasons).
    Flower,
    /// Win-condition fans (self-draw, concealed hand, kong and
    /// last-tile conditions, heavenly/earthly).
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
    /// if its own predicate matched. (Full flush subsumes mixed one
    /// suit; small/great dragons subsume the three dragon-pung fans;
    /// all four flowers/seasons subsume the own-wind variants — see
    /// [`FAN_TABLE`].)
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
/// a kong four). Shared by the fan predicates and the liability
/// checks so both fire on exactly the same hand shape.
pub(crate) fn hand_tile_counts(hand: &CompletedHand) -> [u8; NON_FLOWER_KINDS] {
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

// ---------------------------------------------------------------------
// The wind/dragon predicates (FR-S1)
// ---------------------------------------------------------------------

/// Whether the set structure contains a pung or kong of the honor
/// (a pair of it does not count).
fn has_honor_set(views: &[SetView; 4], honor: Honor) -> bool {
    views.iter().any(|view| match view.shape {
        SetShape::Pung(tile) | SetShape::Kong(tile) => {
            matches!(tile, TileKind::Honor(h) if h == honor)
        }
        SetShape::Chow(_) => false,
    })
}

/// 門風 (seat wind, 1 faan): a pung or kong of the winner's seat
/// wind. A wind that is also the prevailing wind scores this and
/// [`FanName::PrevailingWind`] — two 1-fan entries, never a 2-fan
/// entry (T2.2.2, assumption A8).
fn pred_seat_wind(ctx: &FaanContext) -> bool {
    set_views(ctx).is_some_and(|views| has_honor_set(&views, ctx.seat_wind))
}

/// 圈風 (prevailing wind, 1 faan): a pung or kong of the prevailing
/// (round) wind.
fn pred_prevailing_wind(ctx: &FaanContext) -> bool {
    set_views(ctx).is_some_and(|views| has_honor_set(&views, ctx.round_wind))
}

/// A pung or kong of the Red dragon (1 faan). Subsumed by small and
/// great dragons (their `excludes` lists drop it).
fn pred_red_dragon(ctx: &FaanContext) -> bool {
    set_views(ctx).is_some_and(|views| has_honor_set(&views, Honor::Red))
}

/// A pung or kong of the Green dragon (1 faan). Subsumed by small
/// and great dragons.
fn pred_green_dragon(ctx: &FaanContext) -> bool {
    set_views(ctx).is_some_and(|views| has_honor_set(&views, Honor::Green))
}

/// A pung or kong of the White dragon (1 faan). Subsumed by small
/// and great dragons.
fn pred_white_dragon(ctx: &FaanContext) -> bool {
    set_views(ctx).is_some_and(|views| has_honor_set(&views, Honor::White))
}

// ---------------------------------------------------------------------
// The flower predicates (FR-S1, architecture §9.2)
// ---------------------------------------------------------------------

/// The 1–4 number of a seat wind (East=1, South=2, West=3, North=4,
/// architecture §9.2); 0 for a dragon.
fn wind_number(wind: Honor) -> u8 {
    match wind {
        Honor::East => 1,
        Honor::South => 2,
        Honor::West => 3,
        Honor::North => 4,
        _ => 0,
    }
}

/// The 1–4 number of a flower (architecture §9.2): for seasons
/// spring/summer/autumn/winter are 1/2/3/4; for the plant flowers
/// plum/orchid/chrysanthemum/bamboo are 1/2/3/4.
fn flower_number(flower: Flower) -> u8 {
    match flower {
        Flower::Spring | Flower::Plum => 1,
        Flower::Summer | Flower::Orchid => 2,
        Flower::Autumn | Flower::Chrysanthemum => 3,
        Flower::Winter | Flower::Bamboo => 4,
    }
}

/// Whether the flower is a season (spring/summer/autumn/winter) as
/// opposed to a plant flower (plum/orchid/chrysanthemum/bamboo).
fn is_season(flower: Flower) -> bool {
    matches!(
        flower,
        Flower::Spring | Flower::Summer | Flower::Autumn | Flower::Winter
    )
}

/// 無花 (no flowers, 1 faan): the winner's flower rack is empty.
fn pred_no_flowers(ctx: &FaanContext) -> bool {
    ctx.flowers.is_empty()
}

/// 正花 (own-wind flower, 1 faan): the winner exposed a **plant**
/// flower whose number matches the seat wind's number (East=1 →
/// plum, South=2 → orchid, West=3 → chrysanthemum, North=4 →
/// bamboo). Each plant flower exists once, so at most one matches.
fn pred_own_wind_flower(ctx: &FaanContext) -> bool {
    ctx.flowers
        .iter()
        .any(|flower| !is_season(*flower) && flower_number(*flower) == wind_number(ctx.seat_wind))
}

/// 正季 (own-wind season, 1 faan): the winner exposed a **season**
/// whose number matches the seat wind's number (East=1 → spring,
/// South=2 → summer, West=3 → autumn, North=4 → winter).
fn pred_own_wind_season(ctx: &FaanContext) -> bool {
    ctx.flowers
        .iter()
        .any(|flower| is_season(*flower) && flower_number(*flower) == wind_number(ctx.seat_wind))
}

/// 四花 (all four flowers, 2 faan): the winner exposed all four
/// plant flowers. Subsumes [`FanName::OwnWindFlower`] (FR-S1: not
/// stacked with the own-wind variants).
fn pred_all_four_flowers(ctx: &FaanContext) -> bool {
    [
        Flower::Plum,
        Flower::Orchid,
        Flower::Chrysanthemum,
        Flower::Bamboo,
    ]
    .iter()
    .all(|flower| ctx.flowers.contains(flower))
}

/// 四季 (all four seasons, 2 faan): the winner exposed all four
/// seasons. Subsumes [`FanName::OwnWindSeason`] (FR-S1).
fn pred_all_four_seasons(ctx: &FaanContext) -> bool {
    [
        Flower::Spring,
        Flower::Summer,
        Flower::Autumn,
        Flower::Winter,
    ]
    .iter()
    .all(|flower| ctx.flowers.contains(flower))
}

// ---------------------------------------------------------------------
// The win-condition predicates (FR-S1)
// ---------------------------------------------------------------------

/// 自摸 (self-draw, 1 faan): the winning tile was drawn by the
/// winner.
fn pred_self_pick(ctx: &FaanContext) -> bool {
    matches!(ctx.source, WinSource::Tsumo)
}

/// 門前清 (concealed hand, 1 faan): the hand won fully concealed —
/// no exposed set (a claimed pung or a face-up kong exposes it; a
/// concealed kong does not) — and no concealed kong broke menzen
/// under the house rule (the engine applies
/// `Ruleset::concealed_kong_breaks_concealed_hand` to
/// [`FaanContext::concealed_kong_broke_menzen`; the fan table sees
/// no `Ruleset`).
///
/// Not awarded for inherently concealed shapes (FR-S1): the four
/// special shapes (seven pairs, thirteen orphans, nine gates, four
/// kongs — concealed by definition) and the four-concealed-pungs
/// limit shape (all four sets concealed pungs/kongs — recognized
/// through either representation, so the caller's [`BestShape`]
/// choice cannot flip the result).
fn pred_concealed_hand(ctx: &FaanContext) -> bool {
    if matches!(
        ctx.best,
        BestShape::Special(
            SpecialShape::SevenPairs
                | SpecialShape::ThirteenOrphans
                | SpecialShape::NineGates
                | SpecialShape::FourKongs
        )
    ) {
        return false;
    }
    if pred_four_concealed_pungs(ctx) {
        return false;
    }
    ctx.hand
        .melds
        .iter()
        .all(|meld| matches!(meld.kind, MeldKind::Kong { concealed: true }))
        && !ctx.concealed_kong_broke_menzen
}

/// 搶槓 (rob the kong, 1 faan): the win was by robbing a kong.
fn pred_rob_the_kong(ctx: &FaanContext) -> bool {
    ctx.flags.robbed_kong
}

/// 尾糊 (last catch, 1 faan): the winning tile was the last tile of
/// the hand (the last live-wall draw or the final discard).
fn pred_last_catch(ctx: &FaanContext) -> bool {
    ctx.flags.last_tile
}

/// 槓上糊 (win on kong, 1 faan): the winning tile was a
/// kong-replacement draw — per the reference table a
/// flower-replacement draw counts too — and the win was not by a
/// double kong (the double-kong fan replaces this one, no stacking).
/// Implies self-draw: both entries score.
fn pred_win_on_kong(ctx: &FaanContext) -> bool {
    (ctx.flags.on_kong_replacement || ctx.flags.on_flower_replacement)
        && !ctx.flags.on_kong_replacement_of_kong
}

/// 重槓 (win by double-kong, 8 faan): the winning tile was a
/// kong-replacement draw of a kong. Implies self-draw (both entries
/// score); replaces the win-on-kong fan (no stacking).
fn pred_kong_on_kong(ctx: &FaanContext) -> bool {
    ctx.flags.on_kong_replacement_of_kong
}

/// 天糊 (heavenly hand, 13 faan, limit): the dealer won on the
/// initial deal, before any discard.
fn pred_heavenly(ctx: &FaanContext) -> bool {
    ctx.flags.heavenly
}

/// 地糊 (earthly hand, 13 faan, limit): a non-dealer won on the
/// dealer's first discard.
fn pred_earthly(ctx: &FaanContext) -> bool {
    ctx.flags.earthly
}

/// The fan table (FR-S1, FR-S2) — complete as of pass C.
///
/// The order is the reference table's: the hand-shape entries (the
/// non-limit shapes first, then the limit hands), then the
/// wind/dragon, flower, and win-condition entries (heavenly/earthly
/// last, as limit entries); [`collect_fans`] reports fans in this
/// order.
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
        excludes: &[
            FanName::RedDragon,
            FanName::GreenDragon,
            FanName::WhiteDragon,
        ],
        pred: pred_small_dragons,
    },
    FanDef {
        name: FanName::GreatDragons,
        value: 8,
        category: FanCategory::Hand,
        limit: false,
        excludes: &[
            FanName::RedDragon,
            FanName::GreenDragon,
            FanName::WhiteDragon,
        ],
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
    FanDef {
        name: FanName::SeatWind,
        value: 1,
        category: FanCategory::WindDragon,
        limit: false,
        excludes: &[],
        pred: pred_seat_wind,
    },
    FanDef {
        name: FanName::PrevailingWind,
        value: 1,
        category: FanCategory::WindDragon,
        limit: false,
        excludes: &[],
        pred: pred_prevailing_wind,
    },
    FanDef {
        name: FanName::RedDragon,
        value: 1,
        category: FanCategory::WindDragon,
        limit: false,
        excludes: &[],
        pred: pred_red_dragon,
    },
    FanDef {
        name: FanName::GreenDragon,
        value: 1,
        category: FanCategory::WindDragon,
        limit: false,
        excludes: &[],
        pred: pred_green_dragon,
    },
    FanDef {
        name: FanName::WhiteDragon,
        value: 1,
        category: FanCategory::WindDragon,
        limit: false,
        excludes: &[],
        pred: pred_white_dragon,
    },
    FanDef {
        name: FanName::NoFlowers,
        value: 1,
        category: FanCategory::Flower,
        limit: false,
        excludes: &[],
        pred: pred_no_flowers,
    },
    FanDef {
        name: FanName::OwnWindFlower,
        value: 1,
        category: FanCategory::Flower,
        limit: false,
        excludes: &[],
        pred: pred_own_wind_flower,
    },
    FanDef {
        name: FanName::OwnWindSeason,
        value: 1,
        category: FanCategory::Flower,
        limit: false,
        excludes: &[],
        pred: pred_own_wind_season,
    },
    FanDef {
        name: FanName::AllFourFlowers,
        value: 2,
        category: FanCategory::Flower,
        limit: false,
        excludes: &[FanName::OwnWindFlower],
        pred: pred_all_four_flowers,
    },
    FanDef {
        name: FanName::AllFourSeasons,
        value: 2,
        category: FanCategory::Flower,
        limit: false,
        excludes: &[FanName::OwnWindSeason],
        pred: pred_all_four_seasons,
    },
    FanDef {
        name: FanName::SelfPick,
        value: 1,
        category: FanCategory::WinCondition,
        limit: false,
        excludes: &[],
        pred: pred_self_pick,
    },
    FanDef {
        name: FanName::ConcealedHand,
        value: 1,
        category: FanCategory::WinCondition,
        limit: false,
        excludes: &[],
        pred: pred_concealed_hand,
    },
    FanDef {
        name: FanName::RobTheKong,
        value: 1,
        category: FanCategory::WinCondition,
        limit: false,
        excludes: &[],
        pred: pred_rob_the_kong,
    },
    FanDef {
        name: FanName::LastCatch,
        value: 1,
        category: FanCategory::WinCondition,
        limit: false,
        excludes: &[],
        pred: pred_last_catch,
    },
    FanDef {
        name: FanName::WinOnKong,
        value: 1,
        category: FanCategory::WinCondition,
        limit: false,
        excludes: &[],
        pred: pred_win_on_kong,
    },
    FanDef {
        name: FanName::KongOnKong,
        value: 8,
        category: FanCategory::WinCondition,
        limit: false,
        excludes: &[],
        pred: pred_kong_on_kong,
    },
    FanDef {
        name: FanName::Heavenly,
        value: 13,
        category: FanCategory::WinCondition,
        limit: true,
        excludes: &[],
        pred: pred_heavenly,
    },
    FanDef {
        name: FanName::Earthly,
        value: 13,
        category: FanCategory::WinCondition,
        limit: true,
        excludes: &[],
        pred: pred_earthly,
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
///   hand is scored on Hand + WinCondition only). Non-limit
///   win-condition fans still stack on the limit; a second *limit*
///   fan (a 13-fan hand shape under a heavenly win, or heavenly under
///   a 13-fan hand shape) is part of the limit's contribution and is
///   not listed again. When two limit fans tie on value, the first in
///   table order is reported.
/// - **No limit fan matched** — every matched fan (all categories)
///   scores additively, in table order.
///
/// The result is a `(name, value)` list; for a limit hand it is the
/// limit fan first, then the non-limit win-condition fans in table
/// order.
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
            // Non-limit win-condition fans stack on a limit hand
            // (FR-S2). A second limit fan — a 13-fan hand shape under
            // a heavenly win, or heavenly under a 13-fan hand shape —
            // is already covered by the highest-limit contribution
            // and is not listed again.
            out.extend(
                matched
                    .iter()
                    .filter(|def| def.category == FanCategory::WinCondition && !def.limit)
                    .map(|def| (def.name, def.value)),
            );
            out
        }
        None => matched.iter().map(|def| (def.name, def.value)).collect(),
    }
}

/// The result of [`total_fan`]: the fan breakdown and the total
/// before and after the fan cap (FR-S3).
///
/// Wire format (NFR-4, T6.1.1): the fields as-is (`items`, `raw`,
/// `total`, `capped`); each item is a two-element array
/// `[<fan name>, <faan>]` — stable from T6.1.1 onward.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FaanTotal {
    /// The fans that score (after the FR-S2 exclusions and the
    /// limit-hand formula), in table order.
    pub items: Vec<(FanName, u8)>,
    /// The sum of [`FaanTotal::items`] — the total before the cap.
    /// Bounded well below 255 on the current table: the limit-hand
    /// formula bounds the hand contribution at the highest limit
    /// value (13), and the other categories add at most 5
    /// (wind/dragon), 4 (flower), and 13 (win-condition) each — even
    /// summed independently that is 35, so the `u8` sum cannot
    /// overflow.
    pub raw: u8,
    /// The total after the cap: `min(raw, fan_cap)` (FR-S3).
    pub total: u8,
    /// Whether the cap clamped the total (`raw > fan_cap`).
    pub capped: bool,
}

/// Score the context to a total: collect the fans, sum them, and
/// clamp the sum to the fan cap (FR-S3).
///
/// The cap is a parameter rather than a `Ruleset`: the fan table is
/// pure scoring data and the caller passes `ruleset.fan_cap`.
pub fn total_fan(ctx: &FaanContext, fan_cap: u8) -> FaanTotal {
    let items = collect_fans(ctx);
    let raw: u8 = items.iter().map(|&(_, value)| value).sum();
    FaanTotal {
        items,
        raw,
        total: raw.min(fan_cap),
        capped: raw > fan_cap,
    }
}

/// Whether the context's total meets the ruleset's minimum faan
/// (FR-V2, FR-S3).
///
/// **Spec reading (documented):** the §9 pipeline clamps first ("total
/// = min(total, fan_cap); a win below `min_fan` is rejected"), so the
/// comparison is against the **post-cap** total. Under
/// `Ruleset::validate` rule 1 (`min_fan <= fan_cap`) the two readings
/// (pre-cap vs post-cap) agree on every input: a pre-cap total above
/// the cap clamps to `fan_cap >= min_fan`, so it passes either way.
pub fn meets_minimum(ctx: &FaanContext, rules: &Ruleset) -> bool {
    total_fan(ctx, rules.fan_cap).total >= rules.min_fan
}

/// The best-scoring winning shape of a completed hand, by value
/// (FR-V6).
///
/// The owned counterpart of [`BestShape`]: shape selection evaluates
/// candidates it owns (the decompositions and special shapes are
/// produced here), so the winner is returned by value.
/// [`BestShapeChoice::as_borrowed`] projects it onto the borrowed
/// [`BestShape`] a [`FaanContext`] is scored on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BestShapeChoice {
    /// The best-scoring standard 4-sets + pair decomposition.
    Standard(Decomposition),
    /// The best-scoring special shape.
    Special(SpecialShape),
}

impl BestShapeChoice {
    /// Project onto the borrowed [`BestShape`] a [`FaanContext`] holds.
    pub fn as_borrowed(&self) -> BestShape<'_> {
        match self {
            Self::Standard(decomposition) => BestShape::Standard(decomposition),
            Self::Special(shape) => BestShape::Special(shape),
        }
    }
}

/// The best-scoring winning shape of a completed hand (FR-V6), or
/// `None` when the hand admits no winning shape at all (a non-win —
/// the engine's false-win path, FR-N1).
///
/// Every candidate — the standard decompositions in search order, then
/// the special shapes in their table order — is scored with
/// [`collect_fans`] against the same non-shape context (winds,
/// flowers, source, flags, menzen), and the candidate with the
/// highest raw total wins. Raw totals order the candidates identically
/// to post-cap ones: the cap is a clamp (`total = min(raw, fan_cap)`,
/// [`total_fan`]), clamps are order-preserving, and the cap is a
/// ruleset value that cannot distinguish two shapes of one hand — so
/// the selection is ruleset-independent and needs no `Ruleset`
/// argument. (The caller clamps its own winner's total with
/// [`total_fan`] as the §9 pipeline prescribes.) Ties keep the
/// first-listed candidate: the module docs guarantee the set-based
/// predicates see dual-representation hands (four kongs through
/// either representation) through both forms, so a tie between the
/// forms of one hand cannot change the collected faan.
///
/// Shared by the engine (the tsumo path; the ron path in Epic 4) and
/// the scoring-fixture mirror test — the single FR-V6 selection.
pub fn best_scoring_shape(
    hand: &CompletedHand,
    seat_wind: Honor,
    round_wind: Honor,
    flowers: &[Flower],
    source: WinSource,
    flags: WinFlags,
    concealed_kong_broke_menzen: bool,
) -> Option<BestShapeChoice> {
    let mut best: Option<(u8, BestShapeChoice)> = None;
    let score = |shape: BestShape| -> u8 {
        let ctx = FaanContext {
            hand,
            best: shape,
            seat_wind,
            round_wind,
            flowers,
            source,
            flags,
            concealed_kong_broke_menzen,
        };
        collect_fans(&ctx).iter().map(|&(_, value)| value).sum()
    };
    for decomposition in decompose_standard(hand) {
        let total = score(BestShape::Standard(&decomposition));
        if best.as_ref().is_none_or(|(current, _)| total > *current) {
            best = Some((total, BestShapeChoice::Standard(decomposition.clone())));
        }
    }
    for shape in decompose_special(hand) {
        let total = score(BestShape::Special(&shape));
        if best.as_ref().is_none_or(|(current, _)| total > *current) {
            best = Some((total, BestShapeChoice::Special(shape)));
        }
    }
    best.map(|(_, choice)| choice)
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

    /// Collect the fans for a context with explicit winds, flowers,
    /// source, and flags (the menzen flag is false).
    fn collect_with<'a>(
        hand: &'a CompletedHand,
        best: BestShape<'a>,
        seat_wind: Honor,
        round_wind: Honor,
        flowers: &'a [Flower],
        source: WinSource,
        flags: WinFlags,
    ) -> Vec<(FanName, u8)> {
        collect_fans(&FaanContext {
            hand,
            best,
            seat_wind,
            round_wind,
            flowers,
            source,
            flags,
            concealed_kong_broke_menzen: false,
        })
    }

    /// Collect the fans for `hand` scored on `best`, with neutral
    /// winds (East seat / East round), no flowers, tsumo, and no flags.
    fn collect_fans_for<'a>(hand: &'a CompletedHand, best: BestShape<'a>) -> Vec<(FanName, u8)> {
        collect_with(
            hand,
            best,
            Honor::East,
            Honor::East,
            &[],
            WinSource::Tsumo,
            WinFlags::default(),
        )
    }

    /// Collect the fans for a standard-decomposable hand scored on its
    /// first decomposition, with explicit winds, flowers, source, and
    /// flags (the menzen flag is false).
    fn collect_standard_with<'a>(
        hand: &'a CompletedHand,
        seat_wind: Honor,
        round_wind: Honor,
        flowers: &'a [Flower],
        source: WinSource,
        flags: WinFlags,
    ) -> Vec<(FanName, u8)> {
        let decompositions = decompose_standard(hand);
        assert!(
            !decompositions.is_empty(),
            "hand must standard-decompose: {hand:?}"
        );
        collect_with(
            hand,
            BestShape::Standard(&decompositions[0]),
            seat_wind,
            round_wind,
            flowers,
            source,
            flags,
        )
    }

    /// A plain all-chows hand with no wind pungs (the neutral
    /// background for the flower and win-condition tests: only
    /// [`FanName::AllChows`] scores from the hand shape).
    fn all_chows_hand() -> CompletedHand {
        completed(&[
            "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "1s", "2s", "3s", "4d", "4d",
        ])
    }

    /// A standard hand of three chows, a pung of `tile`, and a 2d
    /// pair (the neutral background for the wind/dragon tests: no
    /// hand-shape fan, no other pungs).
    fn pung_hand(tile: TileKind) -> CompletedHand {
        let mut hand = Hand::new();
        for name in [
            "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
        ] {
            let kind: TileKind = name.parse().expect("valid tile name");
            hand.add(kind).expect("the hand accepts the tile");
        }
        for _ in 0..3 {
            hand.add(tile).expect("the hand accepts the tile");
        }
        CompletedHand::new(hand, Vec::new()).expect("14 concealed tiles, no melds")
    }

    /// A ruleset at the defaults with a chosen `min_fan`.
    fn rules_with_min_fan(min_fan: u8) -> Ruleset {
        Ruleset {
            min_fan,
            ..Default::default()
        }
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
        let expected: &[(FanName, u8, bool, FanCategory)] = &[
            (FanName::AllChows, 1, false, FanCategory::Hand),
            (FanName::AllPungs, 3, false, FanCategory::Hand),
            (FanName::MixedOneSuit, 3, false, FanCategory::Hand),
            (FanName::FullFlush, 7, false, FanCategory::Hand),
            (FanName::MixedOrphans, 1, false, FanCategory::Hand),
            (FanName::SmallDragons, 5, false, FanCategory::Hand),
            (FanName::GreatDragons, 8, false, FanCategory::Hand),
            (FanName::SmallWinds, 6, false, FanCategory::Hand),
            (FanName::SevenPairs, 4, false, FanCategory::Hand),
            (FanName::AllHonors, 10, true, FanCategory::Hand),
            (FanName::FourConcealedPungs, 10, true, FanCategory::Hand),
            (FanName::AllOrphans, 10, true, FanCategory::Hand),
            (FanName::NineGates, 10, true, FanCategory::Hand),
            (FanName::GreatWinds, 13, true, FanCategory::Hand),
            (FanName::FourKongs, 13, true, FanCategory::Hand),
            (FanName::ThirteenOrphans, 13, true, FanCategory::Hand),
            (FanName::SeatWind, 1, false, FanCategory::WindDragon),
            (FanName::PrevailingWind, 1, false, FanCategory::WindDragon),
            (FanName::RedDragon, 1, false, FanCategory::WindDragon),
            (FanName::GreenDragon, 1, false, FanCategory::WindDragon),
            (FanName::WhiteDragon, 1, false, FanCategory::WindDragon),
            (FanName::NoFlowers, 1, false, FanCategory::Flower),
            (FanName::OwnWindFlower, 1, false, FanCategory::Flower),
            (FanName::OwnWindSeason, 1, false, FanCategory::Flower),
            (FanName::AllFourFlowers, 2, false, FanCategory::Flower),
            (FanName::AllFourSeasons, 2, false, FanCategory::Flower),
            (FanName::SelfPick, 1, false, FanCategory::WinCondition),
            (FanName::ConcealedHand, 1, false, FanCategory::WinCondition),
            (FanName::RobTheKong, 1, false, FanCategory::WinCondition),
            (FanName::LastCatch, 1, false, FanCategory::WinCondition),
            (FanName::WinOnKong, 1, false, FanCategory::WinCondition),
            (FanName::KongOnKong, 8, false, FanCategory::WinCondition),
            (FanName::Heavenly, 13, true, FanCategory::WinCondition),
            (FanName::Earthly, 13, true, FanCategory::WinCondition),
        ];
        assert_eq!(FAN_TABLE.len(), expected.len());
        for (def, &(name, value, limit, category)) in FAN_TABLE.iter().zip(expected) {
            assert_eq!(def.name, name);
            assert_eq!(def.value, value);
            assert_eq!(def.limit, limit);
            assert_eq!(def.category, category);
        }
        // The FR-S2 subsumptions are recorded on the table.
        let by_name = |name: FanName| -> &'static FanDef {
            FAN_TABLE
                .iter()
                .find(|def| def.name == name)
                .expect("the fan is in the table")
        };
        assert_eq!(
            by_name(FanName::FullFlush).excludes,
            &[FanName::MixedOneSuit]
        );
        for dragons in [FanName::SmallDragons, FanName::GreatDragons] {
            assert_eq!(
                by_name(dragons).excludes,
                &[
                    FanName::RedDragon,
                    FanName::GreenDragon,
                    FanName::WhiteDragon
                ]
            );
        }
        assert_eq!(
            by_name(FanName::AllFourFlowers).excludes,
            &[FanName::OwnWindFlower]
        );
        assert_eq!(
            by_name(FanName::AllFourSeasons).excludes,
            &[FanName::OwnWindSeason]
        );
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
            (FanName::SeatWind, "seat_wind"),
            (FanName::PrevailingWind, "prevailing_wind"),
            (FanName::RedDragon, "red_dragon"),
            (FanName::GreenDragon, "green_dragon"),
            (FanName::WhiteDragon, "white_dragon"),
            (FanName::NoFlowers, "no_flowers"),
            (FanName::OwnWindFlower, "own_wind_flower"),
            (FanName::OwnWindSeason, "own_wind_season"),
            (FanName::AllFourFlowers, "all_four_flowers"),
            (FanName::AllFourSeasons, "all_four_seasons"),
            (FanName::SelfPick, "self_pick"),
            (FanName::ConcealedHand, "concealed_hand"),
            (FanName::RobTheKong, "rob_the_kong"),
            (FanName::LastCatch, "last_catch"),
            (FanName::WinOnKong, "win_on_kong"),
            (FanName::KongOnKong, "kong_on_kong"),
            (FanName::Heavenly, "heavenly"),
            (FanName::Earthly, "earthly"),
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
        assert_eq!(
            fans,
            vec![
                (FanName::AllChows, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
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
        assert_eq!(
            fans,
            vec![
                (FanName::AllPungs, 3),
                (FanName::SeatWind, 1),
                (FanName::PrevailingWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
            ]
        );
    }

    #[test]
    fn mixed_one_suit_scores_three() {
        let hand = completed(&[
            "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "E", "E", "E", "S", "S",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(
            fans,
            vec![
                (FanName::MixedOneSuit, 3),
                (FanName::SeatWind, 1),
                (FanName::PrevailingWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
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
        assert_eq!(
            fans,
            vec![
                (FanName::FullFlush, 7),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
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
            vec![
                (FanName::AllPungs, 3),
                (FanName::MixedOrphans, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
            ]
        );
    }

    #[test]
    fn small_dragons_scores_five_not_five_plus_the_dragon_pungs() {
        // Two dragon pungs + the pair of the third dragon + two chows:
        // exactly small dragons. The dragon-pung fans are subsumed via
        // `excludes` (FR-S2); the chows keep all pungs out.
        let hand = completed(&[
            "Red", "Red", "Red", "Green", "Green", "Green", "White", "White", "1m", "2m", "3m",
            "4d", "5d", "6d",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(
            fans,
            vec![
                (FanName::SmallDragons, 5),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn great_dragons_scores_eight_not_eight_plus_the_dragon_pungs() {
        // Three dragon pungs + a chow + a non-dragon pair: great
        // dragons only — small dragons does not match (it needs
        // exactly two dragon pungs with the pair of the third), and
        // the dragon-pung fans are subsumed via `excludes` (FR-S2).
        let hand = completed(&[
            "Red", "Red", "Red", "Green", "Green", "Green", "White", "White", "White", "1m", "2m",
            "3m", "4d", "4d",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(
            fans,
            vec![
                (FanName::GreatDragons, 8),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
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
            vec![
                (FanName::MixedOneSuit, 3),
                (FanName::SmallWinds, 6),
                (FanName::SeatWind, 1),
                (FanName::PrevailingWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn small_winds_requires_three_wind_pungs() {
        // Two wind pungs + a wind pair: no small winds (only the wind
        // pung fans score from the pungs — the south pung is neither
        // the seat nor the prevailing wind).
        let hand = completed(&[
            "E", "E", "E", "S", "S", "S", "1m", "2m", "3m", "4d", "5d", "6d", "N", "N",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(
            fans,
            vec![
                (FanName::SeatWind, 1),
                (FanName::PrevailingWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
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
        assert_eq!(
            fans,
            vec![
                (FanName::MixedOneSuit, 3),
                (FanName::SeatWind, 1),
                (FanName::PrevailingWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn seven_pairs_scores_four() {
        // Quad counts as two pairs (FR-S7); three suits, no honors.
        let hand = completed(&[
            "1m", "1m", "1m", "1m", "2s", "2s", "3s", "3s", "4d", "4d", "5d", "5d", "6m", "6m",
        ]);
        let fans = collect_special(&hand, &SpecialShape::SevenPairs);
        assert_eq!(
            fans,
            vec![
                (FanName::SevenPairs, 4),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
            ]
        );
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
        assert_eq!(
            fans,
            vec![(FanName::AllHonors, 10), (FanName::SelfPick, 1),]
        );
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
        assert_eq!(
            fans,
            vec![(FanName::FourConcealedPungs, 10), (FanName::SelfPick, 1),]
        );
    }

    #[test]
    fn a_face_up_kong_breaks_four_concealed_pungs() {
        // The same tiles, but the green kong is face-up (claimed):
        // one exposed set — all pungs and the two dragon-kong fans
        // score (a kong is a pung), four concealed pungs does not.
        let completed = CompletedHand::new(
            hand_from(&["1m", "1m", "1m", "9m", "9m", "9m", "4d", "4d"]),
            vec![
                kong(red(), true, None),
                kong(green(), false, Some(Seat::South)),
            ],
        )
        .expect("8 concealed tiles with two kong melds");
        let fans = collect_standard(&completed);
        assert_eq!(
            fans,
            vec![
                (FanName::AllPungs, 3),
                (FanName::RedDragon, 1),
                (FanName::GreenDragon, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
            ]
        );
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
        assert_eq!(
            fans,
            vec![(FanName::AllOrphans, 10), (FanName::SelfPick, 1),]
        );
    }

    #[test]
    fn nine_gates_limit_scores_ten_not_ten_plus_full_flush() {
        // Nine gates (10, limit) subsumes full flush (7) — the limit
        // formula returns the limit fan alone.
        let hand = completed(&[
            "1m", "1m", "1m", "2m", "3m", "4m", "5m", "5m", "6m", "7m", "8m", "9m", "9m", "9m",
        ]);
        let fans = collect_special(&hand, &SpecialShape::NineGates);
        assert_eq!(
            fans,
            vec![(FanName::NineGates, 10), (FanName::SelfPick, 1),]
        );
    }

    #[test]
    fn limit_overlap_takes_the_highest() {
        // Four wind pungs + a pair: great winds (13, limit) AND all
        // honors (10, limit) match — the limit formula reports the
        // highest only (13, not 13 + 10), and all pungs (3) and the
        // two wind pung fans (from the east pung) are excluded with
        // the rest.
        let hand = completed(&[
            "E", "E", "E", "S", "S", "S", "W", "W", "W", "N", "N", "N", "Red", "Red",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(
            fans,
            vec![(FanName::GreatWinds, 13), (FanName::SelfPick, 1),]
        );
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
        assert_eq!(
            fans,
            vec![(FanName::FourKongs, 13), (FanName::SelfPick, 1),]
        );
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
        assert_eq!(
            fans,
            vec![(FanName::FourKongs, 13), (FanName::SelfPick, 1),]
        );
    }

    #[test]
    fn thirteen_orphans_limit_scores_thirteen() {
        // Thirteen orphans (13, limit) subsumes mixed orphans (1, which
        // the tiles satisfy) — the limit fan alone.
        let hand = completed(&[
            "1m", "1m", "9m", "1s", "9s", "1d", "9d", "E", "S", "W", "N", "Red", "Green", "White",
        ]);
        let fans = collect_special(&hand, &SpecialShape::ThirteenOrphans);
        assert_eq!(
            fans,
            vec![(FanName::ThirteenOrphans, 13), (FanName::SelfPick, 1),]
        );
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
            vec![
                (FanName::AllPungs, 3),
                (FanName::MixedOneSuit, 3),
                (FanName::SeatWind, 1),
                (FanName::PrevailingWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
            ]
        );
    }

    #[test]
    fn a_plain_hand_scores_no_hand_shape_fan() {
        // Three chows + an honor pung + a pair: no hand-shape fan
        // (a chicken hand, 0 hand faan) — the background fans do
        // score: the east pung scores both wind fans, the rack is
        // flowerless, and the tsumo/concealed win-condition fans do.
        let hand = completed(&[
            "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "E", "E", "E", "2d", "2d",
        ]);
        let fans = collect_standard(&hand);
        assert_eq!(
            fans,
            vec![
                (FanName::SeatWind, 1),
                (FanName::PrevailingWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    // --- T2.2.2: wind/dragon fans -------------------------------------

    #[test]
    fn seat_wind_scores_one() {
        // A pung of the seat wind (East), the prevailing wind
        // elsewhere (South): the seat-wind fan alone.
        let hand = pung_hand(TileKind::Honor(Honor::East));
        let fans = collect_standard_with(
            &hand,
            Honor::East,
            Honor::South,
            &[],
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::SeatWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn prevailing_wind_scores_one() {
        // The same hand, seat South, round East: the prevailing-wind
        // fan alone.
        let hand = pung_hand(TileKind::Honor(Honor::East));
        let fans = collect_standard_with(
            &hand,
            Honor::South,
            Honor::East,
            &[],
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::PrevailingWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn a_double_wind_scores_two_from_two_one_fan_entries() {
        // Seat East, round East, a pung of Easts: both wind fans
        // score — 2 faan as two 1-fan entries, never a 2-fan entry
        // (T2.2.2, assumption A8).
        let hand = pung_hand(TileKind::Honor(Honor::East));
        let fans = collect_standard_with(
            &hand,
            Honor::East,
            Honor::East,
            &[],
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::SeatWind, 1),
                (FanName::PrevailingWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
        let wind_fan: u8 = fans
            .iter()
            .filter(|(name, _)| matches!(name, FanName::SeatWind | FanName::PrevailingWind))
            .map(|&(_, value)| value)
            .sum();
        assert_eq!(wind_fan, 2);
    }

    #[test]
    fn each_dragon_pung_scores_one() {
        // A pung of each dragon (seat/round winds elsewhere, so no
        // wind fan): exactly the one dragon fan.
        for dragon in [Honor::Red, Honor::Green, Honor::White] {
            let hand = pung_hand(TileKind::Honor(dragon));
            let expected = match dragon {
                Honor::Red => FanName::RedDragon,
                Honor::Green => FanName::GreenDragon,
                Honor::White => FanName::WhiteDragon,
                _ => unreachable!("dragon loop"),
            };
            let fans = collect_standard_with(
                &hand,
                Honor::East,
                Honor::South,
                &[],
                WinSource::Tsumo,
                WinFlags::default(),
            );
            assert_eq!(
                fans,
                vec![
                    (expected, 1),
                    (FanName::NoFlowers, 1),
                    (FanName::SelfPick, 1),
                    (FanName::ConcealedHand, 1),
                ],
                "dragon {dragon:?}"
            );
        }
    }

    // --- T2.2.2: flower fans ------------------------------------------

    #[test]
    fn no_flowers_scores_one() {
        // An empty flower rack scores the no-flowers fan.
        let hand = all_chows_hand();
        let fans = collect_standard_with(
            &hand,
            Honor::East,
            Honor::East,
            &[],
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::AllChows, 1),
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn own_wind_flower_scores_one() {
        // Seat East (number 1) with the plum flower (number 1):
        // 正花. One flower exposed, so no flowers does not score;
        // the plum is a plant, so the own-wind season does not.
        let hand = all_chows_hand();
        let flowers = [Flower::Plum];
        let fans = collect_standard_with(
            &hand,
            Honor::East,
            Honor::East,
            &flowers,
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::AllChows, 1),
                (FanName::OwnWindFlower, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn own_wind_season_scores_one() {
        // Seat East (number 1) with the spring season (number 1):
        // 正季.
        let hand = all_chows_hand();
        let flowers = [Flower::Spring];
        let fans = collect_standard_with(
            &hand,
            Honor::East,
            Honor::East,
            &flowers,
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::AllChows, 1),
                (FanName::OwnWindSeason, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn own_wind_fans_require_the_number_to_match() {
        // Seat South (number 2) with the plum (1) and the spring
        // (1): neither is the own-wind variant (number 2), and the
        // rack is not empty, so no flower fan scores.
        let hand = all_chows_hand();
        let flowers = [Flower::Plum, Flower::Spring];
        let fans = collect_standard_with(
            &hand,
            Honor::South,
            Honor::East,
            &flowers,
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::AllChows, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn all_four_flowers_do_not_also_score_own_wind_flower() {
        // Seat East with all four plant flowers: the plum would be
        // 正花, but the all-four-flowers fan subsumes it (FR-S1).
        let hand = all_chows_hand();
        let flowers = [
            Flower::Plum,
            Flower::Orchid,
            Flower::Chrysanthemum,
            Flower::Bamboo,
        ];
        let fans = collect_standard_with(
            &hand,
            Honor::East,
            Honor::East,
            &flowers,
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::AllChows, 1),
                (FanName::AllFourFlowers, 2),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn all_four_seasons_do_not_also_score_own_wind_season() {
        // Seat East with all four seasons: the spring would be 正季,
        // but the all-four-seasons fan subsumes it (FR-S1).
        let hand = all_chows_hand();
        let flowers = [
            Flower::Spring,
            Flower::Summer,
            Flower::Autumn,
            Flower::Winter,
        ];
        let fans = collect_standard_with(
            &hand,
            Honor::East,
            Honor::East,
            &flowers,
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::AllChows, 1),
                (FanName::AllFourSeasons, 2),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn an_all_flowers_hand_scores_only_the_two_all_four_fans() {
        // All eight flowers exposed, seat East (where the plum and
        // the spring would each be an own-wind variant): exactly the
        // two 2-fan all-four fans — no own-wind entries, no
        // no-flowers.
        let hand = all_chows_hand();
        let flowers = [
            Flower::Spring,
            Flower::Summer,
            Flower::Autumn,
            Flower::Winter,
            Flower::Plum,
            Flower::Orchid,
            Flower::Chrysanthemum,
            Flower::Bamboo,
        ];
        let fans = collect_standard_with(
            &hand,
            Honor::East,
            Honor::East,
            &flowers,
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::AllChows, 1),
                (FanName::AllFourFlowers, 2),
                (FanName::AllFourSeasons, 2),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    // --- T2.2.3: win-condition fans -----------------------------------

    #[test]
    fn self_pick_scores_one_on_tsumo_and_not_on_ron() {
        let hand = all_chows_hand();
        let tsumo = collect_standard_with(
            &hand,
            Honor::East,
            Honor::East,
            &[],
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert!(tsumo.contains(&(FanName::SelfPick, 1)));
        let ron = collect_standard_with(
            &hand,
            Honor::East,
            Honor::East,
            &[],
            WinSource::Ron {
                dealer_in: Seat::South,
                via_rob_kong: false,
            },
            WinFlags::default(),
        );
        assert_eq!(
            ron,
            vec![
                (FanName::AllChows, 1),
                (FanName::NoFlowers, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn concealed_hand_scores_one_for_a_fully_concealed_standard_hand() {
        // No melds, not an inherently concealed shape: 門前清.
        let hand = all_chows_hand();
        let fans = collect_standard_with(
            &hand,
            Honor::East,
            Honor::East,
            &[],
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert!(fans.contains(&(FanName::ConcealedHand, 1)));
    }

    #[test]
    fn concealed_hand_requires_no_exposed_melds() {
        // One claimed pung: the hand is no longer fully concealed.
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Characters, 4),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let fans = collect_standard_with(
            &completed,
            Honor::East,
            Honor::East,
            &[],
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert!(
            !fans.iter().any(|(name, _)| *name == FanName::ConcealedHand),
            "{fans:?}"
        );
    }

    #[test]
    fn a_concealed_kong_keeps_the_hand_concealed() {
        // One concealed kong (of a suited tile, so no dragon fan)
        // + three concealed chows + a pair: no exposed set, and
        // (default house rule) the concealed kong does not break
        // menzen — 門前清 scores.
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
            ]),
            vec![kong(
                TileKind::Suited(crate::tile::Suit::Bamboo, 9),
                true,
                None,
            )],
        )
        .expect("11 concealed tiles with one kong meld");
        let fans = collect_standard_with(
            &completed,
            Honor::East,
            Honor::East,
            &[],
            WinSource::Tsumo,
            WinFlags::default(),
        );
        assert_eq!(
            fans,
            vec![
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ]
        );
    }

    #[test]
    fn a_concealed_kong_that_broke_menzen_scores_no_concealed_hand() {
        // The same hand with the engine's broke-menzen flag set (the
        // house rule makes a concealed kong break 門前清).
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
            ]),
            vec![kong(
                TileKind::Suited(crate::tile::Suit::Bamboo, 9),
                true,
                None,
            )],
        )
        .expect("11 concealed tiles with one kong meld");
        let decompositions = decompose_standard(&completed);
        let fans = collect_fans(&FaanContext {
            hand: &completed,
            best: BestShape::Standard(&decompositions[0]),
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[],
            source: WinSource::Tsumo,
            flags: WinFlags::default(),
            concealed_kong_broke_menzen: true,
        });
        assert_eq!(fans, vec![(FanName::NoFlowers, 1), (FanName::SelfPick, 1)]);
    }

    #[test]
    fn concealed_hand_is_not_awarded_for_inherently_concealed_shapes() {
        let no_concealed_hand = |fans: &[(FanName, u8)]| {
            assert!(
                !fans.iter().any(|(name, _)| *name == FanName::ConcealedHand),
                "unexpected concealed-hand fan: {fans:?}"
            );
        };

        // Seven pairs: fully concealed by definition.
        let hand = completed(&[
            "1m", "1m", "1m", "1m", "2s", "2s", "3s", "3s", "4d", "4d", "5d", "5d", "6m", "6m",
        ]);
        no_concealed_hand(&collect_special(&hand, &SpecialShape::SevenPairs));

        // Thirteen orphans: the same.
        let hand = completed(&[
            "1m", "1m", "9m", "1s", "9s", "1d", "9d", "E", "S", "W", "N", "Red", "Green", "White",
        ]);
        no_concealed_hand(&collect_special(&hand, &SpecialShape::ThirteenOrphans));

        // Nine gates: the same.
        let hand = completed(&[
            "1m", "1m", "1m", "2m", "3m", "4m", "5m", "5m", "6m", "7m", "8m", "9m", "9m", "9m",
        ]);
        no_concealed_hand(&collect_special(&hand, &SpecialShape::NineGates));

        // Four kongs: the same.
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
        no_concealed_hand(&collect_special(&completed, &SpecialShape::FourKongs));

        // Four concealed pungs (the standard-shape representation):
        // all four sets are concealed pungs/kongs — the limit shape
        // is inherently concealed as well (recognized through either
        // representation).
        let completed = CompletedHand::new(
            hand_from(&["1m", "1m", "1m", "9m", "9m", "9m", "4d", "4d"]),
            vec![kong(red(), true, None), kong(green(), true, None)],
        )
        .expect("8 concealed tiles with two kong melds");
        no_concealed_hand(&collect_standard_with(
            &completed,
            Honor::East,
            Honor::East,
            &[],
            WinSource::Tsumo,
            WinFlags::default(),
        ));
    }

    #[test]
    fn rob_the_kong_scores_one() {
        // A plain ron (no hand-shape fan, one exposed meld, one
        // non-own-wind flower) won by robbing a kong: exactly the
        // rob-the-kong fan.
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Characters, 4),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let flowers = [Flower::Summer];
        let fans = collect_standard_with(
            &completed,
            Honor::East,
            Honor::South,
            &flowers,
            WinSource::Ron {
                dealer_in: Seat::West,
                via_rob_kong: true,
            },
            WinFlags {
                robbed_kong: true,
                ..WinFlags::default()
            },
        );
        assert_eq!(fans, vec![(FanName::RobTheKong, 1)]);
    }

    #[test]
    fn last_catch_scores_one() {
        // The last live-wall draw (tsumo) on an otherwise plain
        // hand: self-draw + last catch.
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Characters, 4),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let flowers = [Flower::Summer];
        let fans = collect_standard_with(
            &completed,
            Honor::East,
            Honor::South,
            &flowers,
            WinSource::Tsumo,
            WinFlags {
                last_tile: true,
                ..WinFlags::default()
            },
        );
        assert_eq!(fans, vec![(FanName::SelfPick, 1), (FanName::LastCatch, 1)]);
    }

    #[test]
    fn win_on_kong_lists_itself_and_self_pick() {
        // A kong-replacement tsumo: both the win-on-kong and the
        // self-draw entries score (T2.2.3: "implies self-draw: both
        // entries listed").
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Characters, 4),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let flowers = [Flower::Summer];
        let fans = collect_standard_with(
            &completed,
            Honor::East,
            Honor::South,
            &flowers,
            WinSource::Tsumo,
            WinFlags {
                on_kong_replacement: true,
                ..WinFlags::default()
            },
        );
        assert_eq!(fans, vec![(FanName::SelfPick, 1), (FanName::WinOnKong, 1)]);
    }

    #[test]
    fn win_on_flower_replacement_scores_win_on_kong() {
        // Per the reference table a flower-replacement draw counts
        // as a kong replacement.
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Characters, 4),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let flowers = [Flower::Summer];
        let fans = collect_standard_with(
            &completed,
            Honor::East,
            Honor::South,
            &flowers,
            WinSource::Tsumo,
            WinFlags {
                on_flower_replacement: true,
                ..WinFlags::default()
            },
        );
        assert_eq!(fans, vec![(FanName::SelfPick, 1), (FanName::WinOnKong, 1)]);
    }

    #[test]
    fn win_by_double_kong_is_eight_plus_self_draw() {
        // A double-kong tsumo: the 8-fan double-kong fan replaces
        // the win-on-kong fan (no stacking) — 8 + 1 = 9, not
        // 8 + 1 + 1.
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Characters, 4),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let flowers = [Flower::Summer];
        let fans = collect_standard_with(
            &completed,
            Honor::East,
            Honor::South,
            &flowers,
            WinSource::Tsumo,
            WinFlags {
                on_kong_replacement: true,
                on_kong_replacement_of_kong: true,
                ..WinFlags::default()
            },
        );
        assert_eq!(fans, vec![(FanName::SelfPick, 1), (FanName::KongOnKong, 8)]);
    }

    #[test]
    fn earthly_hand_scores_thirteen_as_a_limit_entry() {
        // A non-dealer ron on the dealer's first discard: earthly
        // (13, limit) — a plain hand otherwise. The own-wind season
        // would match (seat South, summer exposed) but a limit hand
        // scores on Hand + WinCondition only, so it is excluded.
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Characters, 4),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let flowers = [Flower::Summer];
        let fans = collect_standard_with(
            &completed,
            Honor::South,
            Honor::East,
            &flowers,
            WinSource::Ron {
                dealer_in: Seat::East,
                via_rob_kong: false,
            },
            WinFlags {
                earthly: true,
                ..WinFlags::default()
            },
        );
        assert_eq!(fans, vec![(FanName::Earthly, 13)]);
    }

    // --- T2.2.3: total, cap, minimum ----------------------------------

    #[test]
    fn heavenly_tsumo_is_capped_at_thirteen() {
        // Heavenly (13, limit) + self-draw (1): raw 14, clamped to
        // the default cap of 13 — min(13, 13 + 1) = 13. A heavenly
        // hand is the dealer's initial 14 tiles (no melds); a
        // standard heavenly hand would also score concealed-hand, so
        // the fixture is an inherently concealed one (seven pairs).
        let hand = completed(&[
            "1m", "1m", "1m", "1m", "2s", "2s", "3s", "3s", "4d", "4d", "5d", "5d", "6m", "6m",
        ]);
        let special = decompose_special(&hand);
        assert_eq!(special, vec![SpecialShape::SevenPairs]);
        let ctx = FaanContext {
            hand: &hand,
            best: BestShape::Special(&special[0]),
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[],
            source: WinSource::Tsumo,
            flags: WinFlags {
                heavenly: true,
                ..WinFlags::default()
            },
            concealed_kong_broke_menzen: false,
        };
        let total = total_fan(&ctx, 13);
        assert_eq!(
            total.items,
            vec![(FanName::Heavenly, 13), (FanName::SelfPick, 1)]
        );
        assert_eq!(total.raw, 14);
        assert_eq!(total.total, 13);
        assert!(total.capped);
    }

    #[test]
    fn heavenly_under_a_thirteen_faan_hand_shape_is_not_stacked() {
        // A heavenly thirteen-orphans: two 13-fan limit fans match.
        // The limit formula reports the highest limit value once —
        // 13 + self-draw, clamped to 13 — not 13 + 13 + 1.
        let hand = completed(&[
            "1m", "1m", "9m", "1s", "9s", "1d", "9d", "E", "S", "W", "N", "Red", "Green", "White",
        ]);
        let special = decompose_special(&hand);
        assert_eq!(special, vec![SpecialShape::ThirteenOrphans]);
        let ctx = FaanContext {
            hand: &hand,
            best: BestShape::Special(&special[0]),
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[],
            source: WinSource::Tsumo,
            flags: WinFlags {
                heavenly: true,
                ..WinFlags::default()
            },
            concealed_kong_broke_menzen: false,
        };
        let total = total_fan(&ctx, 13);
        assert_eq!(
            total.items,
            vec![(FanName::ThirteenOrphans, 13), (FanName::SelfPick, 1)]
        );
        assert_eq!(total.raw, 14);
        assert_eq!(total.total, 13);
        assert!(total.capped);
    }

    #[test]
    fn great_dragons_tsumo_is_nine_not_eight_and_not_eight_plus_dragon_pungs() {
        // Three dragon pungs (one claimed, breaking 門前清) + a chow +
        // a pair, one non-own-wind flower: great dragons (8) +
        // self-draw (1) = 9 — not 8 (self-draw scores) and not
        // 9 + 3 dragon pungs (subsumed, FR-S2).
        let completed = CompletedHand::new(
            hand_from(&[
                "Green", "Green", "Green", "White", "White", "White", "1m", "2m", "3m", "4d", "4d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: red(),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let flowers = [Flower::Summer];
        let decompositions = decompose_standard(&completed);
        let ctx = FaanContext {
            hand: &completed,
            best: BestShape::Standard(&decompositions[0]),
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &flowers,
            source: WinSource::Tsumo,
            flags: WinFlags::default(),
            concealed_kong_broke_menzen: false,
        };
        let total = total_fan(&ctx, 13);
        assert_eq!(
            total.items,
            vec![(FanName::GreatDragons, 8), (FanName::SelfPick, 1)]
        );
        assert_eq!(total.raw, 9);
        assert_eq!(total.total, 9);
        assert!(!total.capped);
        // The dragon pungs are subsumed (FR-S2).
        assert!(!total.items.iter().any(|(name, _)| matches!(
            name,
            FanName::RedDragon | FanName::GreenDragon | FanName::WhiteDragon
        )));
    }

    #[test]
    fn a_thirteen_faan_hand_is_clamped_by_cap_ten_not_by_cap_thirteen() {
        // Thirteen orphans won by a ron: raw 13 (no win-condition
        // fan). Cap 10 clamps it; cap 13 does not.
        let hand = completed(&[
            "1m", "1m", "9m", "1s", "9s", "1d", "9d", "E", "S", "W", "N", "Red", "Green", "White",
        ]);
        let special = decompose_special(&hand);
        assert_eq!(special, vec![SpecialShape::ThirteenOrphans]);
        let ctx = FaanContext {
            hand: &hand,
            best: BestShape::Special(&special[0]),
            seat_wind: Honor::East,
            round_wind: Honor::East,
            flowers: &[],
            source: WinSource::Ron {
                dealer_in: Seat::South,
                via_rob_kong: false,
            },
            flags: WinFlags::default(),
            concealed_kong_broke_menzen: false,
        };
        let capped = total_fan(&ctx, 10);
        assert_eq!(capped.raw, 13);
        assert_eq!(capped.total, 10);
        assert!(capped.capped);
        let uncapped = total_fan(&ctx, 13);
        assert_eq!(uncapped.total, 13);
        assert!(!uncapped.capped);
        assert_eq!(capped.items, uncapped.items);
        assert_eq!(capped.items, vec![(FanName::ThirteenOrphans, 13)]);
    }

    #[test]
    fn a_two_fan_hand_fails_min_fan_three_and_passes_min_fan_two() {
        // A seat-wind pung + a prevailing-wind pung, an otherwise
        // plain ron (one exposed meld, one non-own-wind flower):
        // exactly 2 faan.
        let completed = CompletedHand::new(
            hand_from(&["E", "E", "E", "S", "S", "S", "1m", "2m", "3m", "2d", "2d"]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Dots, 7),
                source: Some(Seat::West),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let flowers = [Flower::Summer];
        let decompositions = decompose_standard(&completed);
        let ctx = FaanContext {
            hand: &completed,
            best: BestShape::Standard(&decompositions[0]),
            seat_wind: Honor::East,
            round_wind: Honor::South,
            flowers: &flowers,
            source: WinSource::Ron {
                dealer_in: Seat::North,
                via_rob_kong: false,
            },
            flags: WinFlags::default(),
            concealed_kong_broke_menzen: false,
        };
        let total = total_fan(&ctx, 13);
        assert_eq!(
            total.items,
            vec![(FanName::SeatWind, 1), (FanName::PrevailingWind, 1)]
        );
        assert_eq!(total.raw, 2);
        assert!(!meets_minimum(&ctx, &rules_with_min_fan(3)));
        assert!(meets_minimum(&ctx, &rules_with_min_fan(2)));
    }

    #[test]
    fn a_zero_fan_hand_passes_only_min_fan_zero() {
        // A chicken ron: no hand-shape fan, no wind/dragon pung, one
        // non-own-wind flower, one exposed meld — 0 faan.
        let completed = CompletedHand::new(
            hand_from(&[
                "1m", "2m", "3m", "4s", "5s", "6s", "7d", "8d", "9d", "2d", "2d",
            ]),
            vec![Meld {
                kind: MeldKind::Pung,
                tile: TileKind::Suited(crate::tile::Suit::Characters, 4),
                source: Some(Seat::South),
            }],
        )
        .expect("11 concealed tiles with one pung meld");
        let flowers = [Flower::Summer];
        let decompositions = decompose_standard(&completed);
        let ctx = FaanContext {
            hand: &completed,
            best: BestShape::Standard(&decompositions[0]),
            seat_wind: Honor::East,
            round_wind: Honor::South,
            flowers: &flowers,
            source: WinSource::Ron {
                dealer_in: Seat::West,
                via_rob_kong: false,
            },
            flags: WinFlags::default(),
            concealed_kong_broke_menzen: false,
        };
        let total = total_fan(&ctx, 13);
        assert!(total.items.is_empty());
        assert_eq!(total.raw, 0);
        assert_eq!(total.total, 0);
        assert!(!total.capped);
        assert!(meets_minimum(&ctx, &rules_with_min_fan(0)));
        assert!(!meets_minimum(&ctx, &rules_with_min_fan(1)));
        assert!(!meets_minimum(&ctx, &rules_with_min_fan(2)));
    }
}
