//! The hand's state machine (architecture §5): the [`Phase`] the engine
//! is in at any moment, the [`Outcome`] of a finished hand, and the
//! public projection clients see ([`PhasePublic`, architecture §11]).
//!
//! One logical turn is a single explicit phase — a simplification
//! modeled on the `riichi` crate, extended for Cantonese flowers and
//! robbing the kong. [`Phase::InTurn`] says whose turn it is and *how*
//! the turn was entered ([`TurnSource`]); [`Phase::Terminal`] ends the
//! hand with an [`Outcome`].
//!
//! **Staging (Epic 4, T4.1.1):** `ClaimsOpen { discard, from }` is
//! live — a discard enters it (with its per-seat eligibility kept
//! engine-internal, in
//! [`GameState::claims`](crate::state::GameState::claims)) and
//! resolves to a claimant's `InTurn { Claim }` (a pung or chow
//! claimant), to a kong claimant's `InTurn { Tail }` (an open-kong
//! claim and its tail replacement, T4.1.1 part 2), or to the next
//! turn's auto-draw.
//!
//! `RobKongClaims { tile, konger, added }` is live (T4.2.1): an
//! in-turn concealed kong declared under
//! `Ruleset::orphans_may_rob_concealed_kong` (FR-R1, `added: false`)
//! or an in-turn added kong (`added: true` — the rob phase is always
//! open for an added kong, the flag does not gate it) enters it, and
//! the other three seats each answer — a `Pass`, or a rob **win** for
//! an eligible seat (a standard hand on an added kong's tile, or a
//! thirteen-orphans hand on a concealed kong's tile, FR-K3), which
//! resolves the hand immediately (D7). A pass-all forms the kong and
//! draws its replacement; a `Win` from a non-eligible seat (or the
//! konger) is
//! [`CommandError::ClaimUnavailable`](crate::engine::CommandError::ClaimUnavailable),
//! and a boat pass never blocks a rob (the boat rule applies to
//! repeat rons only, D6).

use crate::hand::Seat;
use crate::scoring::fans::FanName;
use crate::scoring::payout::Points;
use crate::tile::{TileId, TileKind};

/// Why the in-turn seat holds the action (architecture §5, FR-L1–L2).
///
/// The source is what the turn loop and the win-condition flags read:
/// "after a draw" legality (FR-C2, FR-C8), the win-on-kong fan
/// (FR-K2), and the last-tile detection (FR-K6) all key off it.
///
/// Wire names (NFR-4, T6.1.1): `"deal"`, `"head"`, `"tail"`,
/// `"claim"` — stable from T6.1.1 onward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum TurnSource {
    /// The dealer's initial 14 tiles after the deal (FR-D3). Not a
    /// draw — the deal is the 53 head draws plus the flower passes,
    /// and the state's `last_draw` is still `None`.
    Deal,
    /// A normal head-stream draw opened the turn (FR-L2).
    Head,
    /// A tail-stream replacement draw opened the turn: a mid-turn
    /// flower replacement or a kong replacement (FR-L2, FR-K1).
    Tail,
    /// The seat claimed another player's discard and acts without
    /// drawing: it may only discard (FR-P6, FR-C8) — a `Tsumo` and a
    /// `Kong` on a claimed turn are rejected `WrongPhase` (D5).
    Claim,
}

/// One winner's result in an [`Outcome::Win`] (FR-V5).
///
/// Wire format (NFR-4, T6.1.1): the fields as-is (`winner`, `items`,
/// `total`, `points`) — stable from T6.1.1 onward.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Winner {
    /// The winning seat.
    pub winner: Seat,
    /// The named fans that score, in fan-table order (FR-V5).
    pub items: Vec<(FanName, u8)>,
    /// The total faan after the cap: `min(raw, fan_cap)` (FR-S3).
    pub total: u8,
    /// The points value of the total faan (FR-S4).
    pub points: Points,
}

