//! The authoritative board state (FR-B1) and its debug invariants
//! (FR-B2, FR-E2).
//!
//! [`GameState`] is everything a hand holds: the rules, the winds, the
//! four players (concealed hand, exposed melds, exposed flowers,
//! score), the wall, the four rivers, the current [`Phase`], the open
//! claims phase's bookkeeping ([`Claims`], T4.1.1) and the open
//! rob-kong phase's bookkeeping ([`RobKong`], T4.2.1), and the
//! bookkeeping the turn loop, the boat rule, and the win-condition
//! flags need (lap counter, passed-win kinds, monotonic step sequence,
//! last draw and its replacement kind, dealer-discard count). The engine
//! ([`Engine`](crate::engine::Engine)) is the only writer; `state()`
//! exposes it read-only, server-side only.
//!
//! ## Invariants (debug, at every transition — FR-B2/FR-E2)
//!
//! `GameState::debug_assert_invariants` runs after every transition
//! and panics (debug builds) on any violation. Violations are engine
//! bugs, not player errors (FR-E2): client input that would break an
//! invariant is rejected with a [`CommandError`](crate::engine::CommandError)
//! before it reaches the state, and the state is never mutated on a
//! rejected command.
//!
//! The checked invariants, named in
//! `GameState::invariant_violations`:
//!
//! - **tile conservation** (FR-B2): wall (live + dead) + hands +
//!   rivers + meld tiles + exposed flowers = 144 (+ one per extra
//!   winner in a multi-winner ron, T4.1.1, + one while an added
//!   kong's fourth tile is pending in the rob phase — it is in no
//!   hand, river, meld, or wall, T4.2.1 part 2, and + one at a
//!   terminal rob of a **concealed** kong — the konger's four tiles
//!   stay in its hand, so the robbed kind is duplicated in the
//!   konger's hand and each winner's, T4.2.1 part 3b);
//! - **concealed hand sizes** (FR-B2, Conventions): each seat holds
//!   `13 − 3 × (#melds)` concealed tiles, plus one more if it holds a
//!   drawn tile — the in-turn seat with a draw (a `Deal`/`Head`/`Tail`
//!   source, or a `last_draw` recorded for it) or the winner /
//!   false-winner in a terminal phase. This check also enforces the
//!   "exactly one in-turn seat outside a terminal phase" invariant:
//!   the [`Phase`] enum is structurally single-in-turn, and only the
//!   phase's in-turn seat may hold the 14th tile — a second seat with
//!   14 tiles trips this check;
//! - **wall pointers monotone** (Conventions): the head pointer has
//!   only advanced from 0 (never past the live/dead boundary), the
//!   tail pointer has only retreated from 143 (never below the dead
//!   wall), and the streams never crossed;
//! - **phase/draw consistency**: the deal turn (`InTurn { source:
//!   Deal }`) happens before any draw — `last_draw` must still be
//!   `None`;
//! - **draw/turn consistency** (T4.1.1): an `InTurn` turn entered by
//!   a draw (`Head`/`Tail`) matches the seat and stream of the
//!   recorded `last_draw`;
//! - **final-discard flag** (FR-K6, T4.1.1): `pending_last_discard`
//!   is set only while the live wall is empty;
//! - **first-dealer-discard flag** (FR-V4, T4.1.1): while
//!   `first_dealer_discard_seen` is set, the dealer's river is
//!   non-empty (a claim that removes the last dealer discard from the
//!   river clears the flag);
//! - **claims consistency** (T4.1.1): the [`Claims`] record exists
//!   exactly while the phase is `ClaimsOpen`, the discard under claim
//!   is in the discarder's river, and every seat that answered (or
//!   holds a pending claim) was eligible;
//! - **rob-kong consistency** (T4.2.1): the [`RobKong`] record exists
//!   exactly while the phase is `RobKongClaims`, and the konger has
//!   not answered (the konger's `Pass` is rejected with
//!   [`CommandError::ClaimUnavailable`](crate::engine::CommandError::ClaimUnavailable)
//!   — it is not a claimant; the other seats' `Pass`es and `Win`s
//!   are checked against the stored rob-win eligibility, part 3).
//!   While an **added** kong's phase is open (T4.2.1 part 2), the
//!   konger holds no copy of the pending kind — the kind's four
//!   copies are the exposed pung's three plus the pending fourth, so
//!   a copy in the hand is corruption. A **concealed** kong's four
//!   tiles stay in the konger's hand throughout the phase (part 1's
//!   bookkeeping), so no such check applies to it.
//!
//! Each invariant has a unit test that trips it on a crafted corrupt
//! state (FR-E2; the `tests` module: `conservation_trips_when_a_tile_vanishes`,
//! `a_second_seat_with_14_tiles_trips_hand_sizes` — which is also the
//! single-in-turn trip (the second seat's 14th tile is the violation),
//! `wall_pointer_corruption_trips`, `deal_turn_with_a_recorded_draw_trips`,
//! `head_tail_turn_without_its_draw_trips`,
//! `last_discard_flag_trips_with_a_live_wall`,
//! `first_dealer_discard_flag_trips_with_an_empty_dealer_river`,
//! `claims_corruption_trips`, `rob_kong_corruption_trips`;
//! the added-kong pending-tile direction is pinned inside
//! `added_kong_pending_tile_is_bookkept_while_the_rob_phase_is_open`),
//! and the sim (`examples/sim.rs`, T6.2.1) re-checks them on every
//! transition of 1000 random games.

use std::collections::BTreeSet;
use std::fmt;

use crate::command::Command;
use crate::hand::{Hand, Seat};
use crate::meld::Meld;
use crate::phase::{Outcome, Phase, TurnSource};
use crate::rules::Ruleset;
use crate::scoring::payout::Points;
use crate::tile::{Flower, TileId, TileKind, kind_index};
use crate::wall::Wall;

/// One player's slice of the board (FR-B1), indexed by seat index
/// ([`Seat::index`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    /// The concealed hand (a multiset of non-flower kinds).
    pub hand: Hand,
    /// The exposed melds, in completion order — the order the
    /// liability (FR-N2) and concealed-hand checks walk (the `meld`
    /// module docs).
    pub melds: Vec<Meld>,
    /// The exposed flowers, in the order they were exposed.
    pub flowers: Vec<Flower>,
    /// The player's score in quarter points (FR-B1; the match layer
    /// accumulates across hands, T5.1.1).
    pub score: Points,
}

