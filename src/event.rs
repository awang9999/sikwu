//! The public event stream (architecture §6, §11, FR-B4).
//!
//! Every engine step (`begin_hand`, each successful command) emits its
//! [`Event`]s, each carrying the step's monotonic sequence number
//! (`seq`, FR-B4). The stream is the complete **public** log of the
//! hand — ordered by `seq`, it is what the server pushes to every
//! client and what the golden fixtures assert (T6.1.2).
//!
//! **Visibility rules (§11).** Events never carry private tiles: a
//! draw or a kong/flower replacement is announced *without* the tile
//! ([`EventKind::Drew`]); the tile itself is visible only in the
//! drawer's own [`Observation`](crate::observation::Observation).
//! Public events — discards, flowers, terminal outcomes — carry their
//! data for all seats (rivers, flower racks, and the terminal outcome
//! are public information, FR-B3). The claim and open-kong events
//! landed with the claims core (T4.1.1); the in-turn kong event
//! landed with the kong pass (T4.2.1 part 1) — the `ConcealedKong`
//! event carries no tile, because the konged kind is private to the
//! konger (FR-K4): the other seats see only that a concealed kong
//! was declared, and by whom. The added-kong event (T4.2.1 part 2)
//! carries the tile: an added kong is face-up (the fourth tile joins
//! an exposed pung), so the konged kind is public information.
//!
//! **Serde (NFR-4, T6.1.1) — stable wire names.** [`Event`] and
//! [`EventKind`] serialize as externally tagged objects: each variant
//! under its snake_case variant name (`"hand_started"`, `"discard"`,
//! `"terminal"`, …) with its fields as-is (snake_case). Tile kinds
//! ride their pinned name strings (the `tile` module), tiles their
//! canonical IDs. **These names are stable from T6.1.1 onward: a
//! change to them is a breaking format change, not a compatible
//! update.** (Task-level assumption 10, Conventions in
//! `docs/tasks.md`.)

use crate::hand::Seat;
use crate::phase::Outcome;
use crate::tile::{Flower, TileKind};

/// One public step of the hand: the monotonic sequence number (FR-B4)
/// plus what happened at that step.
///
/// `seq` is the post-increment counter of the emitting step: the deal
/// (step 1) emits seq 1, the first applied command seq 2, and so on.
///
/// Wire format (NFR-4, T6.1.1): `{"seq": <u64>, "kind": <event kind>}`
/// — stable from T6.1.1 onward (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Event {
    /// The monotonic step number this event belongs to (FR-B4).
    pub seq: u64,
    /// What happened at that step.
    pub kind: EventKind,
}