/// The terminal outcome of a hand (architecture §5).
///
/// Constructed in later passes — [`Outcome::Draw`] by the
/// exhaustion/last-discard transition (T3.2.2), [`Outcome::Win`] and
/// [`Outcome::FalseWin`] by the tsumo path (T3.2.3) and the ron path
/// (T4.1.1). Defined now so [`Phase::Terminal`] is complete.
///
/// Wire format (NFR-4, T6.1.1): externally tagged, snake_case variant
/// names (`"win"`, `"false_win"`, `"draw"`), fields as-is — stable
/// from T6.1.1 onward.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Outcome {
    /// A win (FR-V5): each winner's faan breakdown, total, and points
    /// value, and the per-seat point transfers (quarter points,
    /// seat-indexed — zero-sum). One winner: every tsumo and a
    /// single-winner ron. More than one: a 一炮多響 ron
    /// (`multiple_winners`, FR-P3) — `transfers` is the sum of each
    /// winner's payout.
    Win {
        /// The winners, in seat order (one entry for a tsumo or a
        /// single-winner ron, more than one for a 一炮多響 ron).
        winners: Vec<Winner>,
        /// The per-seat transfers (FR-S5, FR-N2); the match layer
        /// applies them (T5.1.1).
        transfers: [Points; 4],
    },
    /// A false win (詐糊, FR-N1): `by` declared a win that failed
    /// validation (shape or minimum faan). The hand ends here; the
    /// match layer applies `penalty` and replays the same hand with
    /// the same wall (FR-M4, T5.1.1).
    FalseWin {
        /// The seat that declared the false win.
        by: Seat,
        /// The per-seat penalty transfers (quarter points, zero-sum;
        /// from
        /// [`false_win_penalty`](crate::scoring::penalties::false_win_penalty)).
        penalty: [Points; 4],
    },
    /// The live wall was exhausted (or the final discard went
    /// unclaimed) without a win (FR-L4): no score change.
    Draw,
}

/// The hand's phase (architecture §5).
///
/// Exactly one in-turn seat exists outside a terminal phase — the
/// `InTurn` variant holds a single seat and `Terminal` holds none, so
/// the property is structural (the `state` module's invariant checks
/// document this).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Phase {
    /// `seat` holds the action. `source` records how the turn was
    /// entered (see [`TurnSource`]).
    InTurn {
        /// The seat in turn.
        seat: Seat,
        /// How the turn was entered.
        source: TurnSource,
    },
    /// A discard is under claim (T4.1.1, FR-P1): `from` discarded
    /// `discard` and the eligible seats must answer (a claim or a
    /// pass) before the turn advances. The per-seat eligibility is
    /// engine-internal bookkeeping in
    /// [`GameState::claims`](crate::state::GameState::claims) — the
    /// public projection carries only the discard and its discarder.
    ClaimsOpen {
        /// The tile under claim.
        discard: TileId,
        /// The seat that discarded it.
        from: Seat,
    },
    /// A kong is under rob claim (T4.2.1, FR-K3): `konger` declared
    /// a kong of `tile` — the in-turn concealed kong (`added: false`)
    /// or the in-turn added kong (`added: true`) — and the other
    /// three seats each answer: `Pass`, or for a rob-eligible seat
    /// `Win`, which resolves the hand immediately (D7). A
    /// successful pass-all forms the kong and draws its tail
    /// replacement, ending in `InTurn { konger, Tail }`. The per-seat
    /// answer and eligibility bookkeeping is engine-internal in
    /// [`GameState::rob_kong`](crate::state::GameState::rob_kong);
    /// `tile` is the canonical base ID of the konged kind (the
    /// kind's copies are interchangeable). While this phase is open
    /// the kong is not formed yet: a concealed kong's four tiles are
    /// still in `konger`'s hand; an added kong's fourth tile is
    /// **pending** (it left the hand at the declaration and sits in
    /// the phase, not in any hand, river, or wall — the `state`
    /// module's invariants account for it), and the exposed pung is
    /// upgraded to the face-up kong at the resolution.
    RobKongClaims {
        /// The tile the kong is of (the canonical base ID of the
        /// konged kind).
        tile: TileId,
        /// The seat that declared the kong.
        konger: Seat,
        /// `true` for an added kong: the pending tile is the kind's
        /// fourth copy (out of the konger's hand), and the konged
        /// kind is face-up (public —
        /// [`PhasePublic::RobKongClaims::tile`] carries it). `false`
        /// for a concealed kong — the four tiles stay in the hand,
        /// and the kind is private (FR-K4).
        added: bool,
    },
    /// The hand has ended with `outcome`.
    Terminal(Outcome),
}

/// The phase as a client sees it (architecture §11): whose turn, what
/// the turn's source is, or the terminal outcome.
///
/// A public projection of [`Phase`]: `ClaimsOpen` is projected 1:1
/// (the per-seat eligibility stays engine-internal), and
/// `RobKongClaims` drops the engine-internal bookkeeping, keeping
/// only the konger and — `Some` for a face-up kong (the added kong,
/// T4.2.1 part 2), `None` for a concealed kong (FR-K4/§11: the
/// konged kind is private to the konger until the terminal reveal). This type is what
/// [`Engine::observe`](crate::engine::Engine::observe) exposes.
///
/// Wire format (NFR-4, T6.1.1): externally tagged, snake_case variant
/// names (`"in_turn"`, `"claims_open"`, `"rob_kong_claims"`,
/// `"terminal"`), fields as-is — stable from T6.1.1 onward.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum PhasePublic {
    /// `seat` is in turn, entered via `source` (see [`TurnSource`]).
    InTurn {
        /// The seat in turn.
        seat: Seat,
        /// How the turn was entered.
        source: TurnSource,
    },
    /// A discard is under claim: `from` discarded `discard` and the
    /// eligible seats must answer before the turn advances (T4.1.1,
    /// FR-P1).
    ClaimsOpen {
        /// The tile under claim.
        discard: TileId,
        /// The seat that discarded it.
        from: Seat,
    },
    /// A kong is under rob claim (T4.2.1, FR-K3): `konger` declared
    /// the kong and the other three seats each answer — a `Pass`, or
    /// a rob `Win` for an eligible seat, which resolves the hand
    /// immediately (D7). The phase is public (that a kong was
    /// declared and by whom); the konged kind is `Some` only for a
    /// face-up kong — a concealed kong's kind stays private (FR-K4,
    /// §11).
    RobKongClaims {
        /// The seat that declared the kong.
        konger: Seat,
        /// The konged tile kind — `Some` for a face-up kong, `None`
        /// for a concealed kong (the kind is hidden, FR-K4).
        tile: Option<TileKind>,
    },
    /// The hand has ended with `outcome`.
    Terminal(Outcome),
}