impl Player {
    /// An empty player: no tiles, no melds, zero score.
    pub(crate) fn new(score: Points) -> Self {
        Self {
            hand: Hand::new(),
            melds: Vec::new(),
            flowers: Vec::new(),
            score,
        }
    }

    /// The physical tiles held by the player's exposed melds: 3 per
    /// chow or pung, 4 per kong (the kong's fourth tile — a
    /// replacement or robbed tile — lives outside the canonical 14,
    /// T2.1.1).
    pub(crate) fn meld_tile_count(&self) -> usize {
        self.melds
            .iter()
            .map(|m| match m.kind {
                crate::meld::MeldKind::Chow(_) | crate::meld::MeldKind::Pung => 3,
                crate::meld::MeldKind::Kong { .. } => 4,
            })
            .sum()
    }
}

/// What one seat may claim on the discard under claim (T4.1.1) — the
/// per-seat eligibility stored with the open claims phase, driving
/// [`Observation::my_claims`](crate::observation::Observation::my_claims)
/// and validating the claim commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatClaims {
    /// A ron is available (FR-C6): the seat's hand plus the discard
    /// forms a winning shape at the ruleset's minimum faan, and the
    /// boat rule (FR-P5, D6) does not block the discard kind for this
    /// seat in the current lap. (`ron_would_win && !blocked`.)
    pub ron: bool,
    /// The seat's hand plus the discard is a winning shape reaching
    /// the minimum faan, ignoring the boat rule (FR-C6 shape check).
    /// True ⇒ the seat rons (`ron`) or is blocked by the boat rule
    /// (`ron && !ron_would_win` is impossible; the block is
    /// `ron_would_win && !ron`). A `Win` command from a blocked seat
    /// is [`CommandError::BoatRuleBlocked`](crate::engine::CommandError::BoatRuleBlocked),
    /// not `ClaimUnavailable`.
    pub ron_would_win: bool,
    /// An open kong is available (FR-C3): a triplet of the discard
    /// kind in the concealed hand (four is still eligible) and no
    /// exposed pung of that kind. At most one seat can ever be
    /// kong-eligible: the triplet plus the claimed discard exhausts
    /// the kind's four copies.
    pub kong: bool,
    /// A pung is available (FR-C5): a pair of the discard kind in the
    /// concealed hand.
    pub pung: bool,
    /// The distinct chow runs the seat may claim (FR-C4), in
    /// ascending run order (the first run's lowest rank first) —
    /// empty when the seat is not the discarder's left or holds no
    /// window.
    pub chow_runs: Vec<[TileKind; 3]>,
}

impl SeatClaims {
    /// No claim available (an ineligible seat).
    pub const fn none() -> Self {
        Self {
            ron: false,
            ron_would_win: false,
            kong: false,
            pung: false,
            chow_runs: Vec::new(),
        }
    }

    /// Whether the seat may claim at all (a [`Command::Pass`]
    /// is available too, FR-C7).
    pub fn any(&self) -> bool {
        self.ron || self.kong || self.pung || !self.chow_runs.is_empty()
    }
}

/// The open claims phase's bookkeeping (T4.1.1, FR-P1): who may claim
/// the discard under claim, which eligible seats have answered, and
/// the pending claim each seat recorded. The discard itself and its
/// discarder live on [`Phase::ClaimsOpen`]. Stored in
/// [`GameState::claims`] — `Some` exactly while the phase is
/// `ClaimsOpen`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claims {
    /// Per seat, what the seat may claim.
    pub eligible: [SeatClaims; 4],
    /// Per seat, whether the seat has answered (a claim or a pass — a
    /// seat answers at most once; a later command from an answered
    /// seat is `WrongPhase`).
    pub answered: [bool; 4],
    /// Per seat, the claim command the seat recorded (a pass records
    /// nothing here). At resolution, a pending kong beats a pending
    /// pung, which beats a pending chow (FR-P2: win > kong > pung >
    /// chow).
    pub pending: [Option<Command>; 4],
}

/// The bookkeeping for an open rob-kong phase (T4.2.1, FR-K3). Lives
/// in [`GameState`] exactly while the phase is
/// [`Phase::RobKongClaims`] (the
/// rob-kong-consistency invariant); the engine creates it when an
/// in-turn kong is declared (part 1: the concealed kong under
/// `Ruleset::orphans_may_rob_concealed_kong`; part 2: the added kong,
/// whose phase is always open — the flag does not gate it) and drops
/// it when the phase resolves (every non-konger seat has passed).
/// Which kong is pending — a concealed kong's four-in-hand or an
/// added kong's fourth tile — lives on the phase itself
/// ([`Phase::RobKongClaims::added`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RobKong {
    /// `true` for a seat that has answered the rob claim (a `Pass`,
    /// or a rob `Win`, which resolves the hand immediately, D7).
    /// Only the three non-konger seats may answer — the konger's
    /// `Pass` is `ClaimUnavailable` (it is not a claimant), and the
    /// rob-kong-consistency invariant rejects a corrupted record in
    /// which the konger has.
    pub answered: [bool; 4],
    /// `true` for a seat eligible to win on the kong (FR-K3): for an
    /// **added** kong, the seat's 13-tile hand plus the pending fourth
    /// tile is a winning shape at the minimum faan (computed at the
    /// declaration, no boat rule — the robbed tile is a kong tile, not
    /// a discard); for a **concealed** kong, the orphans-only shape
    /// (FR-K4): the seat's 13-tile hand
    /// plus the kong's tile forms the **thirteen orphans** — a
    /// standard winning shape does not qualify, and no minimum-fan
    /// check applies (a 13-orphans win is 13 faan, above any valid
    /// minimum). A `Win` from a non-eligible seat (either kong kind)
    /// is
    /// [`CommandError::ClaimUnavailable`](crate::engine::CommandError::ClaimUnavailable).
    pub eligible: [bool; 4],
}

impl Claims {
    /// Whether any seat may claim the discard (the phase waits for
    /// answers only when this is true — a discard no seat may claim
    /// resolves within the discard's step).
    pub fn any_eligible(&self) -> bool {
        self.eligible.iter().any(SeatClaims::any)
    }

