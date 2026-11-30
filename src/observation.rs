//! The per-seat view of the game (architecture §11, FR-B3).
//!
//! [`Observation`] is what a client sees — the **only** way a client
//! sees the game. [`Engine::observe`](crate::engine::Engine::observe)
//! is the single builder: no other code constructs an
//! [`Observation`], so "no other player's concealed tile kind may
//! appear in any observation" (FR-B3) holds by construction.
//!
//! **Opacity rules pinned by tests (§11):**
//!
//! - Other seats' concealed tiles appear in no public type:
//!   [`Observation::hand`] holds only the observing seat's concealed
//!   tiles, and the rivers, flowers, and melds are the public
//!   information only (pinned by the `engine` module's
//!   information-hiding test). The single exception is the
//!   **terminal reveal** ([`Observation::winner_hand`], and
//!   [`Observation::winner_hands`] for a multiple-winner ron): once
//!   the hand has ended in a win (or a false win), each winner's (or
//!   the false-winner's) full concealed hand is public information —
//!   the hand is over, and the reveal is carried for every seat's
//!   observation. In every live phase (and on a draw) it is `None`.
//! - Concealed kongs: [`MeldView::tile`] is `Option<TileKind>` — a
//!   concealed kong is `None` for the other three seats and `Some`
//!   for its owner; open/added kongs and chows/pungs are always
//!   public (pinned here, `tests::meld_view_opacity`; the kong
//!   shapes land with T4.2.1, pungs and chows with the claims path,
//!   T4.1.1).
//!
//! **Serde (NFR-4, T6.1.1) — stable wire names.** [`Observation`] and
//! its component types (`MeldView`, `RevealedHand`, `WallCounts`,
//! `ClaimOption`) serialize with serde: struct fields as-is
//! (snake_case), enums externally tagged with snake_case variant
//! names. Tiles ride their canonical IDs ([`TileId`]); tile kinds
//! their pinned name strings. The privacy rules above are part of the
//! wire format: a concealed kong's `MeldView.tile` serializes as
//! `null` for the non-owner, and no private tile name may ever
//! appear in a serialized observation (pinned by
//! `tests/serde_roundtrip.rs`). **These names are stable from T6.1.1
//! onward: a change to them is a breaking format change, not a
//! compatible update.** (Task-level assumption 10, Conventions in
//! `docs/tasks.md`.)

use crate::hand::{Hand, Seat};
use crate::meld::Meld;
use crate::phase::PhasePublic;
use crate::scoring::payout::Points;
use crate::state::Player;
use crate::tile::{Flower, TileId, TileKind, kind_index};

/// A claim the observing seat may send right now (FR-C9): populated
/// for the observing seat while a claims phase is open and the seat
/// is eligible — one entry per available claim, in the order win,
/// kong, pung, chow runs (ascending), pass (the FR-P2 priority
/// order). Drives the client's claim buttons.
///
/// Wire format (NFR-4, T6.1.1): externally tagged, snake_case variant
/// names — stable from T6.1.1 onward (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum ClaimOption {
    /// Claim a chow with this specific three-tile run (FR-C4).
    Chow {
        /// The chow's three tiles.
        run: [TileKind; 3],
    },
    /// Claim a pung of the current discard (FR-C5).
    Pung,
    /// Claim an open kong of the current discard (FR-C3).
    Kong,
    /// Claim a win (ron) on the current discard (FR-C6).
    Win,
    /// Pass (FR-C7).
    Pass,
}

/// One exposed meld as a seat sees it (FR-B1, §11).
///
/// Wire format (NFR-4, T6.1.1): the fields as-is (`by`, `kind`,
/// `tile`, `source`); a concealed kong's `tile` serializes as
/// `null` for the non-owner (module docs) — stable from T6.1.1
/// onward.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MeldView {
    /// The seat that owns the meld.
    pub by: Seat,
    /// The meld's shape (a chow's three tiles are always public).
    pub kind: crate::meld::MeldKind,
    /// The meld's tile — `None` for a concealed kong as seen by a
    /// seat that is not its owner (FR-K4, §11); always `Some` for
    /// chows, pungs, and open/added kongs.
    pub tile: Option<TileKind>,
    /// The seat that discarded the tile this meld was claimed from;
    /// `None` for melds declared from the owner's own hand (public
    /// provenance — it drives the liability display, FR-N2).
    pub source: Option<Seat>,
}

/// A winner's full hand as revealed at the terminal (FR-V5, §11):
/// the concealed hand (with the winning tile in it) and the exposed
/// melds.
///
/// Wire format (NFR-4, T6.1.1): the fields as-is (`winner`, `hand`,
/// `melds`) — stable from T6.1.1 onward.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RevealedHand {
    /// The seat that won.
    pub winner: Seat,
    /// The winner's full concealed hand (canonical IDs, the winning
    /// tile in it) — public at the terminal.
    pub hand: Vec<TileId>,
    /// The winner's exposed melds (always public).
    pub melds: Vec<MeldView>,
}

