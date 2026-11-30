//! The client-facing command surface (FR-C1–C7, architecture §8).
//!
//! [`Command`] is the **complete** surface, defined in full here at
//! T3.2.1 (Conventions, staging note in `docs/tasks.md`): every command
//! the client can ever send, with no additions expected in later
//! passes.
//!
//! **Serde (NFR-4, T6.1.1) — stable wire names.** [`Command`] and
//! [`KongKind`] serialize as externally tagged objects: each variant
//! under its snake_case variant name (`"discard"`, `"tsumo"`,
//! `"kong"`, …) with its fields as-is (snake_case: `by`, `tile`,
//! `kind`, `run`). Tile kinds ride their pinned name strings (the
//! `tile` module). **These names are stable from T6.1.1 onward: a
//! change to them is a breaking format change, not a compatible
//! update.** (Task-level assumption 10, Conventions in
//! `docs/tasks.md`.)
//!
//! Commands carry `by` because a real server multiplexes several
//! connections per table; the engine is connection-agnostic and
//! validates `by` against the current phase (architecture §8).
//!
//! **Staging (Epic 4, T4.1.1 part 2):** what each command *does* is
//! rolled out across Epic 3–4. [`Command::Discard`],
//! [`Command::Tsumo`], and the claim commands (`Chow`/`Pung`/`Win`/
//! `Pass`, plus the `Kong` `Open` claim on a discard) are fully
//! executable (T4.1.1). The in-turn `Kong` (`Concealed`/`Added`)
//! declarations are fully executable (T4.2.1): they open the
//! `RobKongClaims` phase, which the other seats answer with a `Pass`
//! or a rob `Win`. See [`Engine`](crate::engine::Engine) for the
//! per-command staging status.

use crate::hand::Seat;
use crate::tile::TileKind;

/// The shape of a kong declaration (FR-C3).
///
/// Wire names (NFR-4, T6.1.1): `"concealed"`, `"added"`, `"open"` —
/// stable from T6.1.1 onward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum KongKind {
    /// Four of a kind in the declarant's concealed hand (FR-C3): the
    /// meld is face-down to the other three (FR-K4).
    Concealed,
    /// The declarant has an exposed pung of the tile and holds a
    /// fourth in the concealed hand (FR-C3): the pung becomes a face-up
    /// kong and the other three may rob it (FR-K3).
    Added,
    /// A claim on the current discard: a triplet of the discard in the
    /// concealed hand, with no exposed pung of that tile (FR-C3).
    Open,
}

/// A command a player client can send (FR-C1–C7).
///
/// The legality of each command in each phase is the engine's job
/// (architecture §8 table); see the module docs for the Epic 3/4
/// staging of the handlers.
///
/// Wire format (NFR-4, T6.1.1): externally tagged, snake_case variant
/// names, fields as-is — stable from T6.1.1 onward (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Command {
    /// Discard `tile` from the concealed hand (FR-C1). Legal in-turn
    /// for the in-turn seat; the tile must be in the seat's hand.
    Discard {
        /// The discarding seat.
        by: Seat,
        /// The tile kind to discard.
        tile: TileKind,
    },
    /// Declare a self-drawn win (FR-C2). Legal in-turn after a draw
    /// (or on the deal, for the heavenly hand); the hand must form a
    /// winning shape reaching the minimum faan.
    Tsumo {
        /// The declaring seat.
        by: Seat,
    },
    /// Declare a kong (FR-C3): `Concealed`/`Added` in-turn after a
    /// draw (a kong may not follow a claimed turn — FR-C8), `Open` as
    /// a claim on the current discard.
    Kong {
        /// The declaring seat.
        by: Seat,
        /// Which kind of kong.
        kind: KongKind,
        /// The tile kind: the quad (Concealed), the pung being
        /// extended (Added), or the claimed discard (Open).
        tile: TileKind,
    },
    /// Claim a chow on the current discard (FR-C4). Legal only from
    /// the discarder's left player; `run` is the three consecutive
    /// same-suit tiles including the discard, the other two from the
    /// claimant's hand.
    Chow {
        /// The claiming seat.
        by: Seat,
        /// The chow's three tiles (any order; validated by the engine).
        run: [TileKind; 3],
    },
    /// Claim a pung on the current discard (FR-C5): a pair of the
    /// discard in the claimant's hand.
    Pung {
        /// The claiming seat.
        by: Seat,
    },
    /// Claim a win (ron) on the current discard (FR-C6), or rob a kong
    /// in the kong-claim phase: the claimant's hand plus the discard
    /// (or kong tile) must form a winning shape reaching the minimum
    /// faan — a robbed **concealed** kong is the orphans-only
    /// exception (no minimum check, FR-K3) — and the boat rule must
    /// not block it (it applies to repeat rons on a discard only, not
    /// to robbed kongs, D6).
    Win {
        /// The claiming seat.
        by: Seat,
    },
    /// Pass on a claim (FR-C7): legal in a claims phase for an
    /// eligible seat that has not yet answered; feeds the boat rule
    /// for passed winning discards (FR-P5).
    Pass {
        /// The passing seat.
        by: Seat,
    },
}

impl Command {
    /// The seat the command claims to come from (every variant
    /// carries `by`).
    pub fn by(&self) -> Seat {
        match self {
            Self::Discard { by, .. }
            | Self::Tsumo { by }
            | Self::Kong { by, .. }
            | Self::Chow { by, .. }
            | Self::Pung { by }
            | Self::Win { by }
            | Self::Pass { by } => *by,
        }
    }
}