    /// Whether every eligible seat has answered (ineligible seats
    /// never answer) — the collection is complete and the phase can
    /// resolve (FR-P1).
    pub fn all_answered(&self) -> bool {
        self.answered
            .iter()
            .enumerate()
            .all(|(i, &answered)| answered || !self.eligible[i].any())
    }
}

/// The complete authoritative state of one hand (FR-B1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameState {
    /// The house rules in force for the hand (FR-R1).
    pub rules: Ruleset,
    /// The prevailing wind of the round (FR-M3).
    pub round_wind: crate::tile::Honor,
    /// The dealer of the hand (FR-D1; drives the deal, the turn
    /// order, lap counting, and the heavenly/earthly detection).
    pub dealer: Seat,
    /// The four players, seat-indexed (FR-B1).
    pub players: [Player; 4],
    /// The wall with its draw pointers (FR-B1).
    pub wall: Wall,
    /// Each player's discard river, in discard order (FR-B1, FR-L3).
    pub discards: [Vec<TileId>; 4],
    /// The current phase (FR-B1: the phase and in-turn seat).
    pub phase: Phase,
    /// The go-round (一巡) counter for the boat rule (FR-P5). Starts
    /// at 0; incremented when the turn laps back to the dealer (the
    /// discard transition's auto-advance), which also clears
    /// [`GameState::passed_wins`].
    pub lap: u8,
    /// Per seat, the tile kinds the seat passed on as a winning
    /// discard in the current lap (the boat rule, FR-P5, D6: kind
    /// based — it blocks a repeat ron of the same kind only). Populated
    /// by the claims phase (T4.1.1); cleared on each lap increment.
    pub passed_wins: [BTreeSet<TileKind>; 4],
    /// The monotonic step counter (FR-B4): every engine step
    /// (`begin_hand` and each successful command) increments it by one
    /// and every event it emits carries it. Starts at 1 after the
    /// deal (the deal is step 1).
    pub seq: u64,
    /// Whether the next unclaimed discard is the final discard of the
    /// hand (the live wall is empty): a win on it scores the
    /// last-catch fan (FR-K6). Set by the discard transition when the
    /// live wall is empty.
    pub pending_last_discard: bool,
    /// The dealer's river is non-empty — the dealer has discarded at
    /// least once and at least one of its discards is still in the
    /// river (FR-V4 earthly-hand detection; set by the discard
    /// transition, cleared by the claims resolution that removes the
    /// last dealer discard from the river, T4.1.1).
    pub first_dealer_discard_seen: bool,
    /// The discards the dealer has made this hand (claimed discards
    /// count — they were discarded, T4.1.1). The earthly-hand fact
    /// (FR-V4) is that the discard under claim is the dealer's first —
    /// `dealer_discards == 1` while that discard is in the river or
    /// under claim.
    pub dealer_discards: u8,
    /// The most recent draw: which seat drew and from which stream.
    /// `None` straight after the deal (the deal is not a draw); set
    /// by the turn loop's head/tail draws and read by the
    /// win-condition flags (T3.2.3).
    pub last_draw: Option<(Seat, TurnSource)>,
    /// Whether the most recent tail draw was a kong replacement
    /// (false: a flower replacement). Set by the open-kong
    /// resolution's replacement draw and cleared by the flower
    /// replacement draws (T4.1.1 part 2, D2: `TurnSource::Tail`
    /// stays the unified replacement source — the win-condition flags
    /// and, later, the double-kong fact (T4.2.1) read this field
    /// instead). Only meaningful while `last_draw` is a tail draw; a
    /// flower replacement always clears it.
    pub last_tail_draw_was_kong: bool,
    /// FR-K5 (T4.2.1): per seat, the tile kind that arrived as that
    /// seat's most recent kong-replacement draw, if any (the open-kong
    /// replacement and the added-kong replacement both set it; a
    /// flower replacement does not — it is a replacement draw, not a
    /// kong replacement). This is the provenance the double-kong fact
    /// is judged by: the fourth tile of an added kong is the kong's
    /// *own* replacement exactly when this field equals the kong's
    /// kind at the declaration. Cleared for the seat when the tracked
    /// kind leaves its hand (by discard or by any kong of that kind),
    /// so a later same-kind added kong on a head turn scores
    /// `WinOnKong`, not `KongOnKong`. `None` straight after the deal.
    ///
    /// **Single-slot boundary** (principal review N7): each seat
    /// tracks only one replacement kind — if a seat holds a copy of
    /// kind `A` from a replacement, then draws a replacement of a
    /// different kind `B`, and later declares an added kong of `A`,
    /// the slot holds `B` and the kong scores `WinOnKong` instead of
    /// `KongOnKong` (a rare two-kong interleave; the per-kind
    /// provenance refinement is the registered follow-up task).
    pub last_kong_replacement: [Option<TileKind>; 4],
    /// The open claims phase's bookkeeping (T4.1.1, FR-P1): `Some`
    /// exactly while the phase is [`Phase::ClaimsOpen`].
    pub claims: Option<Claims>,
    /// The open rob-kong phase's bookkeeping (T4.2.1, FR-K3): `Some`
    /// exactly while the phase is [`Phase::RobKongClaims`].
    pub rob_kong: Option<RobKong>,
    /// FR-K5 (T4.2.1 part 2): a double kong (kong-on-kong) is
    /// pending — the most recent added kong's fourth tile is the
    /// konger's own kong replacement (its provenance is a kong
    /// replacement draw, checked against
    /// [`GameState::last_kong_replacement`] at the declaration), and
    /// that replacement turn has neither been won nor discarded yet.
    /// Set at the added-kong declaration when the provenance matches
    /// (a concealed kong never sets it — the double kong is scoped to
    /// added kongs only, FR-K5), read by the tsumo path (a tsumo on
    /// the added kong's replacement then scores `KongOnKong` instead
    /// of `WinOnKong`), and cleared on the konger's next non-kong
    /// transition (its discard).
    pub double_kong_pending: bool,
    /// FR-K4 (T4.2.1 part 3b): the terminal win was a rob of a
    /// **concealed** kong — `Some(konger)` names the seat whose kong
    /// was robbed, `None` otherwise. A concealed kong's four tiles
    /// never leave the konger's hand (part 1's bookkeeping — the kong
    /// forms only on the pass-all resolution, and a rob win ends the
    /// hand first), so at the terminal the robbed kind is duplicated:
    /// it sits in the konger's hand AND in each winner's completed
    /// hand. The invariants read this field: the signed tile-
    /// conservation formula counts one extra copy (the konger's copy
    /// is the "original", every winner's copy is a duplication — the
    /// same pattern as a multi-winner ron's winning tile, one more),
    /// and the concealed-size check lets the konger hold its pre-kong
    /// 14-tile hand. Set by the rob resolution exactly when the robbed
    /// kong is concealed; `None` for a normal ron, a tsumo, a draw, or
    /// a rob of an added kong (whose pending tile is counted like a
    /// ron's winning tile).
    pub concealed_rob_konger: Option<Seat>,
}

