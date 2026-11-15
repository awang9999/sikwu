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
//! **Staging (Epic 3, T3.2.1):** the two claim phases —
//! `ClaimsOpen { discard, from, eligible }` (a discard awaiting
//! answers) and `RobKongClaims { tile, konger }` (the other three may
//! ron an added kong) — land in **Epic 4 (M4)**: T4.1.1 adds
//! `ClaimsOpen`, T4.2.1 adds `RobKongClaims`. Until then claims are
//! structurally absent from the state machine, not disabled by a flag
//! (Conventions, staging note in `docs/tasks.md`): claim commands are
//! rejected with
//! [`CommandError::WrongPhase`](crate::engine::CommandError::WrongPhase)
//! and a discard goes straight to the next turn. When M4 flips the
//! transition, no `Command`/serde shape changes.

use crate::hand::Seat;
use crate::scoring::fans::FanName;
use crate::scoring::payout::Points;

/// Why the in-turn seat holds the action (architecture §5, FR-L1–L2).
///
/// The source is what the turn loop and the win-condition flags read:
/// "after a draw" legality (FR-C2, FR-C8), the win-on-kong fan
/// (FR-K2), and the last-tile detection (FR-K6) all key off it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    /// drawing: it may only discard (FR-P6, FR-C8).
    ///
    /// Currently unreachable: no claims phase exists until M4 (T4.1.1
    /// adds `ClaimsOpen`), so the engine never constructs it —
    /// discards go straight to the next turn's auto-draw.
    Claim,
}

/// The terminal outcome of a hand (architecture §5).
///
/// Constructed in later passes — [`Outcome::Draw`] by the
/// exhaustion/last-discard transition (T3.2.2), [`Outcome::Win`] and
/// [`Outcome::FalseWin`] by the tsumo path (T3.2.3) and the ron path
/// (T4.1.1). Defined now so [`Phase::Terminal`] is complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A win (FR-V5): the full faan breakdown, the total after the
    /// fan cap, the points value, and the per-seat point transfers
    /// (quarter points, seat-indexed — zero-sum).
    Win {
        /// The winning seat.
        winner: Seat,
        /// The named fans that score, in fan-table order (FR-V5).
        items: Vec<(FanName, u8)>,
        /// The total faan after the cap: `min(raw, fan_cap)` (FR-S3).
        total: u8,
        /// The points value of the total faan (FR-S4).
        points: Points,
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
///
/// **M4:** `ClaimsOpen { discard: TileId, from: Seat, eligible:
/// [bool; 4] }` (T4.1.1) and `RobKongClaims { tile: TileId, konger:
/// Seat }` (T4.2.1) are added here — see the module docs.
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
    /// The hand has ended with `outcome`.
    Terminal(Outcome),
}

/// The phase as a client sees it (architecture §11): whose turn, what
/// the turn's source is, or the terminal outcome.
///
/// A public projection of [`Phase`] — today 1:1 with it. When M4 adds
/// the claim phases, `Phase` will additionally carry engine-internal
/// data (per-seat claim eligibility); this type is what
/// [`Engine::observe`](crate::engine::Engine::observe) exposes, and
/// the claim variants (`ClaimsOpen`, `RobKongClaims`) land here in the
/// same pass they land on [`Phase`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PhasePublic {
    /// `seat` is in turn, entered via `source` (see [`TurnSource`]).
    InTurn {
        /// The seat in turn.
        seat: Seat,
        /// How the turn was entered.
        source: TurnSource,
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
            Phase::Terminal(outcome) => Self::Terminal(outcome.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The public projection is 1:1 with the internal phase today
    /// (M4 will diverge it once the claim phases carry internal data).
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

        let win = Outcome::Win {
            winner: Seat::North,
            items: vec![(FanName::AllChows, 1)],
            total: 1,
            points: Points::new(4),
            transfers: [
                Points::new(12),
                Points::new(-4),
                Points::new(-4),
                Points::new(-4),
            ],
        };
        let projected = PhasePublic::from_phase(&Phase::Terminal(win.clone()));
        assert_eq!(projected, PhasePublic::Terminal(win.clone()));
        if let PhasePublic::Terminal(Outcome::Win {
            items,
            winner,
            total,
            ..
        }) = &projected
        {
            assert_eq!(items, &vec![(FanName::AllChows, 1)]);
            assert_eq!(*winner, Seat::North);
            assert_eq!(*total, 1);
        } else {
            panic!("expected a terminal win");
        }
    }
}