impl PhasePublic {
    /// Project an internal [`Phase`] to its public form. The single
    /// place the projection is built (the observation module calls
    /// this; nothing else constructs a [`PhasePublic`]).
    pub(crate) fn from_phase(phase: &Phase) -> Self {
        match phase {
            Phase::InTurn { seat, source } => Self::InTurn {
                seat: *seat,
                source: *source,
            },
            Phase::ClaimsOpen { discard, from } => Self::ClaimsOpen {
                discard: *discard,
                from: *from,
            },
            // A concealed kong's kind is private (FR-K4, §11) —
            // `None` (the konger knows it; the other seats do not).
            // An added kong's fourth tile is face-up (T4.2.1 part 2)
            // — `Some`: the pung it joins is public information.
            Phase::RobKongClaims {
                tile,
                konger,
                added,
            } => Self::RobKongClaims {
                konger: *konger,
                tile: (*added).then_some(tile.kind()),
            },
            Phase::Terminal(outcome) => Self::Terminal(outcome.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The public projection mirrors the internal phase (`ClaimsOpen`
    /// 1:1 — the per-seat eligibility is engine-internal and never
    /// projected).
    #[test]
    fn public_projection_mirrors_the_internal_phase() {
        let in_turn = Phase::InTurn {
            seat: Seat::West,
            source: TurnSource::Claim,
        };
        assert_eq!(
            PhasePublic::from_phase(&in_turn),
            PhasePublic::InTurn {
                seat: Seat::West,
                source: TurnSource::Claim,
            }
        );

        let draw = Phase::Terminal(Outcome::Draw);
        assert_eq!(
            PhasePublic::from_phase(&draw),
            PhasePublic::Terminal(Outcome::Draw)
        );

        let claims_open = Phase::ClaimsOpen {
            discard: TileId(7),
            from: Seat::East,
        };
        assert_eq!(
            PhasePublic::from_phase(&claims_open),
            PhasePublic::ClaimsOpen {
                discard: TileId(7),
                from: Seat::East,
            }
        );

        // The rob phase: the konger is public, the concealed kong's
        // kind is not (FR-K4), and the added kong's kind is
        // face-up (T4.2.1 part 2).
        let rob = Phase::RobKongClaims {
            tile: TileId(7),
            konger: Seat::South,
            added: false,
        };
        assert_eq!(
            PhasePublic::from_phase(&rob),
            PhasePublic::RobKongClaims {
                konger: Seat::South,
                tile: None,
            }
        );
        let added_rob = Phase::RobKongClaims {
            tile: TileId(7),
            konger: Seat::South,
            added: true,
        };
        assert_eq!(
            PhasePublic::from_phase(&added_rob),
            PhasePublic::RobKongClaims {
                konger: Seat::South,
                tile: Some(TileId(7).kind()),
            }
        );

        // Zero-sum, the winner (North, index 3) is the positive entry.
        let win = Outcome::Win {
            winners: vec![Winner {
                winner: Seat::North,
                items: vec![(FanName::AllChows, 1)],
                total: 1,
                points: Points::new(4),
            }],
            transfers: [
                Points::new(-4),
                Points::new(-4),
                Points::new(-4),
                Points::new(12),
            ],
        };
        let projected = PhasePublic::from_phase(&Phase::Terminal(win.clone()));
        assert_eq!(projected, PhasePublic::Terminal(win.clone()));
        if let PhasePublic::Terminal(Outcome::Win { winners, transfers }) = &projected {
            assert_eq!(winners.len(), 1);
            assert_eq!(winners[0].items, vec![(FanName::AllChows, 1)]);
            assert_eq!(winners[0].winner, Seat::North);
            assert_eq!(winners[0].total, 1);
            assert_eq!(transfers[3], Points::new(12));
        } else {
            panic!("expected a terminal win");
        }
    }
}