/// An invariant the engine's state must satisfy (FR-E2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InvariantViolation {
    /// Tile conservation (FR-B2) is broken: the tiles do not sum to
    /// 144.
    TileConservation,
    /// A concealed hand size is wrong (FR-B2, Conventions) — includes
    /// a second seat holding the 14th tile outside its in-turn phase.
    ConcealedHandSize,
    /// A wall pointer is out of its monotone range or the streams
    /// crossed (Conventions).
    WallPointers,
    /// The phase and the draw record contradict (the deal turn with a
    /// recorded draw).
    PhaseDrawConsistency,
    /// An `InTurn` turn entered by a draw (`Head`/`Tail`) without the
    /// matching `last_draw` record (the draw/turn consistency,
    /// T4.1.1).
    HeadTailDrawConsistency,
    /// `pending_last_discard` is set while the live wall is not empty
    /// (the final-discard flag, FR-K6).
    LastDiscardFlag,
    /// `first_dealer_discard_seen` is set while the dealer's river is
    /// empty (the claims resolution clears it when it removes the
    /// last dealer discard from the river, T4.1.1).
    FirstDealerDiscardFlag,
    /// The claims phase's bookkeeping contradicts the state: the
    /// [`Claims`] record exists outside `ClaimsOpen` (or is missing
    /// in it), the discard under claim is not in the discarder's
    /// river, or a seat that answered (or holds a pending claim) was
    /// not eligible (T4.1.1).
    ClaimsConsistency,
    /// The rob-kong phase's bookkeeping contradicts the state: the
    /// [`RobKong`] record exists outside `RobKongClaims` (or is
    /// missing in it), the konger has answered (it is not a
    /// claimant), or an added kong's pending fourth tile is in the
    /// konger's hand (it left the hand at the declaration,
    /// T4.2.1 part 2).
    RobKongConsistency,
}

impl fmt::Display for InvariantViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TileConservation => {
                "tile conservation: wall + hands + rivers + melds + flowers != 144"
            }
            Self::ConcealedHandSize => {
                "concealed hand size: a seat holds the wrong number of tiles"
            }
            Self::WallPointers => "wall pointers: out of monotone range or streams crossed",
            Self::PhaseDrawConsistency => {
                "phase/draw consistency: the deal turn has a recorded draw"
            }
            Self::HeadTailDrawConsistency => {
                "draw/turn consistency: a Head/Tail turn has no matching recorded draw"
            }
            Self::LastDiscardFlag => "final-discard flag set with a non-empty live wall",
            Self::FirstDealerDiscardFlag => {
                "first-dealer-discard flag set with an empty dealer river"
            }
            Self::ClaimsConsistency => "claims bookkeeping contradicts the phase or the rivers",
            Self::RobKongConsistency => {
                "rob-kong bookkeeping contradicts the phase, the konger answered, or the added kong's pending tile is in the hand"
            }
        })
    }
}

impl GameState {
    /// The number of concealed tiles the seat is expected to hold in
    /// a healthy state: `13 − 3 × (#melds)`, plus one if the seat
    /// holds a drawn tile — the in-turn seat with a `Deal`/`Head`/
    /// `Tail` source (the latter only once the draw is recorded in
    /// `last_draw`) or the winner/false-winner in a terminal phase
    /// (Conventions: 13; 14 in-turn with a draw, or 14 in the
    /// winning terminal; a kong's fourth tile is outside the
    /// canonical 14, T2.1.1).
    fn expected_concealed(&self, seat: Seat) -> usize {
        let holds_drawn_tile = match &self.phase {
            Phase::InTurn {
                seat: in_turn,
                source,
            } => {
                if *in_turn != seat {
                    false
                } else {
                    match source {
                        TurnSource::Deal => true,
                        TurnSource::Head | TurnSource::Tail => {
                            matches!(self.last_draw, Some((s, _)) if s == seat)
                        }
                        // The claimant's two tiles left the hand for the
                        // claimed meld and it must discard without
                        // drawing: one tile over the steady state
                        // (T4.1.1).
                        TurnSource::Claim => true,
                    }
                }
            }
            // The discard under claim is in the river, not a hand: no
            // seat holds a drawn tile (T4.1.1).
            Phase::ClaimsOpen { .. } => false,
            // A concealed kong (`added: false`, part 1): the konger's
            // four kong tiles are still in its hand (the meld forms
            // only when the phase resolves), so it holds its pre-kong
            // 14-tile turn — like the discarder while a discard is
            // under claim. An added kong (`added: true`, part 2): the
            // fourth tile already left the hand at the declaration
            // (it is pending in the phase), and the exposed pung is
            // already a meld, so the konger holds its steady-state
            // count.
            Phase::RobKongClaims { konger, added, .. } => seat == *konger && !added,
            Phase::Terminal(outcome) => match outcome {
                Outcome::Win { winners, .. } => {
                    winners.iter().any(|w| w.winner == seat)
                        // A rob of a concealed kong (T4.2.1 part 3b,
                        // FR-K4): the konger's four kong tiles never
                        // left its hand, so it holds its pre-kong
                        // 14-tile hand at the terminal, like a winner.
                        || Some(seat) == self.concealed_rob_konger
                }
                Outcome::FalseWin { by, .. } => *by == seat,
                Outcome::Draw => false,
            },
        };
        13 + usize::from(holds_drawn_tile) - 3 * self.players[seat.index()].melds.len()
    }