/// The wall counts a client may see (FR-B1: "wall counts"). The
/// undrawn tiles themselves are private.
///
/// Wire format (NFR-4, T6.1.1): the fields as-is — stable from
/// T6.1.1 onward.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WallCounts {
    /// Undrawn tiles remaining in the live zone.
    pub live_remaining: usize,
    /// Undrawn tiles remaining in the dead zone.
    pub dead_remaining: usize,
}

/// The per-seat view of the game (architecture §11, FR-B3).
///
/// Built only by [`Engine::observe`](crate::engine::Engine::observe).
/// Contains no other seat's concealed tile kind (module docs).
///
/// Wire format (NFR-4, T6.1.1): the fields as-is (snake_case) —
/// stable from T6.1.1 onward (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Observation {
    /// The seat this observation is for.
    pub seat: Seat,
    /// The dealer of the hand (FR-B3: "round wind/dealer").
    pub dealer: Seat,
    /// The prevailing wind.
    pub round_wind: crate::tile::Honor,
    /// The public form of the current phase.
    pub phase: PhasePublic,
    /// ONLY this seat's concealed tiles (the canonical ID of each
    /// copy, in canonical kind order).
    pub hand: Vec<TileId>,
    /// The terminal reveal (module docs): the winner's — or, for a
    /// false win, the false-winner's (the hand that declared the
    /// win) — full concealed hand, for every seat's observation.
    /// `Some` in `Terminal(Win)` and `Terminal(FalseWin)`, `None` in
    /// every live phase and on a draw. The first winner's hand for a
    /// multiple-winner ron: see [`Observation::winner_hands`].
    pub winner_hand: Option<Vec<TileId>>,
    /// The terminal reveal for every winner (FR-V5): populated in
    /// `Terminal(Win)` with one entry per winner in seat order —
    /// one entry for a tsumo or a single-winner ron, more than one
    /// for a 一炮多響 ron — and on a false win with the
    /// false-winner's entry. `None` in every live phase and on a
    /// draw. Carries each winner's concealed hand and its melds; the
    /// per-winner faan items ride the
    /// [`Outcome::Win`](crate::phase::Outcome::Win) on
    /// [`Observation::phase`].
    pub winner_hands: Option<Vec<RevealedHand>>,
    /// Every exposed meld of all four players, in completion order
    /// per owner, with concealed-kong opacity (module docs).
    pub melds: Vec<MeldView>,
    /// All four discard rivers (public, in order).
    pub rivers: [Vec<TileId>; 4],
    /// All four exposed flower racks (public, in exposure order).
    pub flowers: [Vec<Flower>; 4],
    /// The wall counts (the undrawn tiles are private).
    pub wall: WallCounts,
    /// The discard under claim (the discarder and its tile) —
    /// `Some` while a claims phase is open (T4.1.1), `None` in
    /// every other phase.
    pub current_discard: Option<(Seat, TileId)>,
    /// The claim commands THIS seat may send right now (module
    /// docs): one per available claim for an eligible seat that has
    /// not answered yet, plus the `Pass` every eligible seat may
    /// send until it has answered; empty for an ineligible seat,
    /// for a seat that has already answered, and in every other
    /// phase (T4.1.1).
    pub my_claims: Vec<ClaimOption>,
    /// The four scores in quarter points (FR-B1, FR-M1).
    pub scores: [Points; 4],
    /// The monotonic step number (FR-B4).
    pub seq: u64,
}

/// The concealed hand as a deterministic `Vec<TileId>`: for each kind
/// in canonical order, the kind's `count` canonical copy IDs in
/// ascending order. (The copies of a kind are interchangeable; this
/// is the canonical encoding the client renders.)
pub(crate) fn hand_to_ids(hand: &Hand) -> Vec<TileId> {
    let mut ids = Vec::with_capacity(hand.len());
    for (kind, count) in hand.iter() {
        let base = kind_index(kind) as u16 * 4;
        for copy in 0..count {
            ids.push(TileId(base + copy as u16));
        }
    }
    ids
}

/// The per-seat projection of the four players' melds (the single
/// place [`MeldView`]s are built — the concealed-kong opacity rule of
/// the module docs lives here).
pub(crate) fn meld_views_for(seat: Seat, players: &[Player; 4]) -> Vec<MeldView> {
    let mut views = Vec::new();
    for (owner_idx, player) in players.iter().enumerate() {
        let owner = Seat::from_index(owner_idx).expect("owner index is in 0..4");
        for meld in &player.melds {
            views.push(meld_view_for(seat, owner, meld));
        }
    }
    views
}