/// What happened at one step (see the module docs for the visibility
/// rules).
///
/// The ron claim itself rides the [`EventKind::Terminal`] outcome (a
/// win is a terminal fact); the pung, chow and open-kong claims are
/// non-terminal and have their own events (T4.1.1); the in-turn kongs
/// are non-terminal and have their own events (the `ConcealedKong`,
/// T4.2.1 part 1; the `AddedKong`, T4.2.1 part 2). The rob win
/// (T4.2.1 part 3) has its own event ([`EventKind::RobKongWin`]) —
/// one per winner, D8 — riding the same step as the
/// [`EventKind::Terminal`] win it precedes.
///
/// Wire format (NFR-4, T6.1.1): externally tagged, snake_case variant
/// names, fields as-is — stable from T6.1.1 onward (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum EventKind {
    /// A hand started: the deal (including the flower passes) is
    /// complete and the dealer is in turn (FR-D3).
    HandStarted {
        /// The dealer of the hand.
        dealer: Seat,
        /// The prevailing wind.
        round_wind: crate::tile::Honor,
    },
    /// A flower was exposed on `by`'s flower rack (public — the rack
    /// is face-up). The tail replacement it triggered is private and
    /// rides no event: the drawer learns it from its own observation.
    FlowerExposed {
        /// The seat that exposed the flower.
        by: Seat,
        /// The flower kind exposed.
        flower: Flower,
    },
    /// `by` drew a tile (public announcement, tile-less — §11).
    /// Emitted by the turn loop (T3.2.2): one per completed turn, for
    /// the tile the seat now holds — a head draw that is a flower is
    /// a [`EventKind::FlowerExposed`], not a `Drew`.
    Drew {
        /// The seat that drew.
        by: Seat,
    },
    /// A tile was discarded into `by`'s river (public — rivers are
    /// face-up, FR-L3).
    Discard {
        /// The seat that discarded.
        by: Seat,
        /// The tile kind discarded.
        tile: TileKind,
    },
    /// The hand ended with its outcome (public: the terminal outcome
    /// is data for all seats, FR-V5/§11 — including, for a win, the
    /// winner's full hand revealed by the terminal observations).
    Terminal {
        /// The outcome the hand ended in.
        outcome: Outcome,
    },
    /// `by` claimed a pung of `tile` on `from`'s discard (public — the
    /// meld is face-up, T4.1.1). `by` now holds the turn and must
    /// discard.
    Pung {
        /// The seat that claimed the pung.
        by: Seat,
        /// The punged tile kind.
        tile: TileKind,
        /// The seat whose discard was claimed.
        from: Seat,
    },
    /// `by` claimed a chow of `run` on `from`'s discard (public — the
    /// meld is face-up, T4.1.1). `by` now holds the turn and must
    /// discard.
    Chow {
        /// The seat that claimed the chow.
        by: Seat,
        /// The three consecutive same-suit tiles of the claimed run.
        run: [TileKind; 3],
        /// The seat whose discard was claimed.
        from: Seat,
    },
    /// `by` claimed an open kong of `tile` on `from`'s discard
    /// (public — the meld is face-up, T4.1.1 part 2). The kong
    /// replacement draw is private and rides no event: when it is a
    /// flower it announces as [`EventKind::FlowerExposed`], when it
    /// settles it rides the following tile-less [`EventKind::Drew`],
    /// and when the tail is exhausted the hand ends in a
    /// [`EventKind::Terminal`] draw (D1). The claimed tile's kind and
    /// its source seat are enough to reconstruct the meld (four of
    /// `tile`, face-up, `from` as source).
    Kong {
        /// The seat that claimed the kong.
        by: Seat,
        /// The konged tile kind.
        tile: TileKind,
        /// The seat whose discard was claimed.
        from: Seat,
    },
    /// `by` declared an in-turn concealed kong (T4.2.1 part 1,
    /// FR-K2): `by` holds all four copies of the konged kind in its
    /// concealed hand and declared the kong on its own turn (never on
    /// a claimed turn, FR-C8). **No tile field** (FR-K4, §11 privacy):
    /// the konged kind is private to `by` until the terminal reveal —
    /// every other seat sees only that a concealed kong was declared
    /// (and by whom), and the event stream stays replayable without
    /// leaking it. The four tiles leave `by`'s hand when the kong
    /// forms — immediately (the house forbids robbing, FR-R1), or
    /// when the rob-claim phase closes with every other seat having
    /// passed (a rob `Win` ends the hand instead, D7) — followed by
    /// the tail replacement, which rides no event (a
    /// [`EventKind::FlowerExposed`] chain and the tile-less
    /// [`EventKind::Drew`], or the [`EventKind::Terminal`] draw when
    /// the tail is exhausted, D1 — like the open kong).
    ConcealedKong {
        /// The seat that declared the kong.
        by: Seat,
    },
    /// `by` declared an in-turn added kong of `tile` (T4.2.1 part 2,
    /// FR-K1): `by` holds an exposed pung of the kind and a fourth
    /// copy in its concealed hand, and declared the kong on its own
    /// turn (never on a claimed turn, FR-C8). **The tile is public**
    /// (unlike the concealed kong, FR-K4): an added kong is face-up —
    /// the fourth tile joins the exposed pung, and the konged kind is
    /// visible to every seat. The fourth tile leaves `by`'s hand when
    /// the declaration is applied (it is pending in the phase); the
    /// pung is upgraded to the face-up kong — absorbing the pending
    /// tile — when the rob-claim phase closes with every other seat
    /// having passed (a rob `Win` ends the hand instead, D7),
    /// followed by the tail replacement, which rides no event (a
    /// [`EventKind::FlowerExposed`] chain and the
    /// tile-less [`EventKind::Drew`], or the [`EventKind::Terminal`]
    /// draw when the tail is exhausted, D1 — like the other kongs).
    AddedKong {
        /// The seat that declared the kong.
        by: Seat,
        /// The konged tile kind (the kind of the exposed pung and of
        /// the pending fourth tile).
        tile: TileKind,
    },
    /// `winner` won by robbing `konger`'s kong (T4.2.1 part 3,
    /// FR-K3, FR-K7): `winner`'s 13-tile hand plus the kong's tile is
    /// a winning shape at the minimum faan. The win resolves the hand
    /// immediately (D7); this event rides the step's
    /// [`EventKind::Terminal`] win, one per winner (a multi-winner rob
    /// under `multiple_winners`, D8), in seat order.
    ///
    /// **The tile is public**: an added kong is face-up (the konged
    /// kind is public — see [`EventKind::AddedKong`]); for a
    /// **concealed** kong (part 3b) the win is the moment the kind
    /// becomes public — the terminal reveal (FR-K4's legitimate
    /// exception: before the win every other seat's observation shows
    /// the kong meld with `tile: None` and the stream carries the
    /// tile-less [`EventKind::ConcealedKong`; the `RobKongWin` and
    /// the reveal carry the kind).
    RobKongWin {
        /// The seat that won on the kong.
        winner: Seat,
        /// The seat whose kong was robbed (the payer — the
        /// "dealer-in" of the win).
        konger: Seat,
        /// The konged tile kind (the tile the winner's hand completed
        /// with).
        tile: TileKind,
    },
}