    /// Every invariant the state violates, empty when it is healthy
    /// (FR-B2, FR-E2). See the module docs for the checked invariants
    /// and the single-in-turn note.
    ///
    /// `pub(crate)`: the engine calls [`debug_assert_invariants`](Self::debug_assert_invariants)
    /// at the end of every transition, and the FR-E2 unit tests call
    /// this directly to assert which invariant a crafted corrupt state
    /// trips.
    pub(crate) fn invariant_violations(&self) -> Vec<InvariantViolation> {
        let mut out = Vec::new();

        // Tile conservation (FR-B2). A multi-winner ron duplicates the
        // single winning tile (one per winner), so the total is
        // `144 + (winners - 1)` for a terminal win with more than one
        // winner (T4.1.1).
        let mut total = self.wall.live_remaining() + self.wall.dead_remaining();
        for seat in 0..4 {
            let player = &self.players[seat];
            total += player.hand.len() + player.meld_tile_count() + player.flowers.len();
            total += self.discards[seat].len();
        }
        // Signed: a multi-winner ron duplicates the winning tile
        // (one per extra winner), while an added kong's pending
        // fourth tile is in no hand, river, meld, or wall (T4.2.1
        // part 2) — one short.
        let mut extra = 0i32;
        if let Phase::Terminal(Outcome::Win { winners, .. }) = &self.phase {
            extra += winners.len() as i32 - 1; // at most four winners
            // A rob of a concealed kong (T4.2.1 part 3b, FR-K4) keeps
            // the konger's four kong tiles in its hand, so the robbed
            // kind is duplicated once per winner (the konger's copy is
            // the "original") — one more than a multi-winner ron's
            // winning tile.
            if self.concealed_rob_konger.is_some() {
                extra += 1;
            }
        }
        if let Phase::RobKongClaims { added: true, .. } = &self.phase {
            extra -= 1;
        }
        if total as i32 != 144 + extra {
            out.push(InvariantViolation::TileConservation);
        }

        // Concealed hand sizes (also enforces single-in-turn — see the
        // module docs).
        let mut bad_sizes = false;
        for seat_idx in 0..4 {
            let seat = Seat::from_index(seat_idx).expect("seat index is in 0..4");
            if self.players[seat_idx].hand.len() != self.expected_concealed(seat) {
                bad_sizes = true;
            }
        }
        if bad_sizes {
            out.push(InvariantViolation::ConcealedHandSize);
        }

        // Wall pointers monotone: head only advances 0 → the
        // live/dead boundary, tail only retreats 143 → one below the
        // dead wall, and the streams never cross (the undrawn range
        // `[head, tail]` is contiguous or empty).
        let live_end = 144 - self.wall.dead;
        let pointers_ok = self.wall.head <= live_end
            && self.wall.tail <= 143
            && self.wall.tail + 1 >= self.wall.dead
            && self.wall.head <= self.wall.tail + 1;
        if !pointers_ok {
            out.push(InvariantViolation::WallPointers);
        }

        // Phase/draw consistency: the deal turn precedes every draw.
        let phase_draw_bad = matches!(
            &self.phase,
            Phase::InTurn {
                source: TurnSource::Deal,
                ..
            }
        ) && self.last_draw.is_some();
        if phase_draw_bad {
            out.push(InvariantViolation::PhaseDrawConsistency);
        }

        // Draw/turn consistency (T4.1.1): a Head/Tail turn is the
        // seat of the recorded draw, from the recorded stream.
        let head_tail_bad = match &self.phase {
            Phase::InTurn { seat, source } => {
                matches!(source, TurnSource::Head | TurnSource::Tail)
                    && self.last_draw != Some((*seat, *source))
            }
            _ => false,
        };
        if head_tail_bad {
            out.push(InvariantViolation::HeadTailDrawConsistency);
        }

        // Final-discard flag (FR-K6): set only when the live wall is
        // empty (the discard transition sets it exactly then).
        if self.pending_last_discard && self.wall.live_remaining() != 0 {
            out.push(InvariantViolation::LastDiscardFlag);
        }

        // First-dealer-discard flag (FR-V4): the dealer's river is
        // non-empty (a claim that removes the last dealer discard
        // from the river clears the flag — T4.1.1).
        if self.first_dealer_discard_seen && self.discards[self.dealer.index()].is_empty() {
            out.push(InvariantViolation::FirstDealerDiscardFlag);
        }

        // Claims consistency (T4.1.1): the record accompanies the
        // phase, the discard under claim is in the discarder's river,
        // and every seat that answered (or holds a pending claim) was
        // eligible.
        let claims_bad = match &self.phase {
            Phase::ClaimsOpen { discard, from } => match &self.claims {
                Some(claims) => {
                    !self.discards[from.index()].contains(discard)
                        || (0..4).any(|i| {
                            (claims.answered[i] || claims.pending[i].is_some())
                                && !claims.eligible[i].any()
                        })
                }
                None => true,
            },
            _ => self.claims.is_some(),
        };
        if claims_bad {
            out.push(InvariantViolation::ClaimsConsistency);
        }

        // Rob-kong consistency (T4.2.1): the record accompanies the
        // phase, the konger has not answered (it is not a claimant —
        // its `Pass` is rejected `ClaimUnavailable`, so a record in
        // which it has is a corruption), and an added kong's pending
        // fourth tile is not in the konger's hand (part 2: the
        // declaration removed it — the kind's four copies are the
        // exposed pung's three plus the pending fourth).
        let rob_kong_bad = match &self.phase {
            Phase::RobKongClaims {
                tile,
                konger,
                added,
            } => match &self.rob_kong {
                Some(rob) => {
                    rob.answered[konger.index()]
                        || rob.eligible[konger.index()]
                        || (*added && self.players[konger.index()].hand.get(tile.kind()) > 0)
                }
                None => true,
            },
            _ => self.rob_kong.is_some(),
        };
        if rob_kong_bad {
            out.push(InvariantViolation::RobKongConsistency);
        }

        out
    }

    /// Assert every invariant (FR-B2, FR-E2), at the end of every
    /// transition (the `engine` module calls this). Debug builds panic
    /// with the violated invariants named; release builds no-op —
    /// violations are engine bugs, never client errors.
    pub(crate) fn debug_assert_invariants(&self) {
        let violations = self.invariant_violations();
        debug_assert!(violations.is_empty(), "invariant violation: {violations:?}");
    }