/// Project one meld to a single seat's view (the opacity rule):
/// a concealed kong's tile is visible to its owner only; everything
/// else is public.
pub(crate) fn meld_view_for(seat: Seat, owner: Seat, meld: &Meld) -> MeldView {
    let hidden =
        matches!(meld.kind, crate::meld::MeldKind::Kong { concealed: true }) && seat != owner;
    MeldView {
        by: owner,
        kind: meld.kind,
        tile: (!hidden).then_some(meld.tile),
        source: meld.source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meld::{Chow, MeldKind};

    /// A board with one of every meld shape: East a concealed kong of
    /// Red, West a claimed pung of Green (from East's discard), North
    /// a chow (claimed from South's 3m discard).
    fn crafted_players() -> [Player; 4] {
        let mut players: [Player; 4] = std::array::from_fn(|_| Player::new(Points::new(0)));
        players[0].melds.push(Meld {
            kind: MeldKind::Kong { concealed: true },
            tile: TileKind::Honor(crate::tile::Honor::Red),
            source: None,
        });
        players[2].melds.push(Meld {
            kind: MeldKind::Pung,
            tile: TileKind::Honor(crate::tile::Honor::Green),
            source: Some(Seat::East),
        });
        players[3].melds.push(Meld {
            kind: MeldKind::Chow(
                Chow::try_new([
                    TileKind::Suited(crate::tile::Suit::Characters, 2),
                    TileKind::Suited(crate::tile::Suit::Characters, 3),
                    TileKind::Suited(crate::tile::Suit::Characters, 4),
                ])
                .expect("a valid run"),
            ),
            tile: TileKind::Suited(crate::tile::Suit::Characters, 3),
            source: Some(Seat::South),
        });
        players
    }

    /// §11 opacity: a concealed kong's tile is `None` for the other
    /// three seats and `Some` for its owner; chows, pungs, and the
    /// kong's shape/provenance are public to everyone.
    #[test]
    fn meld_view_opacity() {
        let players = crafted_players();
        let red = TileKind::Honor(crate::tile::Honor::Red);
        let green = TileKind::Honor(crate::tile::Honor::Green);

        // East (the owner) sees its own concealed kong's tile.
        let owner = meld_views_for(Seat::East, &players);
        assert_eq!(owner.len(), 3);
        assert_eq!(owner[0].by, Seat::East);
        assert!(matches!(owner[0].kind, MeldKind::Kong { concealed: true }));
        assert_eq!(owner[0].tile, Some(red));
        assert_eq!(owner[0].source, None);

        // South sees the same kong with the tile hidden — but the
        // shape, the owner, and (for the others) the provenance stay
        // public.
        let other = meld_views_for(Seat::South, &players);
        assert_eq!(other[0].by, Seat::East);
        assert!(matches!(other[0].kind, MeldKind::Kong { concealed: true }));
        assert_eq!(other[0].tile, None, "concealed kong tile hidden");

        // West's claimed pung is public with its source, for everyone.
        assert_eq!(other[1].by, Seat::West);
        assert_eq!(other[1].tile, Some(green));
        assert_eq!(other[1].source, Some(Seat::East));

        // North's chow is public with its claimed discard.
        assert_eq!(other[2].by, Seat::North);
        assert!(matches!(other[2].kind, MeldKind::Chow(_)));
        assert_eq!(
            other[2].tile,
            Some(TileKind::Suited(crate::tile::Suit::Characters, 3))
        );
        assert_eq!(other[2].source, Some(Seat::South));
    }

    /// An open (face-up) kong is public to everyone, owner or not.
    #[test]
    fn an_open_kong_is_public() {
        let mut players: [Player; 4] = std::array::from_fn(|_| Player::new(Points::new(0)));
        players[1].melds.push(Meld {
            kind: MeldKind::Kong { concealed: false },
            tile: TileKind::Honor(crate::tile::Honor::White),
            source: Some(Seat::West),
        });
        let views = meld_views_for(Seat::East, &players);
        assert_eq!(views.len(), 1);
        assert_eq!(
            views[0].tile,
            Some(TileKind::Honor(crate::tile::Honor::White))
        );
        assert_eq!(views[0].source, Some(Seat::West));
    }

    /// The hand→IDs encoding is the canonical kind order with the
    /// canonical copy IDs.
    #[test]
    fn hand_ids_are_canonical() {
        let mut hand = Hand::new();
        hand.add(TileKind::Suited(crate::tile::Suit::Dots, 5))
            .expect("accepts a tile");
        hand.add(TileKind::Suited(crate::tile::Suit::Dots, 1))
            .expect("accepts a tile");
        hand.add(TileKind::Honor(crate::tile::Honor::East))
            .expect("accepts a tile");
        hand.add(TileKind::Honor(crate::tile::Honor::East))
            .expect("accepts a tile");
        let ids = hand_to_ids(&hand);
        // 1d (base 0) ×1, 5d (base 16) ×1, E (base 108) ×2 — sorted
        // by kind, copies ascending.
        assert_eq!(ids, vec![TileId(0), TileId(16), TileId(108), TileId(109)]);
    }
}
