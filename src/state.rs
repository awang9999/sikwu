//! The authoritative board state (FR-B1) and its debug invariants
//! (FR-B2, FR-E2).
//!
//! [`GameState`] is everything a hand holds: the rules, the winds, the
//! four players (concealed hand, exposed melds, exposed flowers,
//! score), the wall, the four rivers, the current [`Phase`], and the
//! bookkeeping the turn loop, the boat rule, and the win-condition
//! flags need (lap counter, passed-win kinds, monotonic step sequence,
//! last draw). The engine ([`Engine`](crate::engine::Engine)) is the
//! only writer; `state()` exposes it read-only, server-side only.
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
//!   rivers + meld tiles + exposed flowers = 144;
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
//!   `None`.
//!
//! Each invariant has a unit test that trips it on a crafted corrupt
//! state (FR-E2; the `tests` module: `conservation_trips_when_a_tile_vanishes`,
//! `a_second_seat_with_14_tiles_trips_hand_sizes`,
//! `wall_pointer_corruption_trips`, `deal_turn_with_a_recorded_draw_trips`).

use std::collections::BTreeSet;
use std::fmt;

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
    /// discard in the current lap (the boat rule, FR-P5). Cleared on
    /// each lap increment (the claims path that populates it lands in
    /// T4.1.1).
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
    /// Whether the dealer has discarded at least once (FR-V4 earthly
    /// hand detection; the flag is consumed by the ron path, T4.1.1).
    pub first_dealer_discard_seen: bool,
    /// The most recent draw: which seat drew and from which stream.
    /// `None` straight after the deal (the deal is not a draw); set
    /// by the turn loop's head/tail draws and read by the
    /// win-condition flags (T3.2.3).
    pub last_draw: Option<(Seat, TurnSource)>,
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
                        TurnSource::Claim => false,
                    }
                }
            }
            Phase::Terminal(outcome) => match outcome {
                Outcome::Win { winner, .. } => *winner == seat,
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

        // Tile conservation (FR-B2).
        let mut total = self.wall.live_remaining() + self.wall.dead_remaining();
        for seat in 0..4 {
            let player = &self.players[seat];
            total += player.hand.len() + player.meld_tile_count() + player.flowers.len();
            total += self.discards[seat].len();
        }
        if total != 144 {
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
            last_draw: None,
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
            winner: Seat::South,
            items: Vec::new(),
            total: 3,
            points: Points::new(32),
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