    /// The tile ID the seat's next discard of `kind` is recorded with:
    /// the smallest canonical ID of the kind not already in the seat's
    /// river. The four copies of a kind are interchangeable (nothing
    /// in the rules or the scoring distinguishes them), so the river
    /// stores the canonical kind encoding; per-owner uniqueness keeps
    /// the river a deterministic, ID-distinct sequence.
    pub(crate) fn river_tile_id(river: &[TileId], kind: TileKind) -> TileId {
        let base = kind_index(kind) as u16 * 4;
        let used = river.iter().filter(|id| id.kind() == kind).count() as u16;
        TileId(base + used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deal::deal;
    use crate::meld::MeldKind;
    use crate::phase::Winner;
    use crate::tile::TileId;
    use crate::tile::TileKind;

    /// A healthy state straight after the deal of a labeled wall,
    /// dealer East — the shape [`Engine::begin_hand`] produces.
    fn valid_state() -> GameState {
        let mut wall =
            Wall::new(TileId::all(), 14).expect("canonical order is a valid permutation");
        let result = deal(&mut wall, Seat::East);
        let players: [Player; 4] = [0, 1, 2, 3].map(|i| {
            let mut player = Player::new(Points::new(0));
            player.hand = result.hands[i];
            player.flowers = result.flowers[i].clone();
            player
        });
        GameState {
            rules: Ruleset::default(),
            round_wind: crate::tile::Honor::East,
            dealer: Seat::East,
            players,
            wall,
            discards: std::array::from_fn(|_| Vec::new()),
            phase: Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Deal,
            },
            lap: 0,
            passed_wins: std::array::from_fn(|_| BTreeSet::new()),
            seq: 1,
            pending_last_discard: false,
            first_dealer_discard_seen: false,
            dealer_discards: 0,
            last_draw: None,
            last_tail_draw_was_kong: false,
            last_kong_replacement: [None, None, None, None],
            claims: None,
            rob_kong: None,
            double_kong_pending: false,
            concealed_rob_konger: None,
        }
    }

    /// A kind East holds and South does not (the T3.1.1 fixture: East
    /// 1d/5d/9d/4s/5s, South 2d/6d/1s/4s) — used to move a tile
    /// between hands.
    fn east_kind() -> TileKind {
        "1d".parse().expect("a tile name")
    }

    #[test]
    fn a_freshly_dealt_state_is_healthy() {
        let state = valid_state();
        assert_eq!(
            state.invariant_violations(),
            Vec::<InvariantViolation>::new()
        );
        state.debug_assert_invariants();
    }

    /// FR-E2 trip test: tile conservation — a tile vanishes from a
    /// hand (143 tiles total).
    #[test]
    fn conservation_trips_when_a_tile_vanishes() {
        let mut state = valid_state();
        state.players[0]
            .hand
            .remove(east_kind())
            .expect("the tile is in East's hand");
        let violations = state.invariant_violations();
        assert!(
            violations.contains(&InvariantViolation::TileConservation),
            "expected tile conservation to trip, got {violations:?}"
        );
        // The missing tile also breaks East's hand size.
        assert!(violations.contains(&InvariantViolation::ConcealedHandSize));
    }

    /// FR-E2 trip test: hand sizes (and the single-in-turn property) —
    /// a non-in-turn seat holds a 14th tile while conservation still
    /// holds (the tile is moved, not conjured).
    #[test]
    fn a_second_seat_with_14_tiles_trips_hand_sizes() {
        let mut state = valid_state();
        // Move one 1d from East (14 → 13) to South (13 → 14): the
        // total stays 144, but South is not in turn.
        state.players[0]
            .hand
            .remove(east_kind())
            .expect("East holds 1d");
        state.players[1]
            .hand
            .add(east_kind())
            .expect("the hand accepts a non-flower");
        let violations = state.invariant_violations();
        assert!(
            violations.contains(&InvariantViolation::ConcealedHandSize),
            "expected hand sizes to trip, got {violations:?}"
        );
        assert!(
            !violations.contains(&InvariantViolation::TileConservation),
            "conservation must still hold: {violations:?}"
        );
    }

    /// FR-E2 trip test: wall pointers — the head past the live/dead
    /// boundary, the streams crossed, and the tail below the dead
    /// wall. (Pointer corruptions change the undrawn-tile count, so
    /// conservation trips alongside — assert the pointer check
    /// specifically.)
    #[test]
    fn wall_pointer_corruption_trips() {
        let mut state = valid_state();
        // head = 131 > live_end = 130: the head advanced past the
        // boundary it can never reach.
        state.wall.head = 131;
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::WallPointers),
            "head past the live/dead boundary must trip: {:?}",
            state.invariant_violations()
        );

        // head > tail + 1: the streams crossed.
        state.wall.head = 60;
        state.wall.tail = 50;
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::WallPointers)
        );

        // tail = 12 < dead − 1 = 13: the tail retreated below the
        // dead wall.
        state.wall.head = 0;
        state.wall.tail = 12;
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::WallPointers)
        );
    }

    /// FR-E2 trip test: phase/draw consistency — the deal turn with a
    /// recorded draw.
    #[test]
    fn deal_turn_with_a_recorded_draw_trips() {
        let mut state = valid_state();
        state.last_draw = Some((Seat::East, TurnSource::Head));
        assert_eq!(
            state.invariant_violations(),
            vec![InvariantViolation::PhaseDrawConsistency]
        );
    }

    /// FR-E2 trip test: draw/turn consistency — an `InTurn` turn
    /// entered by `Head` without (or with a mismatched) recorded draw
    /// (T4.1.1).
    #[test]
    fn head_tail_turn_without_its_draw_trips() {
        let mut state = valid_state();
        state.phase = Phase::InTurn {
            seat: Seat::South,
            source: TurnSource::Head,
        };
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::HeadTailDrawConsistency),
            "a Head turn without its recorded draw must trip: {:?}",
            state.invariant_violations()
        );

        // A mismatched draw record trips too.
        state.last_draw = Some((Seat::West, TurnSource::Head));
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::HeadTailDrawConsistency)
        );

        // The matching record clears the check.
        state.last_draw = Some((Seat::South, TurnSource::Head));
        assert!(
            !state
                .invariant_violations()
                .contains(&InvariantViolation::HeadTailDrawConsistency)
        );
    }

    /// FR-E2 trip test: the final-discard flag (FR-K6) —
    /// `pending_last_discard` set while the live wall is not empty
    /// trips; with the live wall empty (the head at the live/dead
    /// boundary) the flag is exactly what the last-discard state
    /// records, so the same corruption is healthy.
    #[test]
    fn last_discard_flag_trips_with_a_live_wall() {
        let mut state = valid_state();
        state.pending_last_discard = true;
        assert_eq!(
            state.invariant_violations(),
            vec![InvariantViolation::LastDiscardFlag]
        );

        // The flag is legitimate exactly when the live wall is empty:
        // the exhaustion state (AC-1) — 77 head draws consumed into
        // the rivers (each seat discards what it draws), 78 discards
        // total, the terminal draw.
        let all = TileId::all();
        for k in 0..78 {
            let seat = Seat::from_index(k % 4).expect("a valid seat");
            let drawn = if k > 0 { Some(all[52 + k]) } else { None };
            if let Some(tile) = drawn {
                state.players[seat.index()]
                    .hand
                    .add(tile.kind())
                    .expect("a non-flower is accepted");
            }
            let discarded = drawn.unwrap_or(TileId(0));
            state.players[seat.index()]
                .hand
                .remove(discarded.kind())
                .expect("the seat holds the discard");
            state.discards[seat.index()].push(discarded);
        }
        state.wall.head = 130;
        state.last_draw = Some((Seat::South, TurnSource::Head));
        state.phase = Phase::Terminal(Outcome::Draw);
        assert!(
            state.invariant_violations().is_empty(),
            "the flag with an empty live wall must be healthy: {:?}",
            state.invariant_violations()
        );
    }

    /// FR-E2 trip test: the first-dealer-discard flag (FR-V4) —
    /// `first_dealer_discard_seen` set while the dealer's river is
    /// empty trips; the post-discard state the flag records (the
    /// dealer's tile in his river, the next seat in turn on the
    /// recorded draw) is healthy.
    #[test]
    fn first_dealer_discard_flag_trips_with_an_empty_dealer_river() {
        let mut state = valid_state();
        state.first_dealer_discard_seen = true;
        assert_eq!(
            state.invariant_violations(),
            vec![InvariantViolation::FirstDealerDiscardFlag]
        );

        // The state the flag records: East's 1d is in his river, and
        // South drew the head tile (position 53 of the labeled wall)
        // and holds the turn on it.
        let kind = east_kind();
        state.players[0].hand.remove(kind).expect("East holds 1d");
        state.discards[Seat::East.index()].push(GameState::river_tile_id(&[], kind));
        state.players[1]
            .hand
            .add(TileId(53).kind())
            .expect("a non-flower is accepted");
        state.wall.head += 1;
        state.last_draw = Some((Seat::South, TurnSource::Head));
        state.phase = Phase::InTurn {
            seat: Seat::South,
            source: TurnSource::Head,
        };
        state.dealer_discards = 1;
        assert!(
            state.invariant_violations().is_empty(),
            "the state the flag records must be healthy: {:?}",
            state.invariant_violations()
        );
    }

    /// A [`Claims`] record with South eligible for a pung and no
    /// answers — the shape the claims trip test assembles.
    fn claims_fixture() -> Claims {
        Claims {
            eligible: [
                SeatClaims::none(),
                SeatClaims {
                    ron: false,
                    ron_would_win: false,
                    kong: true,
                    pung: true,
                    chow_runs: Vec::new(),
                },
                SeatClaims::none(),
                SeatClaims::none(),
            ],
            answered: [false; 4],
            pending: [None; 4],
        }
    }

    /// FR-E2 trip test: claims consistency — the record exists
    /// outside `ClaimsOpen`, the phase exists without the record, the
    /// discard under claim is missing from the discarder's river, and
    /// an answered seat was not eligible (T4.1.1).
    #[test]
    fn claims_corruption_trips() {
        // The record exists while the phase is not `ClaimsOpen`.
        let mut state = valid_state();
        state.claims = Some(claims_fixture());
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::ClaimsConsistency),
            "a claims record outside the claims phase must trip: {:?}",
            state.invariant_violations()
        );

        // The phase exists without the record.
        let mut state = valid_state();
        state.phase = Phase::ClaimsOpen {
            discard: TileId(0),
            from: Seat::East,
        };
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::ClaimsConsistency),
            "the claims phase without its record must trip: {:?}",
            state.invariant_violations()
        );

        // In the phase: the discard under claim is not in the
        // discarder's river.
        let mut state = valid_state();
        state.phase = Phase::ClaimsOpen {
            discard: TileId(0),
            from: Seat::East,
        };
        state.claims = Some(claims_fixture());
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::ClaimsConsistency),
            "the discard under claim must be in the discarder's river: {:?}",
            state.invariant_violations()
        );

        // The discard is in the river, but the answered seat was not
        // eligible.
        let mut state = valid_state();
        state.phase = Phase::ClaimsOpen {
            discard: TileId(0),
            from: Seat::East,
        };
        let mut claims = claims_fixture();
        claims.answered[Seat::West.index()] = true;
        state.claims = Some(claims);
        state.discards[Seat::East.index()].push(TileId(0));
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::ClaimsConsistency),
            "an answered but ineligible seat must trip: {:?}",
            state.invariant_violations()
        );
    }

    /// The expected-size formula treats the konger's in-phase kong
    /// the same as the discarder's in-claims discard: while the phase
    /// is open the concealed kong's four tiles are still in the
    /// konger's hand, so the konger holds its pre-kong 14-tile turn.
    #[test]
    fn rob_kong_phase_keeps_the_konger_at_fourteen() {
        let mut state = valid_state();
        state.phase = Phase::RobKongClaims {
            tile: TileId(0),
            konger: Seat::East,
            added: false,
        };
        state.rob_kong = Some(RobKong {
            answered: [false; 4],
            eligible: [false; 4],
        });
        assert_eq!(
            state.invariant_violations(),
            Vec::<InvariantViolation>::new(),
            "the konger still holds its 14-tile turn while the phase is open"
        );
    }

    /// FR-E2 trip test: rob-kong consistency — the record exists
    /// outside `RobKongClaims`, the phase exists without the record,
    /// and the konger has answered (T4.2.1).
    #[test]
    fn rob_kong_corruption_trips() {
        // The record exists while the phase is not `RobKongClaims`.
        let mut state = valid_state();
        state.rob_kong = Some(RobKong {
            answered: [false; 4],
            eligible: [false; 4],
        });
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::RobKongConsistency),
            "a rob-kong record outside the rob phase must trip: {:?}",
            state.invariant_violations()
        );

        // The phase exists without the record.
        let mut state = valid_state();
        state.phase = Phase::RobKongClaims {
            tile: TileId(0),
            konger: Seat::East,
            added: false,
        };
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::RobKongConsistency),
            "the rob phase without its record must trip: {:?}",
            state.invariant_violations()
        );

        // In the phase: the konger has answered.
        let mut state = valid_state();
        state.phase = Phase::RobKongClaims {
            tile: TileId(0),
            konger: Seat::East,
            added: false,
        };
        let mut rob = RobKong {
            answered: [false; 4],
            eligible: [false; 4],
        };
        rob.answered[Seat::East.index()] = true;
        state.rob_kong = Some(rob);
        assert!(
            state
                .invariant_violations()
                .contains(&InvariantViolation::RobKongConsistency),
            "the konger answering must trip: {:?}",
            state.invariant_violations()
        );
    }

    /// Part 2 (added kong) bookkeeping while the rob phase is open:
    /// the konger's exposed pung is already a meld, the fourth tile
    /// is pending (in no hand), so the konger holds its steady-state
    /// count, the tile conservation accounts for the pending tile,
    /// and a copy of the pending kind in the konger's hand is
    /// corruption.
    #[test]
    fn added_kong_pending_tile_is_bookkept_while_the_rob_phase_is_open() {
        let five_d: TileKind = "5d".parse().expect("a tile name");
        let mut state = valid_state();
        // East: an exposed 5d pung (claimed from South) plus a
        // 10-tile hand holding no 5d (the fourth 5d is pending in
        // the phase).
        state.players[Seat::East.index()].melds.push(Meld {
            kind: MeldKind::Pung,
            tile: five_d,
            source: Some(Seat::South),
        });
        let mut hand = Hand::new();
        for name in ["1d", "1d", "1d", "1d", "9d", "9d", "9d", "9d", "5s", "6s"] {
            hand.add(name.parse().expect("a tile name"))
                .expect("accepted");
        }
        state.players[Seat::East.index()].hand = hand;
        state.phase = Phase::RobKongClaims {
            tile: TileId(kind_index(five_d) as u16 * 4),
            konger: Seat::East,
            added: true,
        };
        state.rob_kong = Some(RobKong {
            answered: [false; 4],
            eligible: [false; 4],
        });
        assert_eq!(
            state.invariant_violations(),
            Vec::<InvariantViolation>::new(),
            "a healthy added-kong rob phase (the pending fourth tile
            accounted for, the pung already a meld) must be clean: {:?}",
            state.invariant_violations()
        );
        assert_eq!(
            state.expected_concealed(Seat::East),
            10,
            "the konger holds its steady-state count (13 − 3 for the
            pung meld — no +1: the fourth tile is out of the hand)"
        );

        // A copy of the pending kind in the konger's hand is
        // corruption: the kind's four copies are the pung's three
        // plus the pending fourth.
        state.players[Seat::East.index()]
            .hand
            .add(five_d)
            .expect("a non-flower is accepted");
        let violations = state.invariant_violations();
        assert!(
            violations.contains(&InvariantViolation::RobKongConsistency),
            "a pending tile in the konger's hand must trip: {:?}",
            violations
        );
        assert!(
            violations.contains(&InvariantViolation::TileConservation),
            "the duplicated tile must break conservation too: {:?}",
            violations
        );
    }

    /// The expected-size formula tracks the terminal phases: the
    /// winner (or false-winner) holds the 14th tile in a terminal
    /// state; on a draw nobody does.
    #[test]
    fn terminal_expected_sizes() {
        let mut state = valid_state();
        let base = state.expected_concealed(Seat::East);
        assert_eq!(base, 14, "the dealer in turn holds 14 after the deal");
        for seat_idx in 1..4 {
            let seat = Seat::from_index(seat_idx).expect("in 0..4");
            assert_eq!(state.expected_concealed(seat), 13);
        }

        state.phase = Phase::Terminal(Outcome::Draw);
        for seat_idx in 0..4 {
            let seat = Seat::from_index(seat_idx).expect("in 0..4");
            assert_eq!(
                state.expected_concealed(seat),
                13,
                "draw: nobody holds a drawn tile"
            );
        }

        state.phase = Phase::Terminal(Outcome::Win {
            winners: vec![Winner {
                winner: Seat::South,
                items: Vec::new(),
                total: 3,
                points: Points::new(32),
            }],
            transfers: [
                Points::new(32),
                Points::new(0),
                Points::new(-16),
                Points::new(-16),
            ],
        });
        assert_eq!(
            state.expected_concealed(Seat::South),
            14,
            "the winner holds 14"
        );
        assert_eq!(state.expected_concealed(Seat::East), 13);

        state.phase = Phase::Terminal(Outcome::FalseWin {
            by: Seat::West,
            penalty: [Points::new(0); 4],
        });
        assert_eq!(
            state.expected_concealed(Seat::West),
            14,
            "the false-winner still holds 14"
        );
    }

    /// The river ID assignment is the smallest free canonical copy per
    /// owner.
    #[test]
    fn river_ids_are_smallest_free_canonical_copies() {
        let kind: TileKind = "5d".parse().expect("a tile name");
        let base = kind_index(kind) as u16 * 4;
        assert_eq!(GameState::river_tile_id(&[], kind), TileId(base));
        let river = vec![TileId(base)];
        assert_eq!(GameState::river_tile_id(&river, kind), TileId(base + 1));
        let river = vec![TileId(base), TileId(base + 1), TileId(base + 2)];
        assert_eq!(GameState::river_tile_id(&river, kind), TileId(base + 3));
    }
}
