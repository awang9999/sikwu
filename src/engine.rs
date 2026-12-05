//! The engine: the command-driven state machine over a hand
//! (architecture §5–§6).
//!
//! [`Engine::begin_hand`] validates the setup (rules + wall), deals
//! via the `deal` module (53 head draws + the flower passes), and
//! enters `InTurn { dealer, Deal }`. [`Engine::apply`] validates each
//! command against (a) the current phase, (b) the sender's seat, and
//! (c) its content — failures return a [`CommandError`] and leave the
//! state untouched (FR-L5, FR-E1); successes emit their events and
//! assert the debug invariants (FR-E2). [`Engine::observe`] is the
//! only window into the state for a client (§11); [`Engine::state`]
//! is the full state, server-side only.
//!
//! ## Staging (Epic 3, T3.2.3)
//!
//! The turn loop, the tsumo win, and the claims core are complete:
//! [`Command::Discard`] runs the full transition — the river append,
//! the `pending_last_discard` flag, and the claims phase (or the
//! no-claim auto-advance: the next seat's head draw, the flower loop,
//! `TurnSource`/`last_draw` bookkeeping, the lap increment, and
//! exhaustion → `Draw`) — and [`Command::Tsumo`] scores the in-turn
//! hand through E2 (best shape → fan → minimum check) into
//! `Outcome::Win` or `Outcome::FalseWin`. Per-command status:
//!
//! | Command | Status | Lands in |
//! |---|---|---|
//! | `Discard` | **complete**: river append + claims phase (T4.1.1) or the no-claim auto-advance (head draw; flower → expose + tail replacement, repeat; head exhausted → `Terminal::Draw`), with `TurnSource` tracked per FR-C8 | — |
//! | `Tsumo` | **complete** (T3.2.3): the completed hand is scored through E2 — best shape over all decompositions and special shapes (FR-V6), `total_fan`, the `min_fan` check — valid → `Outcome::Win` (tsumo split + the liability hook), no shape or below the minimum → `Outcome::FalseWin` (FR-N1, an `Outcome`, not an error). Terminal observations reveal the winner's full concealed hand to every seat | — |
//! | `Kong` `Open` | **complete** as a claim on a discard (T4.1.1 part 2, FR-C3): eligibility (a triplet in hand, no exposed pung of the kind), priority (win > kong > pung > chow, FR-P2), and resolution (the face-up meld, the tile move out of the river, the tail replacement draw — exhaustion → `Terminal::Draw`, D1) | — |
//! | `Kong` `Concealed` | **complete** as an in-turn declaration (T4.2.1 part 1, FR-K2): legal on a `Deal`/`Head`/`Tail` turn when the seat holds all four copies of the kind (`InvalidTile` otherwise); never on a claimed turn (FR-C8, `WrongPhase`). Under the rob rule (FR-R1, default) the declaration opens the `RobKongClaims` phase — an eligible seat's `Win` (the orphans-only rob, FR-K3) resolves the hand immediately (D7); a pass-all forms the kong, with its tail replacement (exhaustion → `Terminal::Draw`, D1) — and with the rule off the kong forms immediately | — |
//! | `Kong` `Added` | **complete** as an in-turn declaration (T4.2.1 part 2, FR-K1): legal on a `Deal`/`Head`/`Tail` turn when the seat holds an exposed pung of the kind and a fourth copy in hand (`InvalidTile` otherwise); never on a claimed turn (FR-C8, `WrongPhase`). The fourth tile leaves the hand (pending in the phase) and the `RobKongClaims` phase opens — always (the rob flag does not gate it), with the rob-win eligibility computed for the three non-konger seats (T4.2.1 part 3, FR-K3): an eligible seat's `Win` resolves the hand immediately (D7 — the winner set is the eligible non-passed seats, `multiple_winners` applied exactly as to the rons, D8), scored as a ron of the kong tile with the `robbed_kong` flag (the `RobTheKong` fan) and paid by the konger per the ron payer rule (no liability, FR-N2); the pass-all upgrades the pung to the face-up kong (`source: None`) and draws the tail replacement (exhaustion → `Terminal::Draw`, D1). The double-kong fact (FR-K5) is set when the fourth tile itself came from a kong-replacement draw (tile provenance — `last_kong_replacement`, not the declaration turn), is read by the tsumo path (`KongOnKong`), and is consumed at the declaration | — |
//! | `Chow` / `Pung` / `Win` / `Pass` | **complete** as claims (T4.1.1): the collect-then-commit claims phase, the priority resolution (a ron resolves immediately, D7), the boat rule on a pass on a win (FR-P5, D6) | — |
//!
//! `begin_hand` is an associated function returning
//! `(Engine, Vec<Event>)`: an engine is **per-hand** — it is created
//! by the deal and discarded with the hand. The match layer (T5.1.1)
//! owns what survives a hand (scores, dealer, wind) and calls
//! `begin_hand` again with the next [`HandSetup`]. (The architecture
//! sketch shows `&mut self`; the per-hand shape is the cleaner reading
//! of "Match calls `Engine::begin_hand` with the next `HandSetup`.")

use std::collections::BTreeSet;

use crate::command::{Command, KongKind};
use crate::deal::{DealResult, deal};
use crate::event::{Event, EventKind};
use crate::hand::Seat;
use crate::meld::{Chow, Meld, MeldKind};
use crate::observation::{
    ClaimOption, Observation, RevealedHand, WallCounts, hand_to_ids, meld_view_for, meld_views_for,
};
use crate::phase::{Outcome, Phase, PhasePublic, TurnSource, Winner};
use crate::rules::{InvalidRuleset, Ruleset};
use crate::scoring::CompletedHand;
use crate::scoring::decompose::{SpecialShape, decompose_special};
use crate::scoring::fans::{
    BestShapeChoice, FaanContext, FaanTotal, WinFlags, WinSource, best_scoring_shape,
    meets_minimum, total_fan,
};
use crate::scoring::payout::{Points, apply_liability, payout};
use crate::scoring::penalties::{false_win_penalty, liability};
use crate::state::{Claims, GameState, Player, RobKong, SeatClaims};
use crate::tile::{Flower, Honor, NON_FLOWER_KINDS, TileId, TileKind, kind_at, kind_index};
use crate::wall::{InvalidWall, Wall, WallExhausted};

/// Head draws consumed by the deal (FR-D1): three four-tile rounds
/// (48) plus the five-tile jump block.
const DEAL_HEAD_DRAWS: usize = 53;

/// The minimum dead-wall size the engine accepts (FR-K1/FR-D2): the
/// tail stream is the flower replacement pool, and the hand's 8
/// flowers need 8 slots in it in the worst case — the proof is in
/// [`InvalidSetup::DeadWallTooSmall`].
const MIN_DEAD_WALL: usize = 8;

/// The input to a hand (architecture §6): the rules, the winds, the
/// dealer, the caller-owned wall ordering (determinism, NFR-1 — the
/// engine never shuffles), and the entering scores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandSetup {
    /// The house rules (validated before the wall, FR-R1).
    pub rules: Ruleset,
    /// The prevailing wind (FR-M3).
    pub round_wind: Honor,
    /// The dealer (FR-D1).
    pub dealer: Seat,
    /// The complete 144-tile wall ordering (a permutation of
    /// [`TileId::all`]; validated).
    pub wall: [TileId; 144],
    /// The four entering scores in quarter points, seat-indexed
    /// (FR-M1; the match layer owns them across hands, T5.1.1).
    pub scores: [Points; 4],
}

/// A hand setup the engine refuses to deal (FR-E1).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InvalidSetup {
    /// The ruleset failed [`Ruleset::validate`].
    #[error("invalid ruleset: {0}")]
    Rules(#[from] InvalidRuleset),
    /// The wall failed [`Wall::new`] (not a permutation, dead wall
    /// too large).
    #[error("invalid wall: {0}")]
    Wall(#[from] InvalidWall),
    /// The wall holds fewer than 53 live tiles (`dead_wall > 91`):
    /// the deal needs 53 head draws (FR-D1) and cannot be made. (The
    /// `wall` module allows dead walls up to 143; the deal bound is
    /// the engine's, FR-E1 — this is the error path the `deal` module
    /// documents it lacks.)
    #[error(
        "the wall holds only {live} live tiles; the deal needs {DEAL_HEAD_DRAWS} (dead wall of {dead_wall} is too large)"
    )]
    InsufficientLiveTiles {
        /// Live tiles the wall holds (`144 - dead_wall`).
        live: usize,
        /// The rejected dead-wall size.
        dead_wall: usize,
    },
    /// The dead wall is too small (`dead_wall < 8`): the tail stream
    /// is the flower replacement pool and the hand's 8 flowers need 8
    /// tail draws in the worst case — one per flower, every exposed
    /// flower replaced before play continues (FR-K1, FR-D2). Proof:
    /// with `dead ≥ 8`, the k-th tail draw of the hand (k ≤ 8)
    /// happens at `tail = 144 − k ≥ 136` while `head ≤
    /// 144 − dead ≤ 136`, so the streams never cross; and tail
    /// exhaustion (`tail < dead`) would need `k > 144 − dead ≥
    /// 53 > 8`, where `144 − dead ≥ 53` is the
    /// [`Self::InsufficientLiveTiles`] bound (`dead ≤ 91`). The
    /// `wall` module keeps supporting `dead = 0` for generic stream
    /// use; this bound is the engine's (FR-E1).
    ///
    /// Note (T4.1.1 part 2, D1): kong replacements ride the same
    /// tail stream and can legitimately exhaust it later in the hand
    /// (the 9th and later tail draws) — that is **not** an error: an
    /// exhausted tail at a kong replacement (an open kong, T4.1.1
    /// part 2; an in-turn concealed kong, T4.2.1 part 1) or a flower
    /// replacement ends the hand in an explicit
    /// `Terminal(Outcome::Draw)`, never a panic.
    #[error(
        "the dead wall of {dead_wall} is smaller than the {MIN_DEAD_WALL}-tile minimum (one slot per flower replacement)"
    )]
    DeadWallTooSmall {
        /// The rejected dead-wall size.
        dead_wall: usize,
    },
}

/// A command the engine rejected (FR-E1, FR-L5): structured, with
/// context, never a panic and never a silent ignore — and the state
/// is unchanged by a rejected command.
///
/// The variants are the full FR-E1 list; `ClaimUnavailable` and
/// `BoatRuleBlocked` are constructed by the claims and kong/rob paths
/// (T4.1.1, T4.2.1); `BelowMinimumFaan` is reserved — a below-minimum
/// ron fails the eligibility check and is rejected `ClaimUnavailable`,
/// so no path constructs it today.
///
/// Wire format (NFR-4, T6.1.1, server echo): externally tagged,
/// snake_case variant names (`"wrong_phase"`, `"not_your_turn"`, …),
/// fields as-is — stable from T6.1.1 onward (a change is a breaking
/// format change).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum CommandError {
    /// The command is not legal in the current phase (FR-E1): a claim
    /// command with no claims phase open, a `Tsumo` with no win path,
    /// any command after a terminal outcome, a `Pass` outside a
    /// claims phase.
    #[error("{by:?}: {command:?} is not legal in the current phase")]
    WrongPhase {
        /// The seat that sent the command.
        by: Seat,
        /// The rejected command.
        command: Command,
    },
    /// The command is legal for the phase but `by` is not the in-turn
    /// seat.
    #[error("{by:?}: not your turn ({in_turn:?} is in turn)")]
    NotYourTurn {
        /// The seat that sent the command.
        by: Seat,
        /// The seat that is actually in turn.
        in_turn: Seat,
    },
    /// The command's tile is not in the sender's concealed hand (a
    /// flower kind, or a kind the hand does not hold).
    #[error("{by:?}: {tile} is not in the concealed hand")]
    InvalidTile {
        /// The seat that sent the command.
        by: Seat,
        /// The offending tile kind.
        tile: TileKind,
    },
    /// A claim that the seat is not eligible to make (FR-E1): no
    /// pair/triplet in hand, a chow from the wrong side, a window
    /// that does not include the discard. Constructed with the claims
    /// path (T4.1.1).
    #[error("{by:?}: {command:?} is not an available claim")]
    ClaimUnavailable {
        /// The seat that sent the command.
        by: Seat,
        /// The rejected claim command.
        command: Command,
    },
    /// A win declaration that reaches the minimum-fan check and fails
    /// it — as a *claim* rejection (a `Tsumo` below the minimum is a
    /// false win — an `Outcome`, not an error, FR-N1). **Reserved**
    /// (FR-E1 list): the claims path folds the minimum-fan check into
    /// eligibility, so a below-minimum ron is rejected
    /// [`CommandError::ClaimUnavailable`] and no path constructs this
    /// variant today.
    #[error("{by:?}: the hand scores {total} faan, below the {min_fan} minimum")]
    BelowMinimumFaan {
        /// The seat that sent the command.
        by: Seat,
        /// The hand's total faan.
        total: u8,
        /// The ruleset's minimum.
        min_fan: u8,
    },
    /// A ron the boat rule blocks: the seat passed on this tile kind
    /// earlier in the lap (FR-P5). Constructed with the claims path
    /// (T4.1.1).
    #[error("{by:?}: the boat rule blocks a repeat win on {tile} this lap")]
    BoatRuleBlocked {
        /// The seat that sent the command.
        by: Seat,
        /// The passed-on tile kind.
        tile: TileKind,
    },
    /// A win declaration that is not even a hand: the declared seat
    /// does not hold a drawable 14-tile hand to declare on (FR-E1).
    /// Constructed with the tsumo path (T3.2.3).
    #[error("{by:?}: there is no complete hand to declare on")]
    HandNotComplete {
        /// The seat that sent the command.
        by: Seat,
    },
}

/// The engine: one authoritative, command-driven mahjong hand.
///
/// Create one with [`Engine::begin_hand`]; drive it with
/// [`Engine::apply`]; read it with [`Engine::observe`] (per seat) or
/// [`Engine::state`] (server-side).
#[derive(Debug)]
pub struct Engine {
    state: GameState,
}

impl Engine {
    /// Start a hand (FR-D1–D3): validate the rules and the wall, deal
    /// (53 head draws + the flower passes), and enter
    /// `InTurn { dealer, Deal }`.
    ///
    /// The deal is step 1: `seq` ends at 1 and the emitted events —
    /// a [`EventKind::HandStarted`] plus one [`EventKind::FlowerExposed`]
    /// per exposed flower (per seat in seat order, each seat's flowers
    /// in exposure order) — all carry seq 1.
    ///
    /// Returns the engine and the step's events.
    pub fn begin_hand(setup: HandSetup) -> Result<(Self, Vec<Event>), InvalidSetup> {
        setup.rules.validate()?;
        let mut wall = Wall::new(setup.wall, setup.rules.dead_wall)?;
        // The engine's wall bounds (FR-E1), beside the `wall`
        // module's own: the replacement pool must hold every flower
        // (see [`InvalidSetup::DeadWallTooSmall`] for the proof) and
        // the live wall must hold the deal's 53 head draws.
        if setup.rules.dead_wall < MIN_DEAD_WALL {
            return Err(InvalidSetup::DeadWallTooSmall {
                dead_wall: setup.rules.dead_wall,
            });
        }
        let live = wall.live_remaining();
        if live < DEAL_HEAD_DRAWS {
            return Err(InvalidSetup::InsufficientLiveTiles {
                live,
                dead_wall: setup.rules.dead_wall,
            });
        }

        let DealResult { hands, flowers } = deal(&mut wall, setup.dealer);

        let players: [Player; 4] = std::array::from_fn(|index| {
            let mut player = Player::new(setup.scores[index]);
            player.hand = hands[index];
            player.flowers = flowers[index].clone();
            player
        });

        let mut state = GameState {
            rules: setup.rules,
            round_wind: setup.round_wind,
            dealer: setup.dealer,
            players,
            wall,
            discards: std::array::from_fn(|_| Vec::new()),
            phase: Phase::InTurn {
                seat: setup.dealer,
                source: TurnSource::Deal,
            },
            lap: 0,
            passed_wins: std::array::from_fn(|_| std::collections::BTreeSet::new()),
            seq: 0,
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
        };

        // The deal is step 1 (FR-B4): every event it emits carries 1.
        state.seq += 1;
        let mut events = vec![Event {
            seq: state.seq,
            kind: EventKind::HandStarted {
                dealer: setup.dealer,
                round_wind: setup.round_wind,
            },
        }];
        // Flower events are emitted per seat in seat order, each
        // seat's flowers in exposure order (the deal records them
        // per seat; the exact pass interleaving across seats is not
        // recorded — the stream is output, not replay input, NFR-2).
        for seat_index in 0..4 {
            let seat = Seat::from_index(seat_index).expect("seat index is in 0..4");
            for &flower in &state.players[seat_index].flowers {
                events.push(Event {
                    seq: state.seq,
                    kind: EventKind::FlowerExposed { by: seat, flower },
                });
            }
        }

        state.debug_assert_invariants();
        Ok((Self { state }, events))
    }

    /// Apply a command (architecture §6): validate the phase, the
    /// seat, and the content; on failure return the
    /// [`CommandError`] with the state untouched (FR-L5); on success
    /// mutate, emit the step's events (seq incremented, FR-B4), and
    /// assert the invariants (FR-E2).
    pub fn apply(&mut self, cmd: Command) -> Result<Vec<Event>, CommandError> {
        let events = match &self.state.phase {
            // Any command after the hand ended is a phase error.
            Phase::Terminal(_) => {
                return Err(CommandError::WrongPhase {
                    by: cmd.by(),
                    command: cmd,
                });
            }
            Phase::InTurn { seat, source } => match cmd {
                // FR-C1: the in-turn command — always valid in turn
                // (the tile is checked against the hand in `discard`).
                Command::Discard { by, tile } => {
                    if by != *seat {
                        return Err(CommandError::NotYourTurn { by, in_turn: *seat });
                    }
                    self.discard(by, tile)?
                }
                // FR-C2: the in-turn self-drawn win — legal when the
                // turn was entered by a draw (`source` in {Deal, Head,
                // Tail}, the deal admitted for the heavenly hand).
                // A claimed turn (source `Claim`) may only discard: a
                // `Tsumo` on it is rejected `WrongPhase` (FR-C8, D5).
                // The handler scores the hand through E2 (T3.2.3):
                // a declaration that does not validate is a false win
                // — an `Outcome`, not a `CommandError` (FR-N1).
                Command::Tsumo { by } => {
                    if matches!(source, TurnSource::Claim) {
                        return Err(CommandError::WrongPhase {
                            by: cmd.by(),
                            command: cmd,
                        });
                    }
                    if by != *seat {
                        return Err(CommandError::NotYourTurn { by, in_turn: *seat });
                    }
                    self.tsumo(by)?
                }
                // FR-K2 (T4.2.1 part 1): the in-turn concealed kong —
                // legal when the turn was entered by a draw (the deal
                // admitted) and the seat holds all four copies of the
                // kind (checked in the handler, `InvalidTile`); a
                // claimed turn may not kong at all (FR-C8, D5).
                Command::Kong {
                    by,
                    kind: KongKind::Concealed,
                    tile,
                } => {
                    if matches!(source, TurnSource::Claim) {
                        return Err(CommandError::WrongPhase {
                            by: cmd.by(),
                            command: cmd,
                        });
                    }
                    if by != *seat {
                        return Err(CommandError::NotYourTurn { by, in_turn: *seat });
                    }
                    self.concealed_kong(by, tile)?
                }
                // FR-K1 (T4.2.1 part 2): the in-turn added kong —
                // legal when the turn was entered by a draw (the deal
                // admitted) and the seat holds an exposed pung of the
                // kind plus a fourth copy in hand (checked in the
                // handler, `InvalidTile`); a claimed turn may not
                // kong at all (FR-C8, D5).
                Command::Kong {
                    by,
                    kind: KongKind::Added,
                    tile,
                } => {
                    if matches!(source, TurnSource::Claim) {
                        return Err(CommandError::WrongPhase {
                            by: cmd.by(),
                            command: cmd,
                        });
                    }
                    if by != *seat {
                        return Err(CommandError::NotYourTurn { by, in_turn: *seat });
                    }
                    self.added_kong(by, tile)?
                }
                // The `Open` kong (a claim on a discard, never an
                // in-turn declaration) is rejected in turn.
                Command::Kong { .. } => {
                    return Err(CommandError::WrongPhase {
                        by: cmd.by(),
                        command: cmd,
                    });
                }
                // Claim commands with no claims phase open (a plain
                // in-turn phase): `WrongPhase`.
                Command::Chow { .. }
                | Command::Pung { .. }
                | Command::Win { .. }
                | Command::Pass { .. } => {
                    return Err(CommandError::WrongPhase {
                        by: cmd.by(),
                        command: cmd,
                    });
                }
            },
            // A discard is under claim (T4.1.1, FR-P1): the eligible
            // seats answer (a claim or a pass); the non-claim commands
            // are `WrongPhase`.
            Phase::ClaimsOpen { discard, from } => match cmd {
                Command::Win { by } => self.claim_ron(by, *discard, *from)?,
                Command::Pung { by } => self.claim_pung(by, *discard, *from)?,
                Command::Chow { by, run } => self.claim_chow(by, *discard, *from, run)?,
                Command::Pass { by } => self.claim_pass(by, *discard, *from)?,
                // FR-C3: the open-kong claim (T4.1.1 part 2) —
                // validated against the stored eligibility exactly
                // like the other claims. `Concealed`/`Added` are
                // in-turn declarations (T4.2.1), never a claim.
                Command::Kong {
                    by,
                    kind: KongKind::Open,
                    tile,
                } => self.claim_kong(by, *discard, *from, tile)?,
                _ => {
                    return Err(CommandError::WrongPhase {
                        by: cmd.by(),
                        command: cmd,
                    });
                }
            },
            // A kong is under rob claim (T4.2.1, FR-K3): each of
            // the other three seats `Pass`es, or an eligible seat's
            // rob `Win` resolves the hand immediately (D7); the
            // konger is not a claimant (its `Pass` is
            // `ClaimUnavailable`), and every other command is
            // `WrongPhase`.
            Phase::RobKongClaims {
                tile,
                konger,
                added,
            } => match cmd {
                Command::Pass { by } => self.rob_pass(by, *tile, *konger, *added)?,
                // Part 3 (added kong, FR-K3): an eligible non-konger
                // seat may win on the kong; the win resolves the hand
                // immediately (D7). A concealed kong (part 3b) and a
                // non-eligible seat are `ClaimUnavailable`.
                Command::Win { by } => self.rob_win(by, *tile, *konger, *added)?,
                _ => {
                    return Err(CommandError::WrongPhase {
                        by: cmd.by(),
                        command: cmd,
                    });
                }
            },
        };
        self.state.debug_assert_invariants();
        Ok(events)
    }

    /// The per-seat view of the game (architecture §11, FR-B3) — the
    /// only way a client sees the board. The single builder of
    /// [`Observation`]; no other seat's concealed tile kind appears
    /// in the result — with one exception, the terminal reveal: once
    /// the hand has ended in a win (or a false win), the winner's (or
    /// false-winner's) full concealed hand is public information and
    /// is carried in [`Observation::winner_hand`] for **every**
    /// seat's observation (see the `observation` module docs).
    ///
    /// `current_discard` is `Some` while a claims phase is open (the
    /// discard under claim and its discarder); `my_claims` is the
    /// observing seat's available claim commands (empty for an
    /// ineligible or already-answered seat, and in every other phase).
    pub fn observe(&self, seat: Seat) -> Observation {
        let state = &self.state;
        // The terminal reveal: after a win or a false win, each
        // winner's (or the false-winner's — the hand that declared
        // the win) full concealed hand is revealed to all seats
        // (FR-V5/§11). In every live phase and on a draw it is
        // `None`.
        let (winner_hand, winner_hands) = match &state.phase {
            Phase::Terminal(outcome) => match outcome {
                Outcome::Win { winners, .. } => {
                    let hands: Vec<RevealedHand> = winners
                        .iter()
                        .map(|w| RevealedHand {
                            winner: w.winner,
                            hand: hand_to_ids(&state.players[w.winner.index()].hand),
                            melds: state.players[w.winner.index()]
                                .melds
                                .iter()
                                .map(|m| meld_view_for(seat, w.winner, m))
                                .collect(),
                        })
                        .collect();
                    let first = hands.first().map(|h| h.hand.clone());
                    (first, Some(hands))
                }
                Outcome::FalseWin { by, .. } => {
                    let hand = hand_to_ids(&state.players[by.index()].hand);
                    let hands = vec![RevealedHand {
                        winner: *by,
                        hand: hand.clone(),
                        melds: state.players[by.index()]
                            .melds
                            .iter()
                            .map(|m| meld_view_for(seat, *by, m))
                            .collect(),
                    }];
                    (Some(hand), Some(hands))
                }
                Outcome::Draw => (None, None),
            },
            Phase::InTurn { .. } | Phase::ClaimsOpen { .. } | Phase::RobKongClaims { .. } => {
                (None, None)
            }
        };
        // The claims phase: the discard under claim (public — the
        // river is face-up) and the observing seat's available claims.
        let (current_discard, my_claims) = match &state.phase {
            Phase::ClaimsOpen { discard, from } => {
                let claims = state
                    .claims
                    .as_ref()
                    .expect("the claims phase always carries its record");
                (Some((*from, *discard)), self.my_claims_for(seat, claims))
            }
            // The rob-claims phase (T4.2.1 parts 1–2): no
            // `current_discard` (that projection is for a discard
            // under claim); the phase itself carries the tile kind
            // for an added kong (public — the kong is face-up) and
            // none for a concealed kong (private — FR-K4); and
            // `my_claims` is the observing seat's available rob
            // commands (a `Pass` for an unanswered non-konger seat;
            // nothing for the konger or an answered seat).
            Phase::RobKongClaims { konger, .. } => {
                let rob = state
                    .rob_kong
                    .as_ref()
                    .expect("the rob-kong phase always carries its record");
                (None, self.my_rob_claims_for(seat, *konger, rob))
            }
            _ => (None, Vec::new()),
        };
        Observation {
            seat,
            dealer: state.dealer,
            round_wind: state.round_wind,
            phase: PhasePublic::from_phase(&state.phase),
            hand: hand_to_ids(&state.players[seat.index()].hand),
            winner_hand,
            winner_hands,
            melds: meld_views_for(seat, &state.players),
            rivers: state.discards.clone(),
            flowers: [0usize, 1, 2, 3].map(|i| state.players[i].flowers.clone()),
            wall: WallCounts {
                live_remaining: state.wall.live_remaining(),
                dead_remaining: state.wall.dead_remaining(),
            },
            current_discard,
            my_claims,
            scores: [0usize, 1, 2, 3].map(|i| state.players[i].score),
            seq: state.seq,
        }
    }

    /// The observing seat's available claim commands while a claims
    /// phase is open (FR-C9): for an eligible seat that has not
    /// answered, one entry per claim in the order win, kong, pung,
    /// chow runs (ascending), pass (the FR-P2 priority order); empty
    /// otherwise.
    fn my_claims_for(&self, seat: Seat, claims: &Claims) -> Vec<ClaimOption> {
        let index = seat.index();
        if claims.answered[index] || !claims.eligible[index].any() {
            return Vec::new();
        }
        let mut options = Vec::new();
        if claims.eligible[index].ron {
            options.push(ClaimOption::Win);
        }
        if claims.eligible[index].kong {
            options.push(ClaimOption::Kong);
        }
        if claims.eligible[index].pung {
            options.push(ClaimOption::Pung);
        }
        for run in &claims.eligible[index].chow_runs {
            options.push(ClaimOption::Chow { run: *run });
        }
        options.push(ClaimOption::Pass);
        options
    }

    /// The observing seat's available commands while a rob-kong phase
    /// is open (T4.2.1, FR-K3): [`ClaimOption::Win`] for an
    /// unanswered rob-win-eligible non-konger seat (part 3, added
    /// kongs — the FR-P2 priority order puts the win first) plus
    /// [`ClaimOption::Pass`], and the `Pass` alone for an ineligible
    /// seat — the konger is not a claimant (it declared the kong;
    /// its `Pass` is `ClaimUnavailable`), and an answered seat holds
    /// nothing (a repeat `Pass` is `WrongPhase`, like the claims
    /// phase). A concealed kong (part 3b) keeps every
    /// [`RobKong::eligible`] entry `false`, so its phase is a
    /// `Pass` alone.
    fn my_rob_claims_for(&self, seat: Seat, konger: Seat, rob: &RobKong) -> Vec<ClaimOption> {
        if seat == konger || rob.answered[seat.index()] {
            return Vec::new();
        }
        let mut options = Vec::new();
        if rob.eligible[seat.index()] {
            options.push(ClaimOption::Win);
        }
        options.push(ClaimOption::Pass);
        options
    }

    /// The commands `seat` may legally issue in the current phase
    /// (FR-C9, T5.2.1 part 1) — a read-only projection of
    /// [`Engine::apply`]'s dispatch, for UI enablement: every
    /// command the projection offers is accepted by the dispatcher.
    /// [`Command::Tsumo`] is the one outcome-level exception — it is
    /// offered only when the hand wins at `min_fan`; declaring it on
    /// a sub-minimum hand (a false tsumo) is still *accepted* by the
    /// command path and adjudicated as an [`Outcome::FalseWin`]
    /// outcome, never a rejection. It agrees with the
    /// per-seat claim projection the engine already publishes in
    /// [`Observation::my_claims`] (which carries the seat's
    /// available claims in a claims phase and its available rob
    /// commands in a rob phase) — in the [`Command`] shape instead
    /// of the [`ClaimOption`] shape.
    ///
    /// The `Vec` order is fixed (deterministic — no hash iteration
    /// reaches the result):
    ///
    /// - `InTurn` (a turn entered by a draw — `Deal`, `Head`, or
    ///   `Tail`): every concealed-hand tile as a
    ///   [`Command::Discard`] (one per copy, canonical kind order),
    ///   then one [`Command::Kong`] per concealed four-of-a-kind
    ///   and per exposed pung with a fourth copy in hand (canonical
    ///   kind order, the concealed kongs first), and finally
    ///   [`Command::Tsumo`] — only if the same validation the
    ///   tsumo command path runs (shape + minimum faan) passes.
    /// - `InTurn` (a turn entered by a claim — `Claim`): exactly
    ///   the concealed-hand discards — no kongs, no tsumo
    ///   (FR-C8, D5).
    /// - `ClaimsOpen`: for an eligible seat that has not answered,
    ///   the stored per-seat claim record projected in the FR-P2
    ///   priority order — [`Command::Win`], [`Command::Kong`],
    ///   [`Command::Pung`], each stored [`Command::Chow`] (ascending
    ///   runs), and [`Command::Pass`] last; ineligible seats
    ///   (including boat-blocked winners and the discarder) and
    ///   answered seats project to `[]`.
    /// - `RobKongClaims`: for a non-konger seat that has not
    ///   answered, [`Command::Pass`] — plus [`Command::Win`] first,
    ///   only if the stored rob-eligibility flag is set; the konger
    ///   and answered seats project to `[]`.
    /// - `Terminal`: `[]` for every seat (the dispatcher rejects
    ///   everything after the hand ends).
    ///
    /// A pure read (`&self`): calling this never mutates the
    /// engine, and the result is a fresh `Vec` on every call.
    pub fn legal_commands(&self, seat: Seat) -> Vec<Command> {
        match &self.state.phase {
            Phase::InTurn {
                seat: in_turn,
                source,
            } => {
                if seat != *in_turn {
                    return Vec::new();
                }
                let player = &self.state.players[seat.index()];
                // Every concealed tile as a discard (one per copy),
                // canonical kind order — the hand iterates in kind
                // order, and a discard is the in-turn command always
                // valid in turn (FR-C1).
                let mut commands: Vec<Command> = player
                    .hand
                    .iter()
                    .flat_map(|(tile, count)| {
                        (0..count).map(move |_| Command::Discard { by: seat, tile })
                    })
                    .collect();
                // A claimed turn (FR-C8, D5) may only discard.
                if !matches!(source, TurnSource::Claim) {
                    // The in-turn kongs: the same declaration checks
                    // the kong handlers run (the read-only forms),
                    // canonical kind order, the concealed kongs
                    // first (the hand iterates in kind order, so
                    // each group is already in kind order).
                    commands.extend(
                        player
                            .hand
                            .iter()
                            .filter(|(tile, _)| self.concealed_kong_would_pass(seat, *tile))
                            .map(|(tile, _)| Command::Kong {
                                by: seat,
                                kind: KongKind::Concealed,
                                tile,
                            }),
                    );
                    commands.extend(
                        player
                            .hand
                            .iter()
                            .filter(|(tile, _)| self.added_kong_would_pass(seat, *tile))
                            .map(|(tile, _)| Command::Kong {
                                by: seat,
                                kind: KongKind::Added,
                                tile,
                            }),
                    );
                    // The self-drawn win: the same validation the
                    // tsumo command path runs (shape + minimum
                    // faan).
                    if self.tsumo_validation(seat).is_some() {
                        commands.push(Command::Tsumo { by: seat });
                    }
                }
                commands
            }
            Phase::ClaimsOpen { discard, .. } => {
                let Some(claims) = &self.state.claims else {
                    return Vec::new();
                };
                let index = seat.index();
                if claims.answered[index] || !claims.eligible[index].any() {
                    // An ineligible seat (including a boat-blocked
                    // winner and the discarder) and an answered
                    // seat hold no claims — `[]`, like
                    // `Observation::my_claims`.
                    return Vec::new();
                }
                // The stored per-seat record, FR-P2 priority order:
                // win, kong, pung, chow runs (ascending), pass last.
                let mut commands = Vec::new();
                if claims.eligible[index].ron {
                    commands.push(Command::Win { by: seat });
                }
                if claims.eligible[index].kong {
                    commands.push(Command::Kong {
                        by: seat,
                        kind: KongKind::Open,
                        tile: discard.kind(),
                    });
                }
                if claims.eligible[index].pung {
                    commands.push(Command::Pung { by: seat });
                }
                for run in &claims.eligible[index].chow_runs {
                    commands.push(Command::Chow {
                        by: seat,
                        run: *run,
                    });
                }
                commands.push(Command::Pass { by: seat });
                commands
            }
            Phase::RobKongClaims { konger, .. } => {
                let Some(rob) = &self.state.rob_kong else {
                    return Vec::new();
                };
                if seat == *konger || rob.answered[seat.index()] {
                    // The konger is not a claimant (it declared the
                    // kong) and an answered seat holds nothing —
                    // `[]`, like `Observation::my_rob_claims`.
                    return Vec::new();
                }
                let mut commands = Vec::new();
                if rob.eligible[seat.index()] {
                    commands.push(Command::Win { by: seat });
                }
                commands.push(Command::Pass { by: seat });
                commands
            }
            Phase::Terminal(_) => Vec::new(),
        }
    }

    /// The tenpai (聴牌) query (FR-C9): the tile kinds that would
    /// complete `seat`'s hand **at or above the ruleset's minimum
    /// faan** — the min-fan-respecting wait set. A pure read
    /// (`&self`): calling this never mutates the engine, and the
    /// result is a fresh `Vec` on every call.
    ///
    /// **The 13-tile precondition.** The query is defined for the
    /// seat's current state when the concealed hand holds exactly
    /// `13 − 3×melds` tiles — the seat is one tile short of a
    /// completed hand (its non-turn state). Any other count returns
    /// `[]`:
    ///
    /// - a `14 − 3×melds` seat (in turn, holding 14) is not one tile
    ///   short of anything — its waits are "what I would be waiting
    ///   on after discarding each tile", and clients get those by
    ///   looping the discards ([`Engine::legal_commands`] lists
    ///   them) and asking about each discard's 13-tile result;
    /// - any other count is a corrupt state (the engine's 13/14
    ///   hand-size invariant is violated).
    ///
    /// **The wait set.** For each of the 34 non-flower kinds `k` in
    /// canonical kind order (deterministic — no hash iteration
    /// reaches the result; NFR-1), `k` is listed iff drawing it
    /// completes the hand at or above the minimum: the completed
    /// hand (the concealed tiles + `k`, the same melds) is run
    /// through the same E2 pipeline the tsumo command path validates
    /// (shape **and** minimum faan — the shared private
    /// `tsumo_win_validation` core). A shape-complete wait worth
    /// less than `min_fan` is **not** listed: the wait set respects
    /// the house rules.
    ///
    /// **The 4-copy guard.** A kind the seat already holds four of
    /// is skipped before the pipeline runs: the set contains only
    /// four copies of a kind, so no fifth copy can ever be drawn —
    /// the hypothetical completion is impossible regardless of what
    /// the pipeline would say of it.
    ///
    /// **The win-condition inputs.** The hypothetical completion is
    /// a plain tsumo (the waited tile is an ordinary draw), so the
    /// win-condition flags are all-false [`WinFlags::default`] — no
    /// last-catch, heavenly, kong/flower-replacement, or rob
    /// condition is pending for a non-turn 13-tile seat. The real
    /// state facts that do apply are read from the engine: the seat's
    /// exposed flowers (the no-flowers fan), the melds (the
    /// concealed-hand fan, the concealed-kong menzen break), and the
    /// seat and round winds.
    pub fn tenpai(&self, seat: Seat) -> Vec<TileKind> {
        let player = &self.state.players[seat.index()];
        // The 13-tile precondition (the query's domain): the
        // concealed count is exactly 13 − 3×melds — one short of a
        // completed hand. The meld count is ≤ 4 (a completed hand's
        // bound, an engine invariant), so the subtraction cannot
        // underflow; `saturating_sub` keeps a corrupt state
        // (5+ melds) on the empty-result path instead of panicking.
        let expected = 13usize.saturating_sub(3 * player.melds.len());
        if player.hand.len() != expected {
            return Vec::new();
        }
        // The hypothetical completion is a plain tsumo (see the
        // docs): no win-condition flag is pending for a non-turn
        // 13-tile seat.
        let flags = WinFlags::default();
        // FR-V6 (T4.2.1 part 1): a concealed kong breaks the menzen
        // when the rule is on (the flag is read from the seat's own
        // melds — the same facts the real win would see).
        let broke_menzen = self.concealed_kong_broke_menzen(seat);
        let mut waits = Vec::new();
        for kind in (0..NON_FLOWER_KINDS).map(kind_at) {
            // The 4-copy guard: the seat holds all four copies of
            // the kind — no fifth copy exists in the set, so it can
            // never be drawn to complete the hand.
            if player.hand.get(kind) == 4 {
                continue;
            }
            let mut concealed = player.hand;
            concealed
                .add(kind)
                .expect("a non-flower kind is always accepted");
            let Ok(completed) = CompletedHand::new(concealed, player.melds.clone()) else {
                // Unreachable: the 13 − 3×melds precondition makes
                // concealed + kind exactly the 14 − 3×melds the
                // completed-hand invariant requires.
                continue;
            };
            if self
                .tsumo_win_validation(
                    &completed,
                    seat_wind_of(seat),
                    &player.flowers,
                    flags,
                    broke_menzen,
                )
                .is_some()
            {
                waits.push(kind);
            }
        }
        waits
    }

    /// The full authoritative state (server-side only — a client
    /// must go through [`Engine::observe`]).
    pub fn state(&self) -> &GameState {
        &self.state
    }

    /// The completed discard transition (T3.2.2, FR-L1–L4): remove
    /// the tile from the in-turn seat's hand, append it to the river
    /// in order, set the final-discard and dealer-discard flags, and
    /// auto-advance — the next seat draws from the head and acts, or
    /// the hand ends in a draw. One engine step: every event it
    /// emits carries the step's `seq` (FR-B4). Event order within
    /// the step: the [`EventKind::Discard`], then, for a hand that
    /// continues, each [`EventKind::FlowerExposed`] the next seat
    /// exposed and the tile-less [`EventKind::Drew`]; for an
    /// exhausted head, the [`EventKind::Terminal`] instead.
    fn discard(&mut self, by: Seat, tile: TileKind) -> Result<Vec<Event>, CommandError> {
        let index = by.index();
        if self.state.players[index].hand.get(tile) == 0 {
            return Err(CommandError::InvalidTile { by, tile });
        }

        let step = self.state.seq + 1;
        self.state.seq = step;
        let id = GameState::river_tile_id(&self.state.discards[index], tile);
        self.state.players[index]
            .hand
            .remove(tile)
            .expect("the tile was just checked to be in the hand");
        self.state.discards[index].push(id);
        // FR-K5: a discard is the konger's next non-kong transition
        // — a pending double kong (an added kong whose fourth tile
        // was its own kong replacement) expires here: the tsumo path
        // reads the fact on the replacement turn itself, before any
        // discard.
        self.state.double_kong_pending = false;
        // FR-K5: the tracked kong replacement has left the hand —
        // its provenance is spent; a later same-kind added kong's
        // fourth tile came from elsewhere, not a kong replacement.
        if self.state.last_kong_replacement[index] == Some(tile) {
            self.state.last_kong_replacement[index] = None;
        }

        // FR-V4: the dealer has now discarded — record the count and
        // the first-dealer-discard fact (the river is non-empty).
        let dealer_first_discard = by == self.state.dealer && self.state.dealer_discards == 0;
        if by == self.state.dealer {
            self.state.dealer_discards += 1;
            self.state.first_dealer_discard_seen = true;
        }
        // FR-L4: the live wall is empty — this is the final discard
        // of the hand (the last-catch fan for a win on it, FR-K6).
        if self.state.wall.live_remaining() == 0 {
            self.state.pending_last_discard = true;
        }

        let mut events = vec![Event {
            seq: step,
            kind: EventKind::Discard { by, tile },
        }];
        // T4.1.1: a discard enters the claims phase (FR-P1) unless it
        // is the dealer's first discard with
        // `claim_dealers_first_discard` off (FR-V4). A discard no
        // seat may claim resolves within the step — the auto-advance
        // (the no-claim fast path, unchanged).
        let claimable = !(!self.state.rules.claim_dealers_first_discard && dealer_first_discard);
        if claimable {
            events.extend(self.open_claims(by, id, step));
        } else {
            events.extend(self.advance_after_discard(by, step));
        }
        Ok(events)
    }

    /// Open the claims phase on a discard (T4.1.1, FR-P1): compute the
    /// per-seat eligibility, and either (a) enter `ClaimsOpen` — the
    /// eligible seats must answer before the turn advances — or (b)
    /// auto-advance within the step when no seat may claim (the
    /// no-claim fast path, unchanged). Returns the step's events after
    /// the `Discard` (empty when the phase opens; the auto-advance
    /// events when it does not).
    fn open_claims(&mut self, from: Seat, discard: TileId, step: u64) -> Vec<Event> {
        let tile = discard.kind();
        let eligible = self.claim_eligibility(from, tile);
        let claims = Claims {
            eligible,
            answered: [false; 4],
            pending: [None; 4],
        };
        if !claims.any_eligible() {
            // No seat may claim: the discard stands and the turn
            // advances within the step.
            return self.advance_after_discard(from, step);
        }
        self.state.claims = Some(claims);
        self.state.phase = Phase::ClaimsOpen { discard, from };
        Vec::new()
    }

    /// The per-seat claim eligibility on a discard (T4.1.1,
    /// FR-C3–C6): ron (the hand plus the discard is a winning shape
    /// at the minimum faan, the boat rule applied), kong (a triplet
    /// in hand, no exposed pung of the kind — T4.1.1 part 2), pung
    /// (a pair in hand), and chow (the discarder's left seat only,
    /// per valid window). The discarder is never eligible (it cannot
    /// claim its own discard).
    fn claim_eligibility(&self, discarder: Seat, tile: TileKind) -> [SeatClaims; 4] {
        let mut eligible = std::array::from_fn(|_| SeatClaims::none());
        for (index, seat_claims) in eligible.iter_mut().enumerate() {
            let seat = Seat::from_index(index).expect("seat index is in 0..4");
            if seat == discarder {
                continue;
            }
            let hand = &self.state.players[index].hand;
            let would_win = self.ron_would_win(seat, tile, discarder);
            // FR-P5, D6: the boat rule blocks a repeat ron of the same
            // kind the seat passed on earlier in the lap (kind based —
            // it never blocks a different kind).
            let blocked =
                self.state.rules.boat_rule && self.state.passed_wins[index].contains(&tile);
            seat_claims.ron_would_win = would_win;
            seat_claims.ron = would_win && !blocked;
            // FR-C3 (T4.1.1 part 2): an open kong — a triplet of the
            // discard kind in the concealed hand (four is still
            // eligible) and no exposed pung of that kind (the spec's
            // clause is enforced for completeness: a seat with an
            // exposed pung of the kind holds at most one copy in
            // hand, so the triplet check already excludes it).
            let exposed_pung = self.state.players[index]
                .melds
                .iter()
                .any(|m| m.kind == MeldKind::Pung && m.tile == tile);
            seat_claims.kong = hand.get(tile) >= 3 && !exposed_pung;
            seat_claims.pung = hand.get(tile) >= 2;
            if seat == discarder.next() {
                seat_claims.chow_runs = self.chow_runs_for(hand, tile);
            }
        }
        eligible
    }

    /// Whether `seat`'s hand plus `tile` is a winning shape reaching the
    /// minimum faan as a ron of `discarder`'s discard (FR-C6, FR-V2) —
    /// the shape and minimum check, ignoring the boat rule. The win
    /// source is the ron (no self-drawn fan) with the discarder as the
    /// dealer-in; the win-condition flags are the resolution-time facts
    /// (last tile / earthly) — they do not change whether the hand is a
    /// win, only which fans it scores, and the minimum check is against
    /// the shape-determined fans (the flags' fans are non-limit
    /// win-condition fans that cannot carry a hand over the minimum on
    /// their own here: the eligibility and the resolution use the same
    /// source and flags, so the check is consistent).
    fn ron_would_win(&self, seat: Seat, tile: TileKind, discarder: Seat) -> bool {
        let player = &self.state.players[seat.index()];
        let mut completed_hand = player.hand;
        completed_hand
            .add(tile)
            .expect("a non-flower discard is accepted");
        let Ok(completed) = CompletedHand::new(completed_hand, player.melds.clone()) else {
            return false;
        };
        let source = WinSource::Ron {
            dealer_in: discarder,
            via_rob_kong: false,
        };
        // The win-condition flags at resolution (they do not affect
        // the winning-shape check, only the fan totals — kept here so
        // the eligibility and the resolution score identically).
        let flags = WinFlags {
            last_tile: self.state.pending_last_discard,
            earthly: discarder == self.state.dealer && self.state.dealer_discards == 1,
            ..WinFlags::default()
        };
        // FR-V6 (T4.2.1 part 1): the menzen-break fact (the rule is
        // on and the seat holds an exposed concealed kong) — the
        // eligibility and the resolution score identically.
        let broke_menzen = self.concealed_kong_broke_menzen(seat);
        let Some(choice) = best_scoring_shape(
            &completed,
            seat_wind_of(seat),
            self.state.round_wind,
            &player.flowers,
            source,
            flags,
            broke_menzen,
        ) else {
            return false;
        };
        let ctx = FaanContext {
            hand: &completed,
            best: choice.as_borrowed(),
            seat_wind: seat_wind_of(seat),
            round_wind: self.state.round_wind,
            flowers: &player.flowers,
            source,
            flags,
            concealed_kong_broke_menzen: broke_menzen,
        };
        meets_minimum(&ctx, &self.state.rules)
    }

    /// Whether `seat`'s 13-tile hand plus the kong's `tile` is a
    /// winning shape reaching the minimum faan as a rob of `konger`'s
    /// kong (FR-K3, T4.2.1 part 3) — the rob analogue of
    /// [`Self::ron_would_win`]: the same shape and minimum check
    /// through the E2 pipeline, with the rob win source (the konger
    /// as the dealer-in, `via_rob_kong: true`) and the `robbed_kong`
    /// win-condition flag. The boat rule does not apply (the robbed
    /// tile is a kong tile, not a discard — FR-P5 is a discard-claim
    /// rule), and no other flag applies (the winning tile is neither
    /// a discard nor a replacement draw). The eligibility and the
    /// resolution score identically (the same source and flags), so
    /// the minimum check is consistent with the scored total.
    fn rob_would_win(&self, seat: Seat, tile: TileKind, konger: Seat) -> bool {
        let player = &self.state.players[seat.index()];
        let mut completed_hand = player.hand;
        completed_hand
            .add(tile)
            .expect("a non-flower kong tile is accepted");
        let Ok(completed) = CompletedHand::new(completed_hand, player.melds.clone()) else {
            return false;
        };
        let source = WinSource::Ron {
            dealer_in: konger,
            via_rob_kong: true,
        };
        let flags = WinFlags {
            robbed_kong: true,
            ..WinFlags::default()
        };
        // FR-V6: the menzen-break fact — the eligibility and the
        // resolution score identically.
        let broke_menzen = self.concealed_kong_broke_menzen(seat);
        let Some(choice) = best_scoring_shape(
            &completed,
            seat_wind_of(seat),
            self.state.round_wind,
            &player.flowers,
            source,
            flags,
            broke_menzen,
        ) else {
            return false;
        };
        let ctx = FaanContext {
            hand: &completed,
            best: choice.as_borrowed(),
            seat_wind: seat_wind_of(seat),
            round_wind: self.state.round_wind,
            flowers: &player.flowers,
            source,
            flags,
            concealed_kong_broke_menzen: broke_menzen,
        };
        meets_minimum(&ctx, &self.state.rules)
    }

    /// Whether `seat`'s 13-tile hand plus the concealed kong's
    /// `tile` forms the THIRTEEN ORPHANS shape (FR-K4, T4.2.1 part
    /// 3b) — the orphans-only rob eligibility for a concealed kong:
    /// a **standard** winning shape does NOT qualify, and no
    /// minimum-fan check applies (a 13-orphans win is 13 faan, above
    /// any valid minimum, so the shape check alone is sufficient).
    /// Mirrors [`Self::rob_would_win`]'s temporary 14-tile multiset
    /// (the seat's 13-tile hand plus the kong tile), but checks the
    /// special shape only. A melded hand can never be 13 orphans
    /// (the shape is 14 concealed tiles, no melds), which the
    /// completed-hand construction and [`decompose_special`] enforce.
    fn rob_concealed_would_win(&self, seat: Seat, tile: TileKind) -> bool {
        let player = &self.state.players[seat.index()];
        let mut completed_hand = player.hand;
        completed_hand
            .add(tile)
            .expect("a non-flower kong tile is accepted");
        let Ok(completed) = CompletedHand::new(completed_hand, player.melds.clone()) else {
            return false;
        };
        decompose_special(&completed).contains(&SpecialShape::ThirteenOrphans)
    }

    /// The distinct chow runs the seat may claim on `tile` (FR-C4): the
    /// same-suit three-rank windows containing `tile` whose other two
    /// tiles are in the seat's hand, in ascending run order. Honors and
    /// flowers admit no chow.
    fn chow_runs_for(&self, hand: &crate::hand::Hand, tile: TileKind) -> Vec<[TileKind; 3]> {
        let mut runs = Vec::new();
        let TileKind::Suited(suit, rank) = tile else {
            return runs;
        };
        let has = |r: u8| hand.get(TileKind::Suited(suit, r)) >= 1;
        if rank >= 3 && has(rank - 2) && has(rank - 1) {
            runs.push([
                TileKind::Suited(suit, rank - 2),
                TileKind::Suited(suit, rank - 1),
                TileKind::Suited(suit, rank),
            ]);
        }
        if (2..=8).contains(&rank) && has(rank - 1) && has(rank + 1) {
            runs.push([
                TileKind::Suited(suit, rank - 1),
                TileKind::Suited(suit, rank),
                TileKind::Suited(suit, rank + 1),
            ]);
        }
        if rank <= 7 && has(rank + 1) && has(rank + 2) {
            runs.push([
                TileKind::Suited(suit, rank),
                TileKind::Suited(suit, rank + 1),
                TileKind::Suited(suit, rank + 2),
            ]);
        }
        runs
    }

    /// The win-condition flags of a ron on `from`'s `discard` (the
    /// engine-owned win-condition data for the E2 pipeline): the
    /// last-tile flag (the discard was the final discard, FR-K6) and
    /// the earthly flag (the discard was the dealer's first, FR-V4).
    /// The other flags are false for a discard-ron (a kong or flower
    /// replacement is never its winning tile; a heavenly hand is a
    /// tsumo, not a ron; the rob-kong wins build their flags directly,
    /// with `robbed_kong` set).
    fn ron_flags(&self, from: Seat) -> WinFlags {
        WinFlags {
            last_tile: self.state.pending_last_discard,
            earthly: from == self.state.dealer && self.state.dealer_discards == 1,
            heavenly: false,
            on_flower_replacement: false,
            on_kong_replacement: false,
            on_kong_replacement_of_kong: false,
            robbed_kong: false,
        }
    }

    /// The claims-phase precheck shared by the claim commands (FR-E1):
    /// the sender must be an eligible seat that has not answered yet.
    /// A non-eligible seat (the discarder, or a seat with no claims)
    /// is `ClaimUnavailable`; an already-answered seat is `WrongPhase`
    /// (the claim is already committed, D7).
    fn claim_precheck(&self, by: Seat, cmd: Command) -> Result<(), CommandError> {
        let claims = self
            .state
            .claims
            .as_ref()
            .expect("the claims phase always carries its record");
        if !claims.eligible[by.index()].any() {
            return Err(CommandError::ClaimUnavailable { by, command: cmd });
        }
        if claims.answered[by.index()] {
            return Err(CommandError::WrongPhase { by, command: cmd });
        }
        Ok(())
    }

    /// The ron claim (T4.1.1, FR-C6): the sender's hand plus the
    /// discard is a winning shape at the minimum faan and the boat
    /// rule does not block it. A ron resolves the phase **immediately**
    /// (D7): the winner set is every ron-eligible seat that has not
    /// passed, independent of command arrival order — a pending lower
    /// claim is voided, and a later answer from a voided seat is
    /// `WrongPhase` (the phase has left `ClaimsOpen`).
    fn claim_ron(
        &mut self,
        by: Seat,
        discard: TileId,
        from: Seat,
    ) -> Result<Vec<Event>, CommandError> {
        let cmd = Command::Win { by };
        // The sharper diagnosis first (principal review N5): an
        // already-answered seat is `WrongPhase` even when the boat
        // rule would also block it.
        if self
            .state
            .claims
            .as_ref()
            .expect("the claims phase always carries its record")
            .answered[by.index()]
        {
            return Err(CommandError::WrongPhase { by, command: cmd });
        }
        // FR-P5 (D6): a seat whose hand would win but the boat rule
        // blocks (it passed on this kind earlier in the lap) is
        // rejected `BoatRuleBlocked` — checked before the plain ron
        // eligibility, which a boat-blocked seat (`ron_would_win`
        // with `ron: false`) would fail.
        {
            let claims = self
                .state
                .claims
                .as_ref()
                .expect("the claims phase always carries its record");
            let e = &claims.eligible[by.index()];
            if e.ron_would_win && !e.ron {
                return Err(CommandError::BoatRuleBlocked {
                    by,
                    tile: discard.kind(),
                });
            }
        }
        self.claim_precheck(by, cmd)?;
        {
            let claims = self
                .state
                .claims
                .as_ref()
                .expect("the claims phase always carries its record");
            if !claims.eligible[by.index()].ron {
                return Err(CommandError::ClaimUnavailable { by, command: cmd });
            }
        }
        // The ron resolves within the discard's step (D7): the
        // `Terminal` carries the discard's seq — the claim answers are
        // bookkeeping, not separate steps (FR-B4), so no seq increment
        // (the event stream and seq progression match the no-claim fast
        // path exactly).
        let step = self.state.seq;
        let outcome = self.resolve_ron(discard, from);
        Ok(vec![Event {
            seq: step,
            kind: EventKind::Terminal { outcome },
        }])
    }

    /// The pung claim (T4.1.1, FR-C5): the sender holds a pair of the
    /// discard kind. Recorded as a pending claim; the phase resolves
    /// when every eligible seat has answered (no ron — a ron would have
    /// resolved immediately).
    fn claim_pung(
        &mut self,
        by: Seat,
        discard: TileId,
        from: Seat,
    ) -> Result<Vec<Event>, CommandError> {
        let cmd = Command::Pung { by };
        self.claim_precheck(by, cmd)?;
        {
            let claims = self
                .state
                .claims
                .as_ref()
                .expect("the claims phase always carries its record");
            if !claims.eligible[by.index()].pung {
                return Err(CommandError::ClaimUnavailable { by, command: cmd });
            }
        }
        // The answer is bookkeeping within the discard's step (no seq
        // increment, FR-B4); the resolution (if all eligible seats have
        // answered) carries the discard's seq.
        let step = self.state.seq;
        let mut claims = self
            .state
            .claims
            .take()
            .expect("the claims phase always carries its record");
        claims.answered[by.index()] = true;
        claims.pending[by.index()] = Some(cmd);
        let all_answered = claims.all_answered();
        self.state.claims = Some(claims);
        if !all_answered {
            // Not every eligible seat has answered: the phase stays
            // open (a no-event answer — bookkeeping, not a new step).
            return Ok(Vec::new());
        }
        Ok(self.resolve_non_ron(discard, from, step))
    }

    /// The chow claim (T4.1.1, FR-C4): the sender is the discarder's
    /// left seat and `run` is a valid window (three consecutive
    /// same-suit tiles containing the discard, the other two in hand).
    /// Recorded as a pending claim; the phase resolves when every
    /// eligible seat has answered.
    fn claim_chow(
        &mut self,
        by: Seat,
        discard: TileId,
        from: Seat,
        run: [TileKind; 3],
    ) -> Result<Vec<Event>, CommandError> {
        let cmd = Command::Chow { by, run };
        self.claim_precheck(by, cmd)?;
        {
            let claims = self
                .state
                .claims
                .as_ref()
                .expect("the claims phase always carries its record");
            let normalized = Self::normalize_run(run, discard.kind())
                .ok_or(CommandError::ClaimUnavailable { by, command: cmd })?;
            if !claims.eligible[by.index()].chow_runs.contains(&normalized) {
                return Err(CommandError::ClaimUnavailable { by, command: cmd });
            }
        }
        // The answer is bookkeeping within the discard's step (no seq
        // increment, FR-B4); the resolution (if all eligible seats have
        // answered) carries the discard's seq.
        let step = self.state.seq;
        let mut claims = self
            .state
            .claims
            .take()
            .expect("the claims phase always carries its record");
        claims.answered[by.index()] = true;
        claims.pending[by.index()] = Some(cmd);
        let all_answered = claims.all_answered();
        self.state.claims = Some(claims);
        if !all_answered {
            return Ok(Vec::new());
        }
        Ok(self.resolve_non_ron(discard, from, step))
    }

    /// The open-kong claim (T4.1.1 part 2, FR-C3, FR-P6): the sender
    /// holds a triplet of the discard kind (no exposed pung of it) —
    /// validated against the stored eligibility exactly like the
    /// other claims (an ineligible seat or a wrong tile is
    /// `ClaimUnavailable`). Recorded as a pending claim; the phase
    /// resolves when every eligible seat has answered. At resolution
    /// (FR-P2) a pending kong beats a pending pung and a pending
    /// chow; the resolution draws the kong replacement from the tail
    /// (D1: an exhausted tail ends the hand in an explicit draw).
    fn claim_kong(
        &mut self,
        by: Seat,
        discard: TileId,
        from: Seat,
        tile: TileKind,
    ) -> Result<Vec<Event>, CommandError> {
        let cmd = Command::Kong {
            by,
            kind: KongKind::Open,
            tile,
        };
        self.claim_precheck(by, cmd)?;
        {
            let claims = self
                .state
                .claims
                .as_ref()
                .expect("the claims phase always carries its record");
            let e = &claims.eligible[by.index()];
            if tile != discard.kind() || !e.kong {
                return Err(CommandError::ClaimUnavailable { by, command: cmd });
            }
        }
        // The answer is bookkeeping within the discard's step (no seq
        // increment, FR-B4); the resolution (if all eligible seats
        // have answered) carries the discard's seq.
        let step = self.state.seq;
        let mut claims = self
            .state
            .claims
            .take()
            .expect("the claims phase always carries its record");
        claims.answered[by.index()] = true;
        claims.pending[by.index()] = Some(cmd);
        let all_answered = claims.all_answered();
        self.state.claims = Some(claims);
        if !all_answered {
            return Ok(Vec::new());
        }
        Ok(self.resolve_non_ron(discard, from, step))
    }

    /// The pass (T4.1.1, FR-C7, FR-P5): the sender (an eligible seat
    /// that has not answered) declines the claim. A pass on a discard
    /// the seat **could have won** feeds the boat rule (the kind is
    /// added to the seat's `passed_wins` for the current lap). The
    /// phase resolves when every eligible seat has answered.
    fn claim_pass(
        &mut self,
        by: Seat,
        discard: TileId,
        from: Seat,
    ) -> Result<Vec<Event>, CommandError> {
        let cmd = Command::Pass { by };
        self.claim_precheck(by, cmd)?;
        // The pass is bookkeeping within the discard's step (no seq
        // increment, FR-B4); the resolution (if all eligible seats have
        // answered) carries the discard's seq.
        let step = self.state.seq;
        let mut claims = self
            .state
            .claims
            .take()
            .expect("the claims phase always carries its record");
        claims.answered[by.index()] = true;
        // FR-P5 (D6): the boat rule is kind-based — a pass on a
        // winning discard blocks a repeat ron of that kind in the
        // current lap (and only that kind).
        if claims.eligible[by.index()].ron {
            self.state.passed_wins[by.index()].insert(discard.kind());
        }
        let all_answered = claims.all_answered();
        self.state.claims = Some(claims);
        if !all_answered {
            return Ok(Vec::new());
        }
        Ok(self.resolve_non_ron(discard, from, step))
    }

    /// Normalize a claimed chow `run` (three same-suit tiles, any
    /// order) to its ascending `[TileKind; 3]` form, requiring that it
    /// is a valid chow containing the discard; `None` otherwise. The
    /// [`TileKind`] order is the canonical kind order (rank order within
    /// a suit), so a same-suit sort is a rank sort; [`Chow::try_new`]
    /// enforces suited-ness, suit equality, and consecutiveness.
    fn normalize_run(run: [TileKind; 3], discard: TileKind) -> Option<[TileKind; 3]> {
        let mut sorted = run.to_vec();
        sorted.sort();
        let chow = Chow::try_new([sorted[0], sorted[1], sorted[2]]).ok()?;
        if !chow.tiles().contains(&discard) {
            return None;
        }
        Some(chow.tiles())
    }

    /// The ron resolution (T4.1.1, FR-P3, D7): the winner set is every
    /// ron-eligible seat that has not passed, independent of command
    /// arrival order. `multiple_winners` → all of them win (一炮多響);
    /// otherwise the nearest counterclockwise winner from the discarder
    /// wins (截胡). Each winner is scored through E2 as a ron of the
    /// discard; the outcome's `transfers` is the sum of the winners'
    /// payouts (zero-sum). The hand ends in the returned outcome.
    fn resolve_ron(&mut self, discard: TileId, from: Seat) -> Outcome {
        let claims = self
            .state
            .claims
            .take()
            .expect("the claims phase always carries its record");
        // The winner set: every ron-eligible seat that has not passed
        // (a pass is an answered seat with no pending claim).
        let passed =
            |seat: Seat| claims.answered[seat.index()] && claims.pending[seat.index()].is_none();
        let is_winner = |seat: &Seat| claims.eligible[seat.index()].ron && !passed(*seat);
        let all: Vec<Seat> = (0..4)
            .filter_map(Seat::from_index)
            .filter(|seat| is_winner(seat))
            .collect();
        let winners: Vec<Seat> = if self.state.rules.multiple_winners {
            all
        } else {
            // The nearest counterclockwise winner from the discarder
            // (截胡): the first winner in play order after `from`.
            let mut current = from;
            let mut chosen = None;
            for _ in 0..3 {
                current = current.next();
                if is_winner(&current) {
                    chosen = Some(current);
                    break;
                }
            }
            // The ron claimant is always a winner, so this is set.
            vec![chosen.expect("the ron claimant is in the winner set")]
        };
        // Score each winner as a ron of the discard (E2).
        let mut scored: Vec<Winner> = Vec::with_capacity(winners.len());
        let mut transfers = [Points::new(0); 4];
        for winner in &winners {
            let w = self.score_ron(*winner, discard, from);
            let pay = payout(
                *winner,
                w.total,
                &self.state.rules,
                &WinSource::Ron {
                    dealer_in: from,
                    via_rob_kong: false,
                },
            )
            .expect("a validated ruleset makes every ron split exact");
            for (mine, theirs) in transfers.iter_mut().zip(pay.transfers) {
                *mine += theirs;
            }
            scored.push(w);
        }
        let outcome = Outcome::Win {
            winners: scored,
            transfers,
        };
        // Remove the claimed discard from the discarder's river (it is
        // now the winners' tiles); maintain the first-dealer-discard
        // flag (the river may have become empty).
        let removed = self.state.discards[from.index()]
            .pop()
            .expect("the discard under claim is the discarder's last river tile");
        assert_eq!(
            removed, discard,
            "the claimed discard is the last river tile"
        );
        if from == self.state.dealer {
            self.state.first_dealer_discard_seen = !self.state.discards[from.index()].is_empty();
        }
        // Each winner takes the winning tile into its hand (a
        // multi-winner ron duplicates the single physical tile, one per
        // winner — the tile-conservation invariant accounts for the
        // duplication).
        for winner in &winners {
            self.state.players[winner.index()]
                .hand
                .add(discard.kind())
                .expect("a non-flower discard is accepted");
        }
        self.state.phase = Phase::Terminal(outcome.clone());
        outcome
    }

    /// Score one winner's ron of `discard` by `from` through E2
    /// (T4.1.1): the completed hand (the winner's concealed hand plus
    /// the discard), the best shape, the faan total, and the points
    /// value. The minimum-fan check is guaranteed by the eligibility
    /// (a winner is ron-eligible).
    fn score_ron(&self, winner: Seat, discard: TileId, from: Seat) -> Winner {
        let tile = discard.kind();
        let player = &self.state.players[winner.index()];
        let mut completed_hand = player.hand;
        completed_hand
            .add(tile)
            .expect("a non-flower discard is accepted");
        let completed = CompletedHand::new(completed_hand, player.melds.clone())
            .expect("a winner holds a complete hand");
        let source = WinSource::Ron {
            dealer_in: from,
            via_rob_kong: false,
        };
        let flags = self.ron_flags(from);
        // FR-V6 (T4.2.1 part 1): the menzen-break fact (the rule is
        // on and the winner holds an exposed concealed kong).
        let broke_menzen = self.concealed_kong_broke_menzen(winner);
        let choice = best_scoring_shape(
            &completed,
            seat_wind_of(winner),
            self.state.round_wind,
            &player.flowers,
            source,
            flags,
            broke_menzen,
        )
        .expect("a winner admits a winning shape");
        let ctx = FaanContext {
            hand: &completed,
            best: choice.as_borrowed(),
            seat_wind: seat_wind_of(winner),
            round_wind: self.state.round_wind,
            flowers: &player.flowers,
            source,
            flags,
            concealed_kong_broke_menzen: broke_menzen,
        };
        let total = total_fan(&ctx, self.state.rules.fan_cap);
        Winner {
            winner,
            items: total.items,
            total: total.total,
            points: payout(winner, total.total, &self.state.rules, &source)
                .expect("a validated ruleset makes every ron split exact")
                .points,
        }
    }

    /// The non-ron resolution (T4.1.1, FR-P2): the collection is
    /// complete (every eligible seat answered) and no ron arrived. The
    /// priority is kong over pung over chow (a ron would have resolved
    /// immediately); among multiple pungs the nearest counterclockwise
    /// claimant from the discarder wins. A winning pung or chow hands
    /// the turn to the claimant (`InTurn { Claim }`, discard-only,
    /// FR-P6); a winning kong draws its tail replacement and hands
    /// the claimant the turn with it (`InTurn { Tail }`, FR-P6,
    /// T4.1.1 part 2); an all-pass (or all-void) collection
    /// auto-advances (the no-claim fast path, unchanged).
    fn resolve_non_ron(&mut self, discard: TileId, from: Seat, step: u64) -> Vec<Event> {
        let claims = self
            .state
            .claims
            .take()
            .expect("the claims phase always carries its record");
        // The nearest counterclockwise pending kong from the discarder
        // (FR-P2: a kong beats a pung and a chow). At most one seat
        // can hold a pending kong: a triplet in hand plus the claimed
        // discard exhausts the kind's four copies.
        let mut kong_claimant = None;
        let mut current = from;
        for _ in 0..3 {
            current = current.next();
            if matches!(
                claims.pending[current.index()],
                Some(Command::Kong {
                    kind: KongKind::Open,
                    ..
                })
            ) {
                kong_claimant = Some(current);
                break;
            }
        }
        // The nearest counterclockwise pending pung from the discarder.
        let mut pung_claimant = None;
        let mut current = from;
        for _ in 0..3 {
            current = current.next();
            if matches!(claims.pending[current.index()], Some(Command::Pung { .. })) {
                pung_claimant = Some(current);
                break;
            }
        }
        // The pending chow (at most one — only the discarder's left
        // seat may chow).
        let chow_claimant = (0..4).find_map(|i| {
            if let Some(Command::Chow { by, run }) = claims.pending[i] {
                return Some((by, run));
            }
            None
        });
        // FR-P2: the kong resolves ahead of the pung and the chow —
        // its resolution (the meld, the tile move, and the tail
        // replacement draw) is a distinct transition.
        if let Some(claimant) = kong_claimant {
            return self.resolve_open_kong(discard, from, step, claimant);
        }
        let (claimant, kind, run) = if let Some(claimant) = pung_claimant {
            (claimant, true, None)
        } else if let Some((claimant, run)) = chow_claimant {
            (claimant, false, Some(run))
        } else {
            // All-pass (or all claims voided): the discard stands, the
            // claims record is dropped (the phase leaves `ClaimsOpen`),
            // and the turn advances within the step (the no-claim fast
            // path, unchanged).
            return self.advance_after_discard(from, step);
        };
        // The winning claim: form the meld, move the tiles, and hand
        // the turn to the claimant (discard-only, no draw — FR-P6).
        let tile = discard.kind();
        let index = claimant.index();
        if kind {
            // Pung: two of the claimant's tiles join the discard.
            self.state.players[index]
                .hand
                .remove(tile)
                .expect("the claimant holds the pair");
            self.state.players[index]
                .hand
                .remove(tile)
                .expect("the claimant holds the pair");
            self.state.players[index].melds.push(Meld {
                kind: MeldKind::Pung,
                tile,
                source: Some(from),
            });
        } else {
            // Chow: the other two run tiles join the discard.
            let run = run.expect("a chow carries its run");
            for t in run {
                if t != tile {
                    self.state.players[index]
                        .hand
                        .remove(t)
                        .expect("the claimant holds the window");
                }
            }
            let chow = Chow::try_new(run).expect("a validated run is a chow");
            self.state.players[index].melds.push(Meld {
                kind: MeldKind::Chow(chow),
                tile,
                source: Some(from),
            });
        }
        // Remove the claimed discard from the discarder's river (it is
        // now the claimant's meld tile); maintain the
        // first-dealer-discard flag.
        let removed = self.state.discards[from.index()]
            .pop()
            .expect("the discard under claim is the discarder's last river tile");
        assert_eq!(
            removed, discard,
            "the claimed discard is the last river tile"
        );
        if from == self.state.dealer {
            self.state.first_dealer_discard_seen = !self.state.discards[from.index()].is_empty();
        }
        self.state.phase = Phase::InTurn {
            seat: claimant,
            source: TurnSource::Claim,
        };
        let event = if kind {
            EventKind::Pung {
                by: claimant,
                tile,
                from,
            }
        } else {
            EventKind::Chow {
                by: claimant,
                run: run.expect("a chow carries its run"),
                from,
            }
        };
        vec![Event {
            seq: step,
            kind: event,
        }]
    }

    /// The open-kong resolution (T4.1.1 part 2, FR-C3, FR-P6): the
    /// claimant's triplet leaves its hand and joins the discard in a
    /// face-up kong meld (the discarder as its source); the discard
    /// leaves the discarder's river (the tile physically moves into
    /// the kong — tile conservation holds: the wall loses the
    /// replacement, the hand loses three and gains one, the river
    /// loses one, the meld gains four). The claimant then draws its
    /// kong replacement from the tail (FR-K1): a flower is exposed
    /// and re-replaced like any replacement, and a tail that is
    /// exhausted (D1) ends the hand in an explicit `Terminal(Draw)` —
    /// never a panic. Otherwise the claimant holds the turn with the
    /// replacement (`InTurn { Tail }`, D2) and acts normally: its
    /// following discard opens its own claims phase.
    ///
    /// One engine step: every event carries the discard's `seq`
    /// (FR-B4) — the `Kong` event first, then the replacement's
    /// `FlowerExposed` events (if any) and the tile-less `Drew`, or
    /// the `Terminal` when the tail is exhausted.
    fn resolve_open_kong(
        &mut self,
        discard: TileId,
        from: Seat,
        step: u64,
        claimant: Seat,
    ) -> Vec<Event> {
        let tile = discard.kind();
        let index = claimant.index();
        // The claimant's triplet leaves its hand.
        for _ in 0..3 {
            self.state.players[index]
                .hand
                .remove(tile)
                .expect("the claimant holds the triplet (the eligibility)");
        }
        // FR-K5: a kong of the tracked kind takes the provenance
        // with it (the replacement below re-tracks the new kind).
        if self.state.last_kong_replacement[index] == Some(tile) {
            self.state.last_kong_replacement[index] = None;
        }
        // The discard leaves the discarder's river (it moves into the
        // kong); maintain the first-dealer-discard flag (the river
        // may have become empty).
        let removed = self.state.discards[from.index()]
            .pop()
            .expect("the discard under claim is the discarder's last river tile");
        assert_eq!(
            removed, discard,
            "the claimed discard is the last river tile"
        );
        if from == self.state.dealer {
            self.state.first_dealer_discard_seen = !self.state.discards[from.index()].is_empty();
        }
        self.state.players[index].melds.push(Meld {
            kind: MeldKind::Kong { concealed: false },
            tile,
            source: Some(from),
        });
        let mut events = vec![Event {
            seq: step,
            kind: EventKind::Kong {
                by: claimant,
                tile,
                from,
            },
        }];
        // The kong replacement from the tail (FR-K1, D1) — the shared
        // tail pattern of every kong (the helper also sets the D2 flag
        // and the FR-K5 provenance and ends in `InTurn { claimant,
        // Tail }`).
        events.extend(self.kong_replacement_draw(claimant, step));
        events
    }

    /// The in-turn concealed kong declaration (T4.2.1 part 1, FR-K2):
    /// the in-turn seat holds all four copies of the tile kind in its
    /// concealed hand (otherwise `InvalidTile`, like a discard of a
    /// tile not in hand) and declares the kong on its own turn — the
    /// dispatch admits it only on a `Deal`/`Head`/`Tail` turn; a
    /// claimed turn may not kong at all (FR-C8, rejected
    /// `WrongPhase` before this handler runs).
    ///
    /// Under `Ruleset::orphans_may_rob_concealed_kong` (FR-R1,
    /// default) the declaration opens the `RobKongClaims` phase:
    /// the kong is **not formed yet** (the four tiles stay in the
    /// konger's hand — it holds its pre-kong 14-tile turn), and the
    /// other three seats must each answer before it forms — a
    /// `Pass`, or a `Win` for a seat eligible to rob (FR-K3, T4.2.1
    /// part 3b, FR-K4: the orphans-only shape — the seat's 13-tile
    /// hand plus the kong tile is the thirteen orphans; a standard
    /// winning shape does not qualify). A rob `Win` ends the hand
    /// immediately (D7); the pass-all forms the kong. With the flag
    /// off the kong forms immediately (no rob phase). Either way the
    /// formation is the shared transition
    /// ([`Self::form_concealed_kong`]): the meld, the tail
    /// replacement (D1 exhaustion ends the hand in a draw), and the
    /// `InTurn { konger, Tail }` turn.
    ///
    /// One engine step: the [`EventKind::ConcealedKong`] event (no
    /// tile — FR-K4/§11) carries the step's `seq`; the formation
    /// events (the replacement's `FlowerExposed` chain and the
    /// tile-less `Drew`, or the `Terminal`) carry it too when the
    /// kong forms within the step (flag off) or at the pass-all
    /// resolution (flag on, [Self::rob_pass]); a rob `Win` resolves
    /// within the declaration's step (D7, [Self::rob_win]) with one
    /// [`EventKind::RobKongWin`] per winner (D8) before the
    /// `Terminal` — the `RobKongWin` carries the kong tile: the win
    /// is the moment the concealed kind becomes public (FR-K4's
    /// legitimate exception, the terminal reveal).
    ///
    /// A concealed kong never sets the double-kong fact (FR-K5): the
    /// double kong is scoped to added kongs only ([`Self::added_kong`]).
    fn concealed_kong(&mut self, by: Seat, tile: TileKind) -> Result<Vec<Event>, CommandError> {
        if !self.concealed_kong_would_pass(by, tile) {
            // The declaration check is shared with `legal_commands`
            // (the read-only predicate).
            return Err(CommandError::InvalidTile { by, tile });
        }

        let step = self.state.seq + 1;
        self.state.seq = step;
        let mut events = vec![Event {
            seq: step,
            kind: EventKind::ConcealedKong { by },
        }];

        if !self.state.rules.orphans_may_rob_concealed_kong {
            events.extend(self.form_concealed_kong(by, tile, step));
            return Ok(events);
        }

        // The rob-claims phase opens (FR-R1): the kong is not formed
        // yet, and the other three seats must each answer before it
        // forms — a `Pass`, or a `Win` for a seat eligible to rob
        // (FR-K3, T4.2.1 part 3b, FR-K4).
        self.state.phase = Phase::RobKongClaims {
            // The canonical base ID of the konged kind (the kind's
            // four copies are interchangeable).
            tile: TileId(kind_index(tile) as u16 * 4),
            konger: by,
            added: false,
        };
        // FR-K4 (T4.2.1 part 3b): the concealed-kong rob-win
        // eligibility is the THIRTEEN ORPHANS shape only — a
        // standard winning shape does not qualify, and no
        // minimum-fan check applies (a 13-orphans win is 13 faan,
        // above any valid minimum). Each non-konger seat is eligible
        // exactly when its 13-tile hand plus the kong tile forms the
        // orphans shape (computed engine-side; the kind stays private
        // to the konger until a win reveals it, FR-K4).
        let mut eligible = [false; 4];
        for (i, seat_eligible) in eligible.iter_mut().enumerate() {
            let seat = Seat::from_index(i).expect("seat index is in 0..4");
            *seat_eligible = seat != by && self.rob_concealed_would_win(seat, tile);
        }
        self.state.rob_kong = Some(RobKong {
            answered: [false; 4],
            eligible,
        });
        Ok(events)
    }

    /// The added-kong declaration (T4.2.1 part 2, FR-K1, FR-C8): the
    /// in-turn seat holds an exposed pung of the kind and at least
    /// one copy of it in its concealed hand (otherwise `InvalidTile`,
    /// like a discard of a tile not in hand) and declares the kong on
    /// its own turn — the dispatch admits it only on a `Deal`/`Head`/
    /// `Tail` turn; a claimed turn may not kong at all (FR-C8, D5).
    ///
    /// The fourth tile **leaves the hand** (it is pending: it sits in
    /// the phase, not in any hand, river, or wall — the
    /// tile-conservation invariant counts it, the rob-kong-consistency
    /// invariant keeps it out of the hand), and the exposed pung stays
    /// a pung until the phase resolves — the pass-all resolution
    /// upgrades it to the face-up kong absorbing the fourth tile (the
    /// provenance rule, FR-K1: an added kong is face-up with
    /// `source: None` — the pung's discarder source is dropped),
    /// while a rob win ends the hand with the pung surviving
    /// untouched and the pending tile taken by the winner (T4.2.1
    /// part 3, [Self::resolve_rob_kong]). The rob phase is **always
    /// open** for an added kong (FR-R1's
    /// `orphans_may_rob_concealed_kong` gates only the concealed
    /// kong's phase), with the rob-win eligibility (FR-K3) computed
    /// for the three non-konger seats: each seat's 13-tile hand plus
    /// the pending fourth tile is a winning shape at the minimum faan
    /// ([Self::rob_would_win] — the boat rule does not apply).
    ///
    /// FR-K5: the double kong is the fourth tile's **provenance** —
    /// the fact is set exactly when the fourth tile is the konger's
    /// own kong replacement, i.e. when
    /// [`GameState::last_kong_replacement`] equals the konged kind at
    /// the declaration (the tile kind the seat most recently drew as
    /// a kong replacement, cleared when it leaves the hand by
    /// discard). Declaring on a kong-replacement turn with a *dealt*
    /// fourth copy does **not** set it, and declaring on a later
    /// head turn with a *kept* replacement **does**. The tsumo path
    /// reads the fact (a tsumo on the added kong's replacement then
    /// scores `KongOnKong` instead of `WinOnKong`), and it is
    /// cleared on the konger's next non-kong transition (its
    /// discard, [Self::discard]).
    ///
    /// One engine step: the [`EventKind::AddedKong`] event (the tile
    /// is public — the kong is face-up) carries the step's `seq`; the
    /// formation events (the replacement's `FlowerExposed` chain and
    /// the tile-less `Drew`, or the `Terminal`) carry the declaration's
    /// `seq` at the pass-all resolution ([Self::rob_pass]), and the
    /// rob-win resolution ([Self::rob_win]) emits one
    /// [`EventKind::RobKongWin`] per winner (D8) before its
    /// [`EventKind::Terminal`] win — also at the declaration's `seq`
    /// (D7: the win resolves within the step, no seq increment).
    fn added_kong(&mut self, by: Seat, tile: TileKind) -> Result<Vec<Event>, CommandError> {
        let index = by.index();
        // An exposed pung of the kind (face-up — a concealed kong is
        // `Kong { concealed: true }`) plus a fourth copy in hand
        // (the read-only check shared with `legal_commands`).
        if !self.added_kong_would_pass(by, tile) {
            return Err(CommandError::InvalidTile { by, tile });
        }
        let step = self.state.seq + 1;
        self.state.seq = step;
        // The fourth tile leaves the hand — it is pending until the
        // pass-all resolution upgrades the pung.
        self.state.players[index]
            .hand
            .remove(tile)
            .expect("the fourth tile was just checked to be in the hand");
        // FR-K5: the double kong — the fourth tile came itself from a
        // kong replacement (the tile's provenance: the state's fact).
        // Set here, read by the tsumo path, cleared by the konger's
        // next discard.
        let is_double = self.state.last_kong_replacement[index] == Some(tile);
        self.state.double_kong_pending = is_double;
        if is_double {
            // The tracked replacement is the pending fourth tile —
            // it leaves the hand with the declaration (the
            // provenance is consumed).
            self.state.last_kong_replacement[index] = None;
        }
        self.state.phase = Phase::RobKongClaims {
            // The canonical base ID of the konged kind (the kind's
            // four copies are interchangeable).
            tile: TileId(kind_index(tile) as u16 * 4),
            konger: by,
            added: true,
        };
        // FR-K3 (T4.2.1 part 3): the rob-win eligibility — each
        // non-konger seat's 13-tile hand plus the pending fourth
        // tile is a winning shape at the minimum faan. The boat rule
        // does not apply (the robbed tile is a kong tile, not a
        // discard), and the konger itself is never eligible (it
        // declared the kong).
        let mut eligible = [false; 4];
        for (i, seat_eligible) in eligible.iter_mut().enumerate() {
            let seat = Seat::from_index(i).expect("seat index is in 0..4");
            *seat_eligible = seat != by && self.rob_would_win(seat, tile, by);
        }
        self.state.rob_kong = Some(RobKong {
            answered: [false; 4],
            eligible,
        });
        Ok(vec![Event {
            seq: step,
            kind: EventKind::AddedKong { by, tile },
        }])
    }

    /// The concealed-kong formation (T4.2.1 part 1, FR-K2, FR-K1):
    /// the konger's four copies leave its hand and join the concealed
    /// kong meld (no source — the tiles never touched a river); the
    /// konger then draws its kong replacement from the tail (FR-K1):
    /// a flower is exposed and re-replaced like any replacement, and
    /// a tail that is exhausted (D1) ends the hand in an explicit
    /// `Terminal(Draw)` — never a panic. Otherwise the konger holds
    /// the turn with the replacement (`InTurn { Tail }`, D2) and acts
    /// normally: its following discard opens its own claims phase.
    ///
    /// Shared by the two formation paths (the rob flag off: the
    /// declaration forms the kong immediately; the rob flag on: the
    /// pass-all resolution does), called with the declaration's
    /// `step`: the [`EventKind::ConcealedKong`] event was already
    /// emitted by the declaration, and this transition appends the
    /// replacement's `FlowerExposed` events (if any) and the
    /// tile-less `Drew` — or the `Terminal` when the tail is
    /// exhausted (one engine step, FR-B4, like the open-kong
    /// resolution).
    fn form_concealed_kong(&mut self, konger: Seat, tile: TileKind, step: u64) -> Vec<Event> {
        let index = konger.index();
        // The konger's four copies leave its hand.
        for _ in 0..4 {
            self.state.players[index]
                .hand
                .remove(tile)
                .expect("the konger holds the four copies (the declaration check)");
        }
        // FR-K5: a kong of the tracked kind takes the provenance
        // with it (the replacement below re-tracks the new kind).
        if self.state.last_kong_replacement[index] == Some(tile) {
            self.state.last_kong_replacement[index] = None;
        }
        self.state.players[index].melds.push(Meld {
            kind: MeldKind::Kong { concealed: true },
            tile,
            source: None,
        });
        self.kong_replacement_draw(konger, step)
    }

    /// The kong replacement draw from the tail (FR-K1, A2/D1) — the
    /// shared tail pattern of every kong: a flower is exposed and
    /// re-replaced until a non-flower enters the konger's hand, a
    /// tail that is exhausted (the 9th and later tail draws can
    /// legitimately cross the streams) ends the hand in a draw — an
    /// explicit outcome, never a panic — and otherwise the konger
    /// holds the turn with the replacement (`InTurn { konger, Tail }`,
    /// D2). Returns the step's events (the [`EventKind::FlowerExposed`]
    /// chain and the tile-less [`EventKind::Drew`], or the
    /// [`EventKind::Terminal`] when the tail is exhausted); the caller
    /// has already formed the meld.
    fn kong_replacement_draw(&mut self, konger: Seat, step: u64) -> Vec<Event> {
        let index = konger.index();
        let mut events = Vec::new();
        let mut kind = match self.state.wall.draw_tail() {
            Err(WallExhausted) => {
                self.state.phase = Phase::Terminal(Outcome::Draw);
                events.push(Event {
                    seq: step,
                    kind: EventKind::Terminal {
                        outcome: Outcome::Draw,
                    },
                });
                self.state.debug_assert_invariants();
                return events;
            }
            Ok(id) => id.kind(),
        };
        while let TileKind::Flower(flower) = kind {
            self.state.players[index].flowers.push(flower);
            events.push(Event {
                seq: step,
                kind: EventKind::FlowerExposed { by: konger, flower },
            });
            match self.state.wall.draw_tail() {
                Err(WallExhausted) => {
                    self.state.phase = Phase::Terminal(Outcome::Draw);
                    events.push(Event {
                        seq: step,
                        kind: EventKind::Terminal {
                            outcome: Outcome::Draw,
                        },
                    });
                    self.state.debug_assert_invariants();
                    return events;
                }
                Ok(id) => kind = id.kind(),
            }
        }
        self.state.players[index]
            .hand
            .add(kind)
            .expect("the loop stops at a non-flower kind");
        self.state.last_draw = Some((konger, TurnSource::Tail));
        // D2: the last tail draw was a kong replacement (the win-
        // condition flags read it, FR-K2; the double-kong fact, FR-K5,
        // reads the same field).
        self.state.last_tail_draw_was_kong = true;
        // FR-K5: the replacement's provenance — the double-kong fact
        // is judged against this kind at the next added-kong
        // declaration (the fourth tile is the kong's own replacement
        // exactly when this equals the konged kind).
        self.state.last_kong_replacement[index] = Some(kind);
        self.state.phase = Phase::InTurn {
            seat: konger,
            source: TurnSource::Tail,
        };
        events.push(Event {
            seq: step,
            kind: EventKind::Drew { by: konger },
        });
        self.state.debug_assert_invariants();
        events
    }

    /// The pass on a rob claim (T4.2.1 parts 1–2, FR-K3): the sender
    /// (one of the three non-konger seats) declines to rob. The
    /// answer is bookkeeping within the declaration's step (no seq
    /// increment, FR-B4); when every non-konger seat has passed the
    /// phase resolves — the kong forms and the replacement draw
    /// happens within the step (the events carry the declaration's
    /// seq, like the claims-phase resolutions): a concealed kong
    /// forms its meld ([`Self::form_concealed_kong`]); an added kong
    /// upgrades the exposed pung to the face-up kong, absorbing the
    /// pending fourth tile (the provenance rule: face-up, `source:
    /// None`).
    fn rob_pass(
        &mut self,
        by: Seat,
        tile: TileId,
        konger: Seat,
        added: bool,
    ) -> Result<Vec<Event>, CommandError> {
        let cmd = Command::Pass { by };
        // The konger is not a claimant: it declared the kong, it does
        // not answer it — `ClaimUnavailable`, like a claim from a
        // non-eligible seat in the claims phase.
        if by == konger {
            return Err(CommandError::ClaimUnavailable { by, command: cmd });
        }
        let rob = self
            .state
            .rob_kong
            .as_ref()
            .expect("the rob-kong phase always carries its record");
        if rob.answered[by.index()] {
            return Err(CommandError::WrongPhase { by, command: cmd });
        }
        // The answer is bookkeeping within the declaration's step (no
        // seq increment, FR-B4); the resolution (if all three
        // non-konger seats have passed) carries the declaration's seq.
        let step = self.state.seq;
        let mut rob = self
            .state
            .rob_kong
            .take()
            .expect("the rob-kong phase always carries its record");
        rob.answered[by.index()] = true;
        let all_passed = rob.answered.iter().enumerate().all(|(i, &answered)| {
            answered || Seat::from_index(i).expect("seat index is in 0..4") == konger
        });
        self.state.rob_kong = Some(rob);
        if !all_passed {
            // Not every non-konger seat has passed: the phase stays
            // open (a no-event answer — bookkeeping, not a new step).
            return Ok(Vec::new());
        }
        // Every non-konger seat passed: the kong forms and the
        // replacement draw happens; the record is dropped (the phase
        // leaves `RobKongClaims`).
        self.state.rob_kong = None;
        if added {
            // Part 2 (added kong): the exposed pung is upgraded to a
            // face-up kong, absorbing the pending fourth tile (FR-K1).
            // Provenance rule: an added kong is face-up with
            // `source: None` — the pung's discarder source is dropped
            // (the meld is now a kong: an open kong keeps its
            // discarder, a concealed or added kong has none).
            let player = &mut self.state.players[konger.index()];
            let meld = player
                .melds
                .iter_mut()
                .find(|m| matches!(m.kind, MeldKind::Pung) && m.tile == tile.kind())
                .expect("the declaration validated the exposed pung");
            meld.kind = MeldKind::Kong { concealed: false };
            meld.source = None;
            Ok(self.kong_replacement_draw(konger, step))
        } else {
            Ok(self.form_concealed_kong(konger, tile.kind(), step))
        }
    }

    /// The rob win (T4.2.1 part 3, FR-K3): the sender (an eligible
    /// non-konger seat) wins on the kong — an **added** kong: the
    /// sender's 13-tile hand plus the kong's tile is a winning shape
    /// at the minimum faan; a **concealed** kong (part 3b, FR-K4):
    /// the orphans-only shape (the sender's 13-tile hand plus the
    /// kong's tile is the thirteen orphans). The win resolves the
    /// phase **immediately** (D7), like a ron: the winner set is
    /// every eligible non-passed seat, independent of which eligible
    /// seat sent the `Win` — `multiple_winners` → all of them win
    /// (一炮多響, D8); otherwise the nearest counterclockwise winner
    /// from the konger wins alone. A non-eligible seat — including
    /// the konger, which is not a claimant — is `ClaimUnavailable`,
    /// like a claim in the claims phase from a seat with no options;
    /// an already-passed seat is `WrongPhase` (the rob is committed).
    ///
    /// For a **concealed** kong the tile was never removed from the
    /// konger's hand (part 1's bookkeeping) — it stays there, and
    /// the winner's completed hand is its 13 tiles plus the robbed
    /// tile (the kind is duplicated at the terminal; the state's
    /// `concealed_rob_konger` records the konger so the invariants
    /// account for it, FR-K4).
    fn rob_win(
        &mut self,
        by: Seat,
        tile: TileId,
        konger: Seat,
        added: bool,
    ) -> Result<Vec<Event>, CommandError> {
        let cmd = Command::Win { by };
        // The konger is not a claimant (it declared the kong);
        // every other seat is gated on the stored rob-win
        // eligibility (added: the winning shape at the minimum faan;
        // concealed: the orphans-only shape, part 3b).
        if by == konger {
            return Err(CommandError::ClaimUnavailable { by, command: cmd });
        }
        let rob = self
            .state
            .rob_kong
            .as_ref()
            .expect("the rob-kong phase always carries its record");
        if rob.answered[by.index()] {
            return Err(CommandError::WrongPhase { by, command: cmd });
        }
        if !rob.eligible[by.index()] {
            return Err(CommandError::ClaimUnavailable { by, command: cmd });
        }
        // The win resolves within the declaration's step (D7): the
        // `Terminal` carries the declaration's seq — the rob answers
        // are bookkeeping, not separate steps (FR-B4), so no seq
        // increment (like the ron, the event stream and seq
        // progression match the no-claim fast path exactly).
        let step = self.state.seq;
        let outcome = self.resolve_rob_kong(tile, konger);
        // FR-K4 (part 3b): a rob of a concealed kong keeps the
        // konger's four tiles in its hand — record the konger so the
        // invariants account for the duplication and the konger's
        // 14-tile hand at the terminal.
        if !added {
            self.state.concealed_rob_konger = Some(konger);
        }
        // The replayable rob event (one per winner, D8, in seat
        // order) precedes the `Terminal` in the step: who won, on
        // whose kong, and the tile. The tile is public here: an added
        // kong is face-up (FR-K1), and for a concealed kong the win
        // is the moment the kind becomes public — the terminal reveal
        // (FR-K4's legitimate exception).
        let mut events = Vec::new();
        if let Outcome::Win { winners, .. } = &outcome {
            for winner in winners {
                events.push(Event {
                    seq: step,
                    kind: EventKind::RobKongWin {
                        winner: winner.winner,
                        konger,
                        tile: tile.kind(),
                    },
                });
            }
        }
        events.push(Event {
            seq: step,
            kind: EventKind::Terminal { outcome },
        });
        Ok(events)
    }

    /// The rob-win resolution (T4.2.1 part 3, FR-K3, D7): the winner
    /// set is every eligible seat that has not passed, independent of
    /// command arrival order (the `Win` sender is one of them — an
    /// eligible seat's answers are still pending, and they win
    /// unless they have passed). `multiple_winners` → all of them
    /// win (一炮多響, D8 — the same rule as the rons); otherwise the
    /// nearest counterclockwise winner from the konger wins alone.
    /// Each winner is scored through E2 as a ron of the kong's tile
    /// (the konger as the dealer-in, `via_rob_kong: true`, the
    /// `robbed_kong` flag); the outcome's `transfers` is the sum of
    /// the winners' payouts (zero-sum, paid by the konger per the
    /// ron payer rule — no liability, FR-N2).
    ///
    /// The robbed tile leaves the phase: each winner takes it into
    /// its hand (a multi-winner rob duplicates the single physical
    /// tile, one per winner — the tile-conservation invariant
    /// accounts for the duplication, like the multi-winner ron). For
    /// an **added** kong the pending fourth tile (out of the konger's
    /// hand at the declaration) is taken this way, and the konger's
    /// exposed pung survives untouched (it is not upgraded to a kong
    /// — the hand ends before the pass-all upgrade, and no
    /// replacement is drawn). For a **concealed** kong (part 3b,
    /// FR-K4) the four tiles never left the konger's hand, so they
    /// stay there — the robbed kind is duplicated in the konger's
    /// hand and each winner's completed hand (the state's
    /// `concealed_rob_konger` records the konger so the invariants
    /// account for it).
    fn resolve_rob_kong(&mut self, tile: TileId, konger: Seat) -> Outcome {
        let rob = self
            .state
            .rob_kong
            .take()
            .expect("the rob-kong phase always carries its record");
        // The winner set: every eligible seat that has not passed.
        let is_winner = |seat: &Seat| rob.eligible[seat.index()] && !rob.answered[seat.index()];
        let all: Vec<Seat> = (0..4)
            .filter_map(Seat::from_index)
            .filter(|seat| is_winner(seat))
            .collect();
        let winners: Vec<Seat> = if self.state.rules.multiple_winners {
            all
        } else {
            // The nearest counterclockwise winner from the konger
            // (D8, like the rons' 截胡): the first winner in play
            // order after the konger.
            let mut current = konger;
            let mut chosen = None;
            for _ in 0..3 {
                current = current.next();
                if is_winner(&current) {
                    chosen = Some(current);
                    break;
                }
            }
            // The rob claimant is always a winner, so this is set.
            vec![chosen.expect("the rob claimant is in the winner set")]
        };
        // Score each winner as a rob of the kong (E2) and sum the
        // payouts (the konger pays per the ron payer rule —
        // `dealer_in` is the konger).
        let source = WinSource::Ron {
            dealer_in: konger,
            via_rob_kong: true,
        };
        let mut scored: Vec<Winner> = Vec::with_capacity(winners.len());
        let mut transfers = [Points::new(0); 4];
        for winner in &winners {
            let w = self.score_rob(*winner, tile.kind(), konger);
            let pay = payout(*winner, w.total, &self.state.rules, &source)
                .expect("a validated ruleset makes every rob split exact");
            for (mine, theirs) in transfers.iter_mut().zip(pay.transfers) {
                *mine += theirs;
            }
            scored.push(w);
        }
        let outcome = Outcome::Win {
            winners: scored,
            transfers,
        };
        // The pending fourth tile leaves the phase: each winner takes
        // the robbed tile into its hand (after all the scoring — the
        // scored hands are the 13-tile hands plus the tile).
        for winner in &winners {
            self.state.players[winner.index()]
                .hand
                .add(tile.kind())
                .expect("a non-flower kong tile is accepted");
        }
        self.state.phase = Phase::Terminal(outcome.clone());
        outcome
    }

    /// Score one winner's rob of the kong through E2 (T4.2.1 part
    /// 3): the completed hand (the winner's 13-tile hand plus the
    /// robbed tile), the best shape, the faan total, and the points
    /// value. The minimum-fan check is guaranteed by the eligibility
    /// (a winner is rob-eligible); the win source is the ron with
    /// `via_rob_kong: true` (the konger as the dealer-in — the
    /// payer) and the `robbed_kong` flag (the
    /// [`FanName::RobTheKong`] fan); no other flag applies (the
    /// winning tile is neither a discard nor a replacement draw, and
    /// a rob is not self-drawn — `SelfPick` does not score).
    fn score_rob(&self, winner: Seat, tile: TileKind, konger: Seat) -> Winner {
        let player = &self.state.players[winner.index()];
        let mut completed_hand = player.hand;
        completed_hand
            .add(tile)
            .expect("a non-flower kong tile is accepted");
        let completed = CompletedHand::new(completed_hand, player.melds.clone())
            .expect("a winner holds a complete hand");
        let source = WinSource::Ron {
            dealer_in: konger,
            via_rob_kong: true,
        };
        let flags = WinFlags {
            robbed_kong: true,
            ..WinFlags::default()
        };
        let broke_menzen = self.concealed_kong_broke_menzen(winner);
        let choice = best_scoring_shape(
            &completed,
            seat_wind_of(winner),
            self.state.round_wind,
            &player.flowers,
            source,
            flags,
            broke_menzen,
        )
        .expect("a winner admits a winning shape");
        let ctx = FaanContext {
            hand: &completed,
            best: choice.as_borrowed(),
            seat_wind: seat_wind_of(winner),
            round_wind: self.state.round_wind,
            flowers: &player.flowers,
            source,
            flags,
            concealed_kong_broke_menzen: broke_menzen,
        };
        let total = total_fan(&ctx, self.state.rules.fan_cap);
        Winner {
            winner,
            items: total.items,
            total: total.total,
            points: payout(winner, total.total, &self.state.rules, &source)
                .expect("a validated ruleset makes every rob split exact")
                .points,
        }
    }

    /// The auto-advance after a discard (FR-L1, FR-L2): the next seat
    /// draws from the **head**; a flower is exposed and tail-replaced,
    /// repeating while the replacements are flowers, until a
    /// non-flower enters the hand; a head that is exhausted before a
    /// non-flower draw ends the hand in a draw (FR-L4).
    ///
    /// Returns the step's events after the `Discard`: each
    /// [`EventKind::FlowerExposed`] in exposure order, then the
    /// tile-less [`EventKind::Drew`] — or the
    /// [`EventKind::Terminal`] `Draw` when the head is exhausted. All
    /// carry `step` (one engine step, FR-B4).
    ///
    /// The turn's [`TurnSource`] is the stream that supplied the tile
    /// the seat now holds: `Head` for a plain head draw, `Tail` when
    /// the turn's final tile is a flower replacement (FR-L2) — the
    /// same distinction `last_draw` records for the win-condition
    /// flags (T3.2.3).
    fn advance_after_discard(&mut self, from: Seat, step: u64) -> Vec<Event> {
        let next = seat_after(from, 1);
        let mut events = Vec::new();

        let drawn = match self.state.wall.draw_head() {
            Err(WallExhausted) => {
                // FR-L4: no live tile left for the next seat — the
                // hand ends in a draw (no score change).
                self.state.phase = Phase::Terminal(Outcome::Draw);
                events.push(Event {
                    seq: step,
                    kind: EventKind::Terminal {
                        outcome: Outcome::Draw,
                    },
                });
                return events;
            }
            Ok(id) => id,
        };

        // The flower loop (FR-L2): expose and tail-replace until a
        // non-flower enters the hand. Bounded: at most 8 flowers
        // exist, and every replacement consumes one. (A tail that is
        // exhausted mid-loop — reachable once kong replacements share
        // the tail stream, T4.1.1 part 2, D1 — ends the hand in an
        // explicit draw, never a panic.)
        let mut kind = drawn.kind();
        let mut source = TurnSource::Head;
        while let TileKind::Flower(flower) = kind {
            self.state.players[next.index()].flowers.push(flower);
            events.push(Event {
                seq: step,
                kind: EventKind::FlowerExposed { by: next, flower },
            });
            match self.state.wall.draw_tail() {
                Err(WallExhausted) => {
                    // D1: the tail stream is exhausted — the hand
                    // ends in a draw (an explicit outcome, never a
                    // panic).
                    self.state.phase = Phase::Terminal(Outcome::Draw);
                    events.push(Event {
                        seq: step,
                        kind: EventKind::Terminal {
                            outcome: Outcome::Draw,
                        },
                    });
                    return events;
                }
                Ok(replacement) => {
                    // D2: this tail draw is a flower replacement (the
                    // kong-replacement fact is cleared; the win-
                    // condition flags read it, FR-K2).
                    self.state.last_tail_draw_was_kong = false;
                    source = TurnSource::Tail;
                    kind = replacement.kind();
                }
            }
        }
        self.state.players[next.index()]
            .hand
            .add(kind)
            .expect("the loop stops at a non-flower kind");
        self.state.last_draw = Some((next, source));

        // The turn has returned to the dealer: the go-round
        // completes (FR-P5 lap bookkeeping, with the boat-rule
        // passed kinds cleared for the new lap).
        if next == self.state.dealer {
            self.state.lap += 1;
            self.state.passed_wins = std::array::from_fn(|_| BTreeSet::new());
        }

        self.state.phase = Phase::InTurn { seat: next, source };
        events.push(Event {
            seq: step,
            kind: EventKind::Drew { by: next },
        });
        events
    }

    /// The tsumo transition (T3.2.3, FR-C2, FR-V2/V3/V5, FR-N1,
    /// FR-K2): the in-turn seat declares a self-drawn win on its 14th
    /// tile.
    ///
    /// The completed hand (14 concealed + the melds — empty in Epic 3,
    /// claims are structurally absent) is scored through the E2
    /// pipeline: the best-scoring shape over all decompositions and
    /// special shapes (FR-V6, [`best_scoring_shape`]) → [`total_fan`]
    /// → the minimum-fan check (the post-cap total against
    /// `Ruleset::min_fan`, FR-V2).
    ///
    /// - **No winning shape at all, or a total below `min_fan`** → a
    ///   false win (FR-N1): the hand ends in `Terminal(FalseWin { by,
    ///   penalty })` with the ruleset's [`false_win_penalty`] transfers
    ///   (the offender-relative array mapped onto the seats). The hand
    ///   is **terminal** — replaying it with the same wall is the
    ///   match layer's job (FR-M4, T5.1.1), not the engine's.
    /// - **A valid win** → `Outcome::Win`: the tsumo split
    ///   ([`payout`]) plus the [`apply_liability`] hook (FR-N2,
    ///   T2.3.2 — wired into every tsumo win; dormant in Epic 3, where
    ///   no melds can exist and `liability` never finds a claimed
    ///   set).
    ///
    /// One engine step: the single [`EventKind::Terminal`] event it
    /// emits carries the step's `seq` (FR-B4) — the same pattern the
    /// exhaustion `Draw` transition uses.
    ///
    /// The validation pipeline itself (shape + minimum faan) lives
    /// in [`Self::tsumo_validation`], shared with
    /// [`Self::legal_commands`].
    fn tsumo(&mut self, by: Seat) -> Result<Vec<Event>, CommandError> {
        let player = &self.state.players[by.index()];
        // The completed hand: the 14 concealed tiles plus the melds
        // (empty in Epic 3). The in-turn seat always holds 14
        // (invariant), so this only guards a corrupt state. The check
        // runs before the `seq` increment so a rejected command
        // leaves the state byte-identical (FR-L5) and the step
        // counter advances once per successful step (FR-B4) — the
        // same pattern as `discard`.
        let completed = CompletedHand::new(player.hand, player.melds.clone())
            .map_err(|_| CommandError::HandNotComplete { by })?;

        let step = self.state.seq + 1;
        self.state.seq = step;

        let rules = &self.state.rules;
        // The win-condition flags the engine owns (FR-V3, FR-K2,
        // FR-K6 — the `fans` module treats them as opaque data and
        // never re-derives them).
        let flags = self.tsumo_flags(by);
        // FR-V6 (T4.2.1 part 1): a concealed kong breaks the menzen
        // when the rule is on (the flag is read from the winner's
        // own melds).
        let broke_menzen = self.concealed_kong_broke_menzen(by);

        let outcome = match self.tsumo_validation(by) {
            // No winning shape, or below the minimum faan (FR-V2):
            // a false win (FR-N1) — an `Outcome`, not a
            // `CommandError` (on the claims side a below-minimum ron
            // fails eligibility and is `ClaimUnavailable`; the
            // reserved `BelowMinimumFaan` variant is never
            // constructed). The comparison reuses the already-
            // computed post-cap total — the same check
            // `fans::meets_minimum` performs for its other callers.
            // (A non-complete hand was rejected above, before the
            // step.)
            None => Outcome::FalseWin {
                by,
                penalty: false_win_transfers(&self.state, by),
            },
            Some((choice, total)) => {
                // A valid win (FR-V5): the tsumo split, with the
                // liability hook wired in (FR-N2, T2.3.2). The
                // context is rebuilt over the same completed hand
                // (the shared check computed its own copy).
                let ctx = FaanContext {
                    hand: &completed,
                    best: choice.as_borrowed(),
                    seat_wind: seat_wind_of(by),
                    round_wind: self.state.round_wind,
                    flowers: &player.flowers,
                    source: WinSource::Tsumo,
                    flags,
                    concealed_kong_broke_menzen: broke_menzen,
                };
                let mut pay = payout(by, total.total, rules, &WinSource::Tsumo)
                    .expect("a validated ruleset makes every tsumo split exact (base % 4 == 0)");
                apply_liability(&mut pay, liability(&ctx, rules));
                Outcome::Win {
                    winners: vec![Winner {
                        winner: by,
                        items: total.items,
                        total: total.total,
                        points: pay.points,
                    }],
                    transfers: pay.transfers,
                }
            }
        };

        self.state.phase = Phase::Terminal(outcome.clone());
        Ok(vec![Event {
            seq: step,
            kind: EventKind::Terminal { outcome },
        }])
    }

    /// The tsumo validation (the E2 pipeline: shape + minimum faan)
    /// as a read-only projection: the post-cap total of `seat`'s
    /// best-scoring winning shape, or `None` when the seat cannot
    /// declare a tsumo (a non-complete hand, no winning shape, or a
    /// total below `min_fan`). Shared by the tsumo command path
    /// (which scores the `Some` result into the `Win` outcome) and
    /// [`Engine::legal_commands`] (which only asks whether it is
    /// `Some`).
    fn tsumo_validation(&self, seat: Seat) -> Option<(BestShapeChoice, FaanTotal)> {
        let player = &self.state.players[seat.index()];
        // The completed hand: the concealed tiles plus the melds. The
        // in-turn seat always holds 14 (invariant), so this only
        // guards a corrupt state.
        let Ok(completed) = CompletedHand::new(player.hand, player.melds.clone()) else {
            return None;
        };
        // The win-condition flags the engine owns (FR-V3, FR-K2,
        // FR-K6 — the `fans` module treats them as opaque data and
        // never re-derives them).
        let flags = self.tsumo_flags(seat);
        // FR-V6 (T4.2.1 part 1): a concealed kong breaks the menzen
        // when the rule is on (the flag is read from the winner's
        // own melds).
        let broke_menzen = self.concealed_kong_broke_menzen(seat);
        self.tsumo_win_validation(
            &completed,
            seat_wind_of(seat),
            &player.flowers,
            flags,
            broke_menzen,
        )
    }

    /// The E2 win pipeline (shape + minimum faan) as a pure read over
    /// a completed hand: the post-cap total of the hand's
    /// best-scoring winning shape under the given win-condition
    /// inputs, or `None` when the hand admits no winning shape or its
    /// best total is below the ruleset's `min_fan`.
    ///
    /// The shared core of [`Engine::tsumo_validation`] (an in-turn
    /// tsumo — the engine's tsumo flags, FR-V3/FR-K2/FR-K6) and
    /// [`Engine::tenpai`] (a hypothetical plain tsumo on the waited
    /// tile — all-false flags): the same best-shape selection
    /// ([`best_scoring_shape`]), the same post-cap total
    /// ([`total_fan`]), and the same minimum-fan gate (the
    /// post-cap comparison [`meets_minimum`] performs for its other
    /// callers).
    ///
    /// The name is deliberate: the core fixes
    /// [`WinSource::Tsumo`] — a ron-shaped scoring (no `SelfPick`,
    /// a discarder) must NOT route through it; the ron-side
    /// eligibility checks keep their own source-specific pipeline.
    fn tsumo_win_validation(
        &self,
        completed: &CompletedHand,
        seat_wind: Honor,
        flowers: &[Flower],
        flags: WinFlags,
        concealed_kong_broke_menzen: bool,
    ) -> Option<(BestShapeChoice, FaanTotal)> {
        let Some(choice) = best_scoring_shape(
            completed,
            seat_wind,
            self.state.round_wind,
            flowers,
            WinSource::Tsumo,
            flags,
            concealed_kong_broke_menzen,
        ) else {
            // No winning shape at all (FR-V2).
            return None;
        };
        let ctx = FaanContext {
            hand: completed,
            best: choice.as_borrowed(),
            seat_wind,
            round_wind: self.state.round_wind,
            flowers,
            source: WinSource::Tsumo,
            flags,
            concealed_kong_broke_menzen,
        };
        let total = total_fan(&ctx, self.state.rules.fan_cap);
        // Below the minimum faan (FR-V2) — the same check `fans::
        // meets_minimum` performs for its other callers (the
        // comparison is against the post-cap total).
        (total.total >= self.state.rules.min_fan).then_some((choice, total))
    }

    /// Whether a concealed-kong declaration of `tile` by `seat`
    /// would pass the declaration check (the seat holds all four
    /// copies of the kind) — the read-only form of the check the
    /// declaration handler rejects with `InvalidTile`, shared with
    /// [`Engine::legal_commands`].
    fn concealed_kong_would_pass(&self, seat: Seat, tile: TileKind) -> bool {
        self.state.players[seat.index()].hand.get(tile) == 4
    }

    /// Whether an added-kong declaration of `tile` by `seat` would
    /// pass the declaration check (an exposed pung of the kind and a
    /// fourth copy in the concealed hand) — the read-only form of
    /// the check the declaration handler rejects with `InvalidTile`,
    /// shared with [`Engine::legal_commands`].
    fn added_kong_would_pass(&self, seat: Seat, tile: TileKind) -> bool {
        let player = &self.state.players[seat.index()];
        player
            .melds
            .iter()
            .any(|m| matches!(m.kind, MeldKind::Pung) && m.tile == tile)
            && player.hand.get(tile) > 0
    }

    /// Whether the seat's menzen has been broken by a concealed kong
    /// (FR-V6, T4.2.1 part 1): the rule
    /// (`Ruleset::concealed_kong_breaks_concealed_hand`) is on and the
    /// seat holds an exposed concealed-kong meld. Read from the
    /// winner's own bookkeeping (a concealed kong can only exist in
    /// its owner's melds) and wired into `best_scoring_shape` and the
    /// `FaanContext` at every win-scoring site (the tsumo, the ron
    /// eligibility, the ron resolution) — no scoring logic changes in
    /// this pass; the double-kong fact (T4.2.1 part 2, FR-K5) rides
    /// the tsumo flags, not this one.
    fn concealed_kong_broke_menzen(&self, seat: Seat) -> bool {
        self.state.rules.concealed_kong_breaks_concealed_hand
            && self.state.players[seat.index()]
                .melds
                .iter()
                .any(|m| matches!(m.kind, MeldKind::Kong { concealed: true }))
    }

    /// The win-condition flags of a tsumo by `seat` (the engine-owned
    /// win-condition data for the E2 pipeline — the `fans` module
    /// treats it as opaque inputs).
    fn tsumo_flags(&self, seat: Seat) -> WinFlags {
        WinFlags {
            // Last catch (FR-K6): the winning tile was the last
            // live-wall tile — the live wall is empty **and** the
            // turn's final draw came from the head stream (`Head` is
            // the source of `last_draw`; a flower head-draw flips it
            // to `Tail`). An empty live wall alone does not qualify:
            // when the last live tile is a flower, the seat's 14th
            // tile is a flower replacement from the tail — a
            // `WinOnKong` win, never a last-catch win.
            last_tile: self.state.wall.live_remaining() == 0
                && matches!(
                    self.state.last_draw,
                    Some((s, TurnSource::Head)) if s == seat
                ),
            // Heavenly hand (FR-V3): the dealer won on the initial
            // deal, before any discard — an empty river is the most
            // direct check.
            heavenly: seat == self.state.dealer && self.state.discards.iter().all(Vec::is_empty),
            // Win-condition fans on a replacement draw (FR-K2, D2):
            // the winning tile was the seat's tail replacement draw —
            // a flower replacement or a kong replacement (`TurnSource`
            // is the unified replacement source; the replacement kind
            // is the state's fact). A tsumo on the kong replacement
            // scores the WinOnKong fan (T4.1.1 part 2).
            on_flower_replacement: self.state.last_draw == Some((seat, TurnSource::Tail))
                && !self.state.last_tail_draw_was_kong,
            on_kong_replacement: self.state.last_draw == Some((seat, TurnSource::Tail))
                && self.state.last_tail_draw_was_kong,
            // FR-K5 (T4.2.1 part 2): the double kong (kong-on-kong)
            // — the tsumo is on an added kong's replacement, and that
            // added kong was declared on a kong replacement itself
            // (the pending double-kong fact, set at the declaration,
            // cleared by the konger's next discard). A tsumo here
            // scores `KongOnKong` (8) instead of `WinOnKong` (1) —
            // the fan predicates key off this flag; the double kong
            // is scoped to added kongs (a concealed kong never sets
            // the fact).
            on_kong_replacement_of_kong: self.state.double_kong_pending
                && self.state.last_draw == Some((seat, TurnSource::Tail))
                && self.state.last_tail_draw_was_kong,
            earthly: false,
            robbed_kong: false,
        }
    }
}

/// The seat's wind: the [`Honor`] of the same name as the seat (the
/// `hand` module's seat-wind note — the seat winds are the winds of
/// the same names).
fn seat_wind_of(seat: Seat) -> Honor {
    match seat {
        Seat::East => Honor::East,
        Seat::South => Honor::South,
        Seat::West => Honor::West,
        Seat::North => Honor::North,
    }
}

/// The false-win (FR-N1) penalty transfers, per seat: the
/// offender-relative [`false_win_penalty`] array mapped onto the
/// absolute seats — entry 0 onto the offender, entries 1–3 (identical
/// in both penalty modes) onto each of the other three. Zero-sum.
fn false_win_transfers(state: &GameState, by: Seat) -> [Points; 4] {
    let relative = false_win_penalty(&state.rules);
    let mut transfers = [Points::new(0); 4];
    transfers[by.index()] = relative[0];
    for (index, transfer) in transfers.iter_mut().enumerate() {
        if index != by.index() {
            *transfer = relative[1];
        }
    }
    transfers
}

/// The seat `offset` places after `from` in counter-clockwise play
/// order (the play and the deal order — the `deal` module uses the
/// same helper privately).
fn seat_after(from: Seat, offset: usize) -> Seat {
    Seat::from_index((from.index() + offset) % 4).expect("offset is in 0..4")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::KongKind;
    use crate::observation::MeldView;
    use crate::rules::RonPayer;
    use crate::scoring::fans::FanName;
    use crate::tile::{Flower, Honor};

    /// The labeled wall: position `i` holds canonical ID `i` (the
    /// T3.1.1 fixture wall).
    fn labeled_setup() -> HandSetup {
        HandSetup {
            rules: Ruleset::default(),
            round_wind: Honor::East,
            dealer: Seat::East,
            wall: TileId::all(),
            scores: [Points::new(0); 4],
        }
    }

    fn hand_of(names: &[&str]) -> crate::hand::Hand {
        let mut hand = crate::hand::Hand::new();
        for name in names {
            let kind: TileKind = name
                .parse()
                .unwrap_or_else(|e| panic!("test tile name {name:?}: {e}"));
            hand.add(kind).expect("test hands hold no flowers");
        }
        hand
    }

    /// A single-winner [`Outcome::Win`] (the tsumo and single-ron
    /// shape the tests assert).
    fn win_outcome(
        winner: Seat,
        items: Vec<(FanName, u8)>,
        total: u8,
        points: Points,
        transfers: [Points; 4],
    ) -> Outcome {
        Outcome::Win {
            winners: vec![Winner {
                winner,
                items,
                total,
                points,
            }],
            transfers,
        }
    }

    /// T3.2.1 acceptance: `begin_hand` on the labeled wall produces
    /// exactly the T3.1.1 hands, the deal turn, and the deal events.
    #[test]
    fn begin_hand_on_the_labeled_wall_matches_the_deal_fixture() {
        let (engine, events) =
            Engine::begin_hand(labeled_setup()).expect("the default setup is valid");
        let state = engine.state();

        // The T3.1.1 fixture hands (deal.rs::labeled_wall_deals_exact_hands_with_dealer_east).
        assert_eq!(
            state.players[0].hand,
            hand_of(&[
                "1d", "1d", "1d", "1d", "5d", "5d", "5d", "5d", "9d", "9d", "9d", "9d", "4s", "5s"
            ])
        );
        assert_eq!(
            state.players[1].hand,
            hand_of(&[
                "2d", "2d", "2d", "2d", "6d", "6d", "6d", "6d", "1s", "1s", "1s", "1s", "4s"
            ])
        );
        assert_eq!(
            state.players[2].hand,
            hand_of(&[
                "3d", "3d", "3d", "3d", "7d", "7d", "7d", "7d", "2s", "2s", "2s", "2s", "4s"
            ])
        );
        assert_eq!(
            state.players[3].hand,
            hand_of(&[
                "4d", "4d", "4d", "4d", "8d", "8d", "8d", "8d", "3s", "3s", "3s", "3s", "4s"
            ])
        );

        // FR-D3: the dealer is in turn on the deal.
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Deal
            }
        );
        assert_eq!(state.dealer, Seat::East);
        assert_eq!(state.seq, 1, "the deal is step 1 (FR-B4)");
        assert_eq!(state.lap, 0);
        assert!(!state.pending_last_discard);
        assert!(!state.first_dealer_discard_seen);
        assert_eq!(state.last_draw, None);

        // 53 head draws consumed: 130 - 53 live, 14 dead, untouched.
        assert_eq!(state.wall.live_remaining(), 77);
        assert_eq!(state.wall.dead_remaining(), 14);

        // No flowers in this wall: one event, the hand-start.
        assert_eq!(
            events,
            vec![Event {
                seq: 1,
                kind: EventKind::HandStarted {
                    dealer: Seat::East,
                    round_wind: Honor::East
                }
            }]
        );

        // The per-seat observation agrees with the state for the
        // public parts.
        let obs = engine.observe(Seat::East);
        assert_eq!(obs.seat, Seat::East);
        assert_eq!(obs.dealer, Seat::East);
        assert_eq!(obs.round_wind, Honor::East);
        assert_eq!(
            obs.wall,
            WallCounts {
                live_remaining: 77,
                dead_remaining: 14
            }
        );
        assert_eq!(obs.seq, 1);
        assert_eq!(obs.scores, [Points::new(0); 4]);
        assert!(obs.rivers.iter().all(Vec::is_empty));
        assert!(obs.flowers.iter().all(Vec::is_empty));
        assert!(obs.melds.is_empty());
        assert!(obs.current_discard.is_none());
        assert!(obs.my_claims.is_empty());
        assert_eq!(
            obs.phase,
            PhasePublic::InTurn {
                seat: Seat::East,
                source: TurnSource::Deal
            }
        );
        assert_eq!(obs.hand.len(), 14, "the dealer observes 14 tiles");
    }

    /// A deal with flowers in the head zone: the flower passes run to
    /// completion (East collects all 8) and the public event stream
    /// is HandStarted + 8 tile-less-of-replacement FlowerExposed
    /// events, all seq 1.
    #[test]
    fn begin_hand_emits_flower_events_and_completes_the_passes() {
        // Swap positions 0 and 136: Spring enters the deal (East's
        // first tile) and its 1d goes to the dead zone; the dead
        // zone's tail (143 → 137) is all flowers, so East's
        // replacements chain through all 8 flowers and the final
        // replacement is the 1d.
        let mut wall = TileId::all();
        wall.swap(0, 136);
        let mut setup = labeled_setup();
        setup.wall = wall;

        let (engine, events) = Engine::begin_hand(setup).expect("a valid setup");
        let state = engine.state();

        // East exposed every flower, in exposure (pass) order.
        assert_eq!(
            state.players[0].flowers,
            vec![
                crate::tile::Flower::Spring,
                crate::tile::Flower::Bamboo,
                crate::tile::Flower::Chrysanthemum,
                crate::tile::Flower::Orchid,
                crate::tile::Flower::Plum,
                crate::tile::Flower::Winter,
                crate::tile::Flower::Autumn,
                crate::tile::Flower::Summer,
            ]
        );
        assert!(state.players[1..].iter().all(|p| p.flowers.is_empty()));
        // The passes restored the sizes: East 14, the others 13.
        assert_eq!(state.players[0].hand.len(), 14);
        for player in state.players.iter().skip(1) {
            assert_eq!(player.hand.len(), 13);
        }
        // East's final replacement was the 1d from the dead zone.
        assert_eq!(
            state.players[0].hand,
            hand_of(&[
                "1d", "1d", "1d", "1d", "5d", "5d", "5d", "5d", "9d", "9d", "9d", "9d", "4s", "5s"
            ])
        );

        // 53 head draws + 8 tail draws.
        assert_eq!(state.wall.live_remaining(), 77);
        assert_eq!(state.wall.dead_remaining(), 6);

        // The event stream: HandStarted + 8 FlowerExposed, all seq 1,
        // East's flowers in exposure order.
        let mut expected = vec![Event {
            seq: 1,
            kind: EventKind::HandStarted {
                dealer: Seat::East,
                round_wind: Honor::East,
            },
        }];
        for &flower in state.players[0].flowers.iter() {
            expected.push(Event {
                seq: 1,
                kind: EventKind::FlowerExposed {
                    by: Seat::East,
                    flower,
                },
            });
        }
        assert_eq!(events, expected);
    }

    /// The `dead_wall = 8` boundary deal: all 8 flowers parked in the
    /// first 8 wall positions, so the deal's passes make exactly 8
    /// tail draws and consume the entire 8-tile dead zone (the full
    /// tail) without panicking.
    #[test]
    fn a_flower_heavy_deal_at_dead_wall_8_consumes_the_full_dead_zone() {
        // Park all 8 flowers in positions 0–7 (all drawn by the
        // first deal round), displacing the 1d/2d copies to the dead
        // zone (positions 136–143).
        let mut wall = TileId::all();
        for i in 0..8usize {
            wall.swap(i, 136 + i);
        }
        let mut setup = labeled_setup();
        setup.rules.dead_wall = 8;
        setup.wall = wall;

        let (engine, _) = Engine::begin_hand(setup).expect("the boundary deal is valid");
        let state = engine.state();

        // All 8 flowers are exposed: East's first-packet 4 in pass
        // order, South's next 4, none for the other seats.
        assert_eq!(
            state.players[0].flowers,
            vec![
                Flower::Spring,
                Flower::Summer,
                Flower::Autumn,
                Flower::Winter,
            ]
        );
        assert_eq!(
            state.players[1].flowers,
            vec![
                Flower::Plum,
                Flower::Orchid,
                Flower::Chrysanthemum,
                Flower::Bamboo,
            ]
        );
        assert!(state.players[2].flowers.is_empty());
        assert!(state.players[3].flowers.is_empty());

        // The passes restored the sizes: East 14, the others 13.
        assert_eq!(state.players[0].hand.len(), 14);
        for player in state.players.iter().skip(1) {
            assert_eq!(player.hand.len(), 13);
        }

        // 53 head draws + 8 tail draws: head = 53, tail = 135, the
        // entire 8-tile dead zone (positions 136–143) consumed.
        assert_eq!(state.wall.head, 53);
        assert_eq!(state.wall.tail, 135);
        assert_eq!(state.wall.live_remaining(), 83);
        assert_eq!(state.wall.dead_remaining(), 0);
    }

    /// Setup validation: bad rules, a bad wall permutation, and a
    /// dead wall too large to deal from are all refused (FR-E1),
    /// before any state exists.
    #[test]
    fn begin_hand_refuses_invalid_setups() {
        // min_fan above the cap: no hand could ever win.
        let mut setup = labeled_setup();
        setup.rules.min_fan = 14;
        assert_eq!(
            Engine::begin_hand(setup).unwrap_err(),
            InvalidSetup::Rules(InvalidRuleset::MinFanAboveCap {
                min_fan: 14,
                fan_cap: 13
            })
        );

        // Not a permutation: 1d twice, no Bamboo flower.
        let mut setup = labeled_setup();
        setup.wall[143] = TileId(0);
        assert_eq!(
            Engine::begin_hand(setup).unwrap_err(),
            InvalidSetup::Wall(InvalidWall::NotAPermutation)
        );

        // Dead wall 92 leaves 52 live tiles < 53: the deal cannot run.
        let mut setup = labeled_setup();
        setup.rules.dead_wall = 92;
        assert_eq!(
            Engine::begin_hand(setup).unwrap_err(),
            InvalidSetup::InsufficientLiveTiles {
                live: 52,
                dead_wall: 92
            }
        );

        // Dead wall 91 leaves exactly 53: the boundary case deals.
        let mut setup = labeled_setup();
        setup.rules.dead_wall = 91;
        assert!(Engine::begin_hand(setup).is_ok());
    }

    /// The engine's dead bound (FR-K1/FR-D2): the replacement pool
    /// must hold all 8 flowers — `dead_wall = 7` is refused,
    /// `dead_wall = 8` deals. The boundary, both sides pinned (the
    /// mirror of the 91 live-tile boundary above).
    #[test]
    fn begin_hand_refuses_a_dead_wall_too_small_for_the_replacements() {
        // Dead wall 7 holds 7 replacement slots < 8 flowers: refused.
        let mut setup = labeled_setup();
        setup.rules.dead_wall = 7;
        assert_eq!(
            Engine::begin_hand(setup).unwrap_err(),
            InvalidSetup::DeadWallTooSmall { dead_wall: 7 }
        );

        // Dead wall 8 holds exactly 8: the boundary case deals.
        let mut setup = labeled_setup();
        setup.rules.dead_wall = 8;
        assert!(Engine::begin_hand(setup).is_ok());
    }

    /// T3.2.1 acceptance: the information-hiding test — with the
    /// labeled wall's distinct hands, each seat's observation
    /// contains only its own hand's kinds and no other seat's
    /// (FR-B3, §11).
    #[test]
    fn observe_hides_other_seats_concealed_tiles() {
        let (engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let state = engine.state();
        let all = [Seat::East, Seat::South, Seat::West, Seat::North];

        for seat in all {
            let obs = engine.observe(seat);
            let observed: std::collections::BTreeSet<TileKind> =
                obs.hand.iter().map(|id| id.kind()).collect();
            let own: std::collections::BTreeSet<TileKind> = state.players[seat.index()]
                .hand
                .iter()
                .map(|(kind, _)| kind)
                .collect();

            // The observation's hand is exactly the seat's hand.
            assert_eq!(observed, own, "seat {seat:?}: observed hand differs");
            assert_eq!(obs.hand.len(), state.players[seat.index()].hand.len());

            // No other seat's kind-exclusive tiles appear: for every
            // kind only another seat holds, it is absent from the
            // observation's hand.
            for other in all {
                if other == seat {
                    continue;
                }
                let other_kinds: std::collections::BTreeSet<TileKind> = state.players
                    [other.index()]
                .hand
                .iter()
                .map(|(kind, _)| kind)
                .collect();
                for kind in &other_kinds {
                    assert!(
                        own.contains(kind) || !observed.contains(kind),
                        "seat {seat:?}: observation leaks {kind} held by {other:?}"
                    );
                }
            }

            // In this fresh state nothing else in the observation
            // carries tile kinds (rivers, melds, flowers all empty).
            assert!(obs.rivers.iter().all(Vec::is_empty));
            assert!(obs.melds.is_empty());
            assert!(obs.flowers.iter().all(Vec::is_empty));
        }
    }

    /// T3.2.1 acceptance: every illegal command is rejected with its
    /// structured error and leaves the state byte-identical
    /// (FR-L5/FR-E1; snapshot via the Debug format).
    #[test]
    fn illegal_commands_leave_state_byte_identical() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let kind = |name: &str| -> TileKind { name.parse().expect("a tile name") };

        // (command, the error it must produce)
        let cases: [(Command, CommandError); 9] = [
            (
                // A win claim: no claims phase exists (staging).
                Command::Win { by: Seat::East },
                CommandError::WrongPhase {
                    by: Seat::East,
                    command: Command::Win { by: Seat::East },
                },
            ),
            (
                // Tsumo: South is not in turn — the win path exists
                // (T3.2.3), but an out-of-turn seat cannot enter it.
                Command::Tsumo { by: Seat::South },
                CommandError::NotYourTurn {
                    by: Seat::South,
                    in_turn: Seat::East,
                },
            ),
            (
                // Pass: no claims phase (staging).
                Command::Pass { by: Seat::East },
                CommandError::WrongPhase {
                    by: Seat::East,
                    command: Command::Pass { by: Seat::East },
                },
            ),
            (
                // Pung claim: no claims phase (staging).
                Command::Pung { by: Seat::West },
                CommandError::WrongPhase {
                    by: Seat::West,
                    command: Command::Pung { by: Seat::West },
                },
            ),
            (
                // Chow claim: no claims phase (staging).
                Command::Chow {
                    by: Seat::South,
                    run: [kind("1d"), kind("2d"), kind("3d")],
                },
                CommandError::WrongPhase {
                    by: Seat::South,
                    command: Command::Chow {
                        by: Seat::South,
                        run: [kind("1d"), kind("2d"), kind("3d")],
                    },
                },
            ),
            (
                // Kong claim (Open): a claim command with no claims
                // phase open (T4.1.1 part 2 — the claim is live, but
                // only from `ClaimsOpen`).
                Command::Kong {
                    by: Seat::West,
                    kind: KongKind::Open,
                    tile: kind("1d"),
                },
                CommandError::WrongPhase {
                    by: Seat::West,
                    command: Command::Kong {
                        by: Seat::West,
                        kind: KongKind::Open,
                        tile: kind("1d"),
                    },
                },
            ),
            (
                // Added kong: in turn (the deal turn — FR-C8-legal),
                // but East holds no exposed pung of 1d — rejected
                // `InvalidTile` (T4.2.1 part 2: the phase admits the
                // declaration, the handler validates the pung).
                Command::Kong {
                    by: Seat::East,
                    kind: KongKind::Added,
                    tile: kind("1d"),
                },
                CommandError::InvalidTile {
                    by: Seat::East,
                    tile: kind("1d"),
                },
            ),
            (
                // Wrong seat: South sends a discard while East is in
                // turn — the phase is fine, the seat is not.
                Command::Discard {
                    by: Seat::South,
                    tile: kind("2d"),
                },
                CommandError::NotYourTurn {
                    by: Seat::South,
                    in_turn: Seat::East,
                },
            ),
            (
                // Tile not in hand: East holds no 2d.
                Command::Discard {
                    by: Seat::East,
                    tile: kind("2d"),
                },
                CommandError::InvalidTile {
                    by: Seat::East,
                    tile: kind("2d"),
                },
            ),
        ];

        for (cmd, expected) in cases {
            let before = format!("{:?}", engine.state());
            let err = match engine.apply(cmd) {
                Ok(events) => panic!("{cmd:?} must be rejected, got {events:?}"),
                Err(err) => err,
            };
            assert_eq!(err, expected, "wrong error for {cmd:?}");
            // Byte-identical state (FR-L5).
            assert_eq!(
                format!("{:?}", engine.state()),
                before,
                "{cmd:?} must not change the state"
            );
            // The step counter did not advance either.
            assert_eq!(engine.state().seq, 1);
        }
    }

    /// T3.2.2 acceptance: the completed discard transition — river
    /// append with the canonical ID, hand 14 → 13, the auto-advance
    /// (the next seat's head draw, `TurnSource::Head`, `last_draw`),
    /// and the step's events (Discard + the tile-less Drew, one seq).
    #[test]
    fn a_legal_discard_completes_the_turn() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let five_d: TileKind = "5d".parse().expect("a tile name");
        let five_s: TileKind = "5s".parse().expect("a tile name");

        let events = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: five_d,
            })
            .expect("the discard is legal in turn");

        let state = engine.state();
        // River: the canonical base ID of 5d (kind index 4 → base 16).
        assert_eq!(state.discards[0], vec![TileId(16)]);
        for river in state.discards.iter().skip(1) {
            assert!(river.is_empty());
        }
        // East's hand is down to 13; South auto-drew the next head
        // tile (wall index 53 = 5s) and holds 14; the others wait on
        // 13.
        assert_eq!(state.players[0].hand.len(), 13);
        assert_eq!(state.players[1].hand.len(), 14);
        assert_eq!(state.players[1].hand.get(five_s), 1);
        for player in state.players.iter().skip(2) {
            assert_eq!(player.hand.len(), 13);
        }
        // Phase: South in turn on the head draw, with the draw
        // recorded (FR-C8 keys off the source; T3.2.3 off the record).
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Head
            }
        );
        assert_eq!(state.last_draw, Some((Seat::South, TurnSource::Head)));
        assert_eq!(state.seq, 2);

        // The step's events: the discard and the tile-less draw — one
        // step, one seq (FR-B4).
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 2,
                    kind: EventKind::Discard {
                        by: Seat::East,
                        tile: five_d
                    },
                },
                Event {
                    seq: 2,
                    kind: EventKind::Drew { by: Seat::South },
                },
            ]
        );

        // South's observation now shows the public river and its own
        // 14-tile hand (the drawn tile is visible to South only);
        // East's river tile is public to everyone.
        let south = engine.observe(Seat::South);
        assert_eq!(south.rivers[0], vec![TileId(16)]);
        assert_eq!(south.hand.len(), 14);
        let east = engine.observe(Seat::East);
        assert_eq!(east.rivers[0], vec![TileId(16)]);
        assert_eq!(
            east.phase,
            PhasePublic::InTurn {
                seat: Seat::South,
                source: TurnSource::Head
            }
        );
    }

    /// The in-turn seat of a live hand (the tests drive the no-claim
    /// fast path).
    fn in_turn(engine: &Engine) -> Seat {
        match &engine.state().phase {
            Phase::InTurn { seat, .. } => *seat,
            Phase::Terminal(_) => panic!("the hand has ended"),
            Phase::ClaimsOpen { .. } => {
                panic!("a claims phase is open (the no-claim helpers do not drive it)")
            }
            Phase::RobKongClaims { .. } => {
                panic!("a rob-kong phase is open (the no-claim helpers do not drive it)")
            }
        }
    }

    /// The first kind `seat` holds (a deterministic discard).
    fn first_kind_of(engine: &Engine, seat: Seat) -> TileKind {
        engine.state().players[seat.index()]
            .hand
            .iter()
            .next()
            .expect("the in-turn seat holds a tile")
            .0
    }

    /// The first kind `seat` holds other than `excluded` (a
    /// deterministic discard that keeps a specific kind intact).
    fn first_kind_other_than(engine: &Engine, seat: Seat, excluded: TileKind) -> TileKind {
        engine.state().players[seat.index()]
            .hand
            .iter()
            .find(|(kind, _)| *kind != excluded)
            .expect("the seat holds a kind other than the excluded one")
            .0
    }

    /// Pass through an open claims phase on the no-claim path: every
    /// eligible seat passes (the tests narrate "nobody claims"). The
    /// passes are bookkeeping (no events, no seq increment) except the
    /// last, which resolves the phase and emits the continuation at the
    /// discard's step — so the collected event stream is identical to
    /// the no-claim fast path.
    fn pass_through_claims(engine: &mut Engine, events: &mut Vec<Event>) {
        while matches!(engine.state().phase, Phase::ClaimsOpen { .. }) {
            let next = engine
                .state()
                .claims
                .as_ref()
                .and_then(|claims| {
                    (0..4).into_iter().find_map(|i| {
                        let s = Seat::from_index(i).expect("a valid seat");
                        (claims.eligible[s.index()].any() && !claims.answered[s.index()])
                            .then_some(s)
                    })
                })
                .expect("an open claims phase has an eligible seat to pass");
            events.extend(
                engine
                    .apply(Command::Pass { by: next })
                    .expect("a pass on an open claim is always legal"),
            );
        }
    }

    /// Drive `count` no-claim discards (each seat discarding its
    /// first held kind), collecting all their events. Any claims phase
    /// a discard opens is passed through ("nobody claims").
    fn drive_discards(engine: &mut Engine, count: usize) -> Vec<Event> {
        let mut all = Vec::new();
        for _ in 0..count {
            let seat = in_turn(engine);
            let tile = first_kind_of(engine, seat);
            all.extend(
                engine
                    .apply(Command::Discard { by: seat, tile })
                    .expect("a discard is legal in turn"),
            );
            pass_through_claims(engine, &mut all);
        }
        all
    }

    /// Drive the no-claim game to its terminal, collecting the
    /// discards' events (the deal's events are the caller's). Any
    /// claims phase a discard opens is passed through.
    fn drive_until_terminal(engine: &mut Engine) -> Vec<Event> {
        let mut all = Vec::new();
        while !matches!(engine.state().phase, Phase::Terminal(_)) {
            let seat = in_turn(engine);
            let tile = first_kind_of(engine, seat);
            all.extend(
                engine
                    .apply(Command::Discard { by: seat, tile })
                    .expect("a discard is legal in turn"),
            );
            pass_through_claims(engine, &mut all);
        }
        all
    }

    /// T3.2.2 acceptance (AC-1): the no-claim game on a wall whose
    /// dead zone parks all 8 flowers (the labeled wall: flowers at
    /// indices 136..143 inside the dead zone [130, 144)) ends in
    /// `Terminal::Draw` after exactly 53 deal draws + 77 head draws
    /// (130 − 53) — 78 discards total — with an empty score delta.
    #[test]
    fn the_no_claim_game_ends_in_a_draw_at_exhaustion() {
        let (mut engine, deal_events) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let mut events = deal_events;
        events.extend(drive_until_terminal(&mut engine));

        let state = engine.state();
        // The hand ended in a draw (FR-L4) with no score change.
        assert!(matches!(state.phase, Phase::Terminal(Outcome::Draw)));
        for player in &state.players {
            assert_eq!(player.score, Points::new(0), "a draw changes no score");
        }

        // Exactly 78 discards: each of the 77 in-game head draws was
        // followed by a discard, and the 78th (final) discard found
        // the live wall already empty. East and South discard 20
        // times each (the 78th is South's), West and North 19.
        let per_seat: [usize; 4] = [0, 1, 2, 3].map(|i| state.discards[i].len());
        assert_eq!(per_seat, [20, 20, 19, 19]);
        assert_eq!(per_seat.iter().sum::<usize>(), 78);

        // The wall: all 130 live tiles drawn (53 deal + 77 turn),
        // the 14 dead-zone tiles untouched, no flower ever exposed.
        assert_eq!(state.wall.head, 130);
        assert_eq!(state.wall.live_remaining(), 0);
        assert_eq!(state.wall.dead_remaining(), 14);
        assert!(state.players.iter().all(|p| p.flowers.is_empty()));

        // The turn-loop bookkeeping: the final discard is flagged,
        // the dealer has discarded, and the turn lapsed back to the
        // dealer on discards 4, 8, …, 76 — 19 laps.
        assert!(
            state.pending_last_discard,
            "the 78th discard is the final discard"
        );
        assert!(state.first_dealer_discard_seen);
        assert_eq!(state.lap, 19);

        // The event stream: the seq-1 HandStarted, then 77 steps of
        // (Discard, Drew) and the final step (Discard, Terminal) —
        // 157 events, the last at seq 79 (step = the deal + 78
        // discards).
        assert_eq!(events.len(), 157);
        assert!(
            events
                .iter()
                .all(|e| !matches!(e.kind, EventKind::FlowerExposed { .. })),
            "no flower is ever drawn in this wall"
        );
        assert_eq!(
            events.last(),
            Some(&Event {
                seq: 79,
                kind: EventKind::Terminal {
                    outcome: Outcome::Draw
                },
            })
        );
    }

    // ------------------------------------------------------------------
    // T3.2.3 acceptance: the tsumo (win / false win) — four cases
    // ------------------------------------------------------------------

    /// A labeled wall with the given position swaps applied in order
    /// (the fixture walls for the T3.2.3 acceptance — each test
    /// documents its layout above the swap list). All swap lists
    /// below are disjoint pairs.
    fn swapped_wall(swaps: &[(usize, usize)]) -> [TileId; 144] {
        let mut wall = TileId::all();
        for &(a, b) in swaps {
            wall.swap(a, b);
        }
        wall
    }

    /// T3.2.3 acceptance (1): the canonical tsumo — seat East tsumos
    /// on a hand with exactly four fans: the seat-wind pung, the
    /// red-dragon pung, self-drawn, concealed. 4 faan, full spicy,
    /// base 8: 2^4 = 16 points, the tsumo split +24/−8/−8/−8
    /// (points; quarter units in the outcome).
    #[test]
    fn the_canonical_tsumo_scores_exactly_four_fans() {
        // The labeled wall, remixed (disjoint swaps):
        // - East's deal slots: 1d (0), East×3 (1–3), 2s/3s (16–17),
        //   1m/2m (18–19), 3m (32), a 6s (33), Red×3 (34, 35, 52);
        //   slot 48 is the Bamboo flower, whose tail replacement
        //   (143) is the 4s — East exposes exactly one flower, so
        //   no no-flowers fan.
        // - East's tsumo draw (head position 56) is a 6s: it
        //   completes the pair.
        // - Round wind South (not East): the East pung is the seat
        //   wind only — a round wind of East would add a
        //   prevailing-wind fan.
        let wall = swapped_wall(&[
            (1, 108),
            (2, 109),
            (3, 110),
            (16, 40),
            (17, 44),
            (18, 72),
            (19, 76),
            (32, 80),
            (33, 57),
            (34, 124),
            (35, 125),
            (48, 143),
            (52, 126),
        ]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        setup.round_wind = Honor::South;

        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        // East's deal: 1d, East×3, 2s, 3s, 1m, 2m, 3m, 6s, Red×3,
        // plus the Bamboo flower replaced by the 4s (one exposure).
        let state = engine.state();
        assert_eq!(state.players[0].flowers, vec![Flower::Bamboo]);
        assert!(
            state.players[1..].iter().all(|p| p.flowers.is_empty()),
            "no other seat holds a flower"
        );

        // One full go-round of no-claim discards (East, South, West,
        // North) — East's tsumo draw (position 56) is the 6s.
        drive_discards(&mut engine, 4);

        let outcome = win_outcome(
            Seat::East,
            vec![
                (FanName::SeatWind, 1),
                (FanName::RedDragon, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ],
            4,
            Points::new(64),
            [
                Points::new(96),
                Points::new(-32),
                Points::new(-32),
                Points::new(-32),
            ],
        );
        let events = engine
            .apply(Command::Tsumo { by: Seat::East })
            .expect("the tsumo is legal in turn");

        let state = engine.state();
        assert_eq!(state.phase, Phase::Terminal(outcome.clone()));
        // The step's single event: the terminal outcome (step 6: the
        // deal + 4 discards + the tsumo).
        assert_eq!(
            events,
            vec![Event {
                seq: 6,
                kind: EventKind::Terminal {
                    outcome: outcome.clone(),
                },
            }]
        );
        // The engine records no score change (FR-M1: the transfers
        // are data for the match layer).
        for player in &state.players {
            assert_eq!(player.score, Points::new(0));
        }
        // The terminal observation reveals the winner's full
        // concealed hand to every seat.
        let revealed = hand_to_ids(&state.players[Seat::East.index()].hand);
        for seat in [Seat::East, Seat::South, Seat::West, Seat::North] {
            assert_eq!(
                engine.observe(seat).winner_hand,
                Some(revealed.clone()),
                "{seat:?} sees the winner's revealed hand"
            );
        }
    }

    /// T3.2.3 acceptance (2): a tsumo below the minimum — exactly 2
    /// faan (self-drawn + concealed hand, no shape/wind/dragon/
    /// flower fans) is a false win with the default penalty
    /// (PayCapToAll, cap 13, full spicy = 8192 points): −24576 to
    /// the offender, +8192 to each of the other three (points;
    /// quarter units in the outcome).
    #[test]
    fn a_tsumo_below_the_minimum_is_a_false_win() {
        // The labeled wall, remixed (disjoint swaps):
        // - South's deal slots: 1m×3 (4–6), West×3 (7, 20, 21),
        //   North×3 (22, 23, 39), 2s/3s/4s (36–38); slot 49 is the
        //   Bamboo flower, whose tail replacement (143) is the 4s —
        //   South exposes exactly one flower, so no no-flowers fan.
        // - South's draw (head position 53) is a 4s: the hand (chow
        //   234s, chow 123m, West pung, North pung, 4s pair) scores
        //   exactly self-drawn + concealed hand = 2 faan — below
        //   the 3-fan minimum.
        let wall = swapped_wall(&[
            (36, 40),
            (37, 44),
            (38, 48),
            (4, 72),
            (5, 73),
            (6, 74),
            (7, 116),
            (20, 117),
            (21, 118),
            (22, 120),
            (23, 121),
            (39, 122),
            (49, 143),
            (53, 50),
        ]);
        let mut setup = labeled_setup();
        setup.wall = wall;

        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let state = engine.state();
        assert_eq!(state.players[1].flowers, vec![Flower::Bamboo]);
        assert!(
            state.players[0].flowers.is_empty()
                && state.players[2..].iter().all(|p| p.flowers.is_empty()),
            "no other seat holds a flower"
        );

        // East discards; South draws position 53 (a 4s) and declares
        // the tsumo — the hand scores 2 faan, below the minimum.
        drive_discards(&mut engine, 1);

        // Default penalty (PayCapToAll, cap 13, full spicy, base 8):
        // cap = 2^13 = 8192 points = 32768 quarter units; the
        // offender pays each of the other three.
        let outcome = Outcome::FalseWin {
            by: Seat::South,
            penalty: [
                Points::new(32768),
                Points::new(-98304),
                Points::new(32768),
                Points::new(32768),
            ],
        };
        let events = engine
            .apply(Command::Tsumo { by: Seat::South })
            .expect("the tsumo is legal in turn");

        let state = engine.state();
        assert_eq!(state.phase, Phase::Terminal(outcome.clone()));
        assert_eq!(
            events,
            vec![Event {
                seq: 3,
                kind: EventKind::Terminal {
                    outcome: outcome.clone(),
                },
            }]
        );
        // The engine records no score change (FR-M1: the penalty
        // transfers are data for the match layer).
        for player in &state.players {
            assert_eq!(player.score, Points::new(0));
        }
        // The terminal observation reveals the false-winner's hand
        // (the hand that declared the win) to every seat.
        let revealed = hand_to_ids(&state.players[Seat::South.index()].hand);
        for seat in [Seat::East, Seat::South, Seat::West, Seat::North] {
            assert_eq!(
                engine.observe(seat).winner_hand,
                Some(revealed.clone()),
                "{seat:?} sees the false-winner's revealed hand"
            );
        }
    }

    /// T3.2.3 acceptance (3): the heavenly hand — the dealer's
    /// initial 14 tiles win before any discard. Fan list [Heavenly,
    /// SelfPick, ConcealedHand], raw 15, clamped at the 13-fan cap:
    /// 2^13 = 8192 points at full spicy, 384 at half spicy.
    #[test]
    fn the_heavenly_hand_clamps_at_the_fan_cap() {
        // The labeled wall, remixed (disjoint swaps): East's deal
        // slots hold a complete hand on the initial deal — 2d×3
        // (0–2), 9s×2 (3, 19), the 123s chow (16–18), the 456m
        // chow (32–34), 7d×3 (35, 48, 52) — with no flower
        // anywhere in the deal.
        let wall = swapped_wall(&[
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 68),
            (16, 36),
            (17, 37),
            (18, 38),
            (19, 69),
            (32, 84),
            (33, 88),
            (34, 92),
            (35, 24),
            (48, 25),
            (52, 26),
        ]);
        let mut setup = labeled_setup();
        setup.wall = wall;

        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        assert!(
            engine.state().players.iter().all(|p| p.flowers.is_empty()),
            "no flower in the deal"
        );

        // The heavenly hand: the dealer tsumos on the deal turn
        // (source Deal, no discards yet).
        let outcome = win_outcome(
            Seat::East,
            vec![
                (FanName::Heavenly, 13),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ],
            13,
            Points::new(32768),
            [
                Points::new(49152),
                Points::new(-16384),
                Points::new(-16384),
                Points::new(-16384),
            ],
        );
        let events = engine
            .apply(Command::Tsumo { by: Seat::East })
            .expect("the heavenly tsumo is legal on the deal turn");

        let state = engine.state();
        assert_eq!(state.phase, Phase::Terminal(outcome.clone()));
        assert_eq!(
            events,
            vec![Event {
                seq: 2,
                kind: EventKind::Terminal {
                    outcome: outcome.clone(),
                },
            }]
        );

        // Half spicy: the same hand is worth 384 points (the tsumo
        // split +576/−192/−192/−192; quarter units in the outcome).
        let mut setup = labeled_setup();
        setup.wall = wall;
        setup.rules.spicy = crate::rules::Spicy::Half;

        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let outcome = win_outcome(
            Seat::East,
            vec![
                (FanName::Heavenly, 13),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ],
            13,
            Points::new(1536),
            [
                Points::new(2304),
                Points::new(-768),
                Points::new(-768),
                Points::new(-768),
            ],
        );
        engine
            .apply(Command::Tsumo { by: Seat::East })
            .expect("the heavenly tsumo is legal on the deal turn");
        assert_eq!(engine.state().phase, Phase::Terminal(outcome));
    }

    /// T3.2.3 acceptance (4): a tsumo on a flower replacement —
    /// South draws the Spring from the head, exposes it, and the
    /// tail replacement (a 6s) completes the pair: [SelfPick,
    /// ConcealedHand, WinOnKong] = exactly the 3-fan minimum.
    #[test]
    fn a_tsumo_on_a_flower_replacement_wins() {
        // The labeled wall, remixed (disjoint swaps):
        // - South's deal slots: 1m×3 (4–6), West×3 (7, 20, 21),
        //   North×3 (22, 23, 39), 2s/3s/4s (36–38), 6s (49) — no
        //   flower in the deal.
        // - Position 53 (South's draw) is the Spring flower: its
        //   tail replacement (143) is the 6s that completes the
        //   pair.
        let wall = swapped_wall(&[
            (36, 40),
            (37, 44),
            (38, 48),
            (4, 72),
            (5, 73),
            (6, 74),
            (7, 116),
            (20, 117),
            (21, 118),
            (22, 120),
            (23, 121),
            (39, 122),
            (49, 57),
            (53, 136),
            (143, 56),
        ]);
        let mut setup = labeled_setup();
        setup.wall = wall;

        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        assert!(
            engine.state().players.iter().all(|p| p.flowers.is_empty()),
            "no flower in the deal"
        );

        // East discards; South draws the Spring, exposes it, and
        // takes the 6s from the tail.
        drive_discards(&mut engine, 1);
        let state = engine.state();
        assert_eq!(state.players[1].flowers, vec![Flower::Spring]);
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Tail
            }
        );
        assert_eq!(
            state.last_draw,
            Some((Seat::South, TurnSource::Tail)),
            "the 6s was the flower replacement"
        );

        let outcome = win_outcome(
            Seat::South,
            vec![
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
                (FanName::WinOnKong, 1),
            ],
            3,
            Points::new(32),
            [
                Points::new(-16),
                Points::new(48),
                Points::new(-16),
                Points::new(-16),
            ],
        );
        let events = engine
            .apply(Command::Tsumo { by: Seat::South })
            .expect("the tsumo is legal in turn");

        let state = engine.state();
        assert_eq!(state.phase, Phase::Terminal(outcome.clone()));
        assert_eq!(
            events,
            vec![Event {
                seq: 3,
                kind: EventKind::Terminal {
                    outcome: outcome.clone(),
                },
            }]
        );
        // The terminal observation reveals the winner's hand to
        // every seat.
        let revealed = hand_to_ids(&state.players[Seat::South.index()].hand);
        for seat in [Seat::East, Seat::South, Seat::West, Seat::North] {
            assert_eq!(
                engine.observe(seat).winner_hand,
                Some(revealed.clone()),
                "{seat:?} sees the winner's revealed hand"
            );
        }
    }

    /// FR-K6 pinning (positive): a tsumo on the final live tile —
    /// the last head draw of the hand, a non-flower — scores
    /// `LastCatch`: the live wall empties on the head draw and no
    /// flower is involved.
    #[test]
    fn a_tsumo_on_the_final_live_tile_scores_last_catch() {
        // The labeled wall, remixed (disjoint swaps). South's deal
        // (2d×4, 6d×4, 1s×4, 4s) is all low-kind: over the 77
        // no-claim discards South discards its first-held (lowest)
        // tile on each of its 19 turns, and every such discard is a
        // low-kind deal tile or a low-kind draw (3d×4, 2d×2 at
        // draws 14–19) — the winning hand is built entirely from
        // draws. South's in-game draws (positions 53, 57, …, 129):
        // 1–13 hold 5s×3, 6s, 7s, 8s×3, 9m×2, 5m, 6m, 7m; 14–19
        // the low-kind discards; 20 — position 129, the last live
        // tile — the pung-completing 9m, from the head.
        let wall = swapped_wall(&[
            (69, 52),
            (73, 54),
            (77, 64),
            (81, 66),
            (85, 104),
            (101, 106),
            (129, 107),
            (105, 8),
            (109, 9),
            (113, 10),
            (117, 11),
            (121, 2),
            (125, 3),
        ]);
        let mut setup = labeled_setup();
        setup.wall = wall;

        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        assert!(
            engine.state().players.iter().all(|p| p.flowers.is_empty()),
            "no flower in the deal"
        );

        // 77 no-claim discards (steps 2–78). At step 78 South
        // auto-draws the last live tile (position 129, a 9m) from
        // the head.
        drive_discards(&mut engine, 77);
        let state = engine.state();
        assert_eq!(state.wall.live_remaining(), 0);
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Head
            }
        );
        assert_eq!(state.last_draw, Some((Seat::South, TurnSource::Head)));
        assert_eq!(
            state.players[1].hand,
            hand_of(&[
                "5s", "5s", "5s", "6s", "7s", "8s", "8s", "8s", "5m", "6m", "7m", "9m", "9m", "9m"
            ])
        );

        // [NoFlowers, SelfPick, ConcealedHand, LastCatch] = 4 faan →
        // 16 points → +24/−8/−8/−8 (points; quarter units in the
        // outcome).
        let outcome = win_outcome(
            Seat::South,
            vec![
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
                (FanName::LastCatch, 1),
            ],
            4,
            Points::new(64),
            [
                Points::new(-32),
                Points::new(96),
                Points::new(-32),
                Points::new(-32),
            ],
        );
        let events = engine
            .apply(Command::Tsumo { by: Seat::South })
            .expect("the tsumo is legal in turn");

        let state = engine.state();
        assert_eq!(state.phase, Phase::Terminal(outcome.clone()));
        assert_eq!(
            events,
            vec![Event {
                seq: 79,
                kind: EventKind::Terminal {
                    outcome: outcome.clone(),
                },
            }]
        );
    }

    /// FR-K6 pinning (ron — the domain review's missing pin): a ron
    /// on the final discard scores `LastCatch` — the live wall is
    /// exhausted when the 78th discard lands, and the winning tile
    /// is that discard (the pending last-discard fact, FR-K6, covers
    /// the ron path exactly as it covers the tsumo path).
    ///
    /// The wall: West's 13-tile hand at the final discard is
    /// 2m, 3m×3, 4m, 5m, 6m, 7m, 8m, 9m, E×3 — one 2m away from
    /// 22m + 333m + 345m + 789m + EEE. South's final discard (its
    /// 20th, the 78th of the hand) is its first held kind, the 2m.
    /// The six swaps give West its characters (3m at 110/114, 4m–9m
    /// stay canonical at 86–106, 2m at 78, 1m at 74 — discarded
    /// first) and the triple East (108 → 118, 109 → 122, 111 →
    /// 126), and park the 1m that would otherwise reach West's draw
    /// (72 → 130, the dead wall).
    #[test]
    fn a_ron_on_the_final_discard_scores_last_catch() {
        let wall = swapped_wall(&[
            (110, 81),
            (114, 80),
            (118, 108),
            (122, 109),
            (126, 111),
            (72, 130),
        ]);
        let mut setup = labeled_setup();
        setup.wall = wall;

        let (mut engine, _deal_events) = Engine::begin_hand(setup).expect("a valid setup");
        assert!(
            engine.state().players.iter().all(|p| p.flowers.is_empty()),
            "no flower in the deal"
        );

        // 77 no-claim discards (steps 2–78): each seat discards its
        // first held kind; every claims phase a discard opens is
        // passed. The live wall is now empty — South's next discard
        // is the final one.
        drive_discards(&mut engine, 77);
        let state = engine.state();
        assert_eq!(state.wall.live_remaining(), 0, "the live wall is exhausted");
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Head
            },
            "South drew the last live tile (129) and holds the turn"
        );
        assert_eq!(
            state.players[2].hand,
            hand_of(&[
                "2m", "3m", "3m", "3m", "4m", "5m", "6m", "7m", "8m", "9m", "E", "E", "E"
            ]),
            "West is one 2m away from its win"
        );

        // Step 79: South's final discard is its first held kind,
        // the 2m (unclaimable by pung/chow — no other seat holds a
        // matching kind — but winnable).
        let two_m: TileKind = "2m".parse().expect("a tile name");
        assert_eq!(first_kind_of(&engine, Seat::South), two_m);
        let events = engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: two_m,
            })
            .expect("the discard is legal in turn");
        let state = engine.state();
        assert!(
            matches!(state.phase, Phase::ClaimsOpen { .. }),
            "the final discard opens the claims phase"
        );
        let three_m: TileKind = "3m".parse().expect("a tile name");
        let four_m: TileKind = "4m".parse().expect("a tile name");
        assert_eq!(
            engine.observe(Seat::West).my_claims,
            vec![
                ClaimOption::Win,
                ClaimOption::Chow {
                    run: [two_m, three_m, four_m]
                },
                ClaimOption::Pass,
            ],
            "West's options: the win (22m + 333m + 456m + 789m + EEE) and the 2-3-4m chow"
        );

        // West rons. [MixedOneSuit, PrevailingWind, NoFlowers,
        // ConcealedHand, LastCatch] = 3 + 1 + 1 + 1 + 1 = 7 faan →
        // 2^7 = 128 points = 512 quarter units; the discarder
        // (South) pays all (the default RonPayer).
        let outcome = win_outcome(
            Seat::West,
            vec![
                (FanName::MixedOneSuit, 3),
                (FanName::PrevailingWind, 1),
                (FanName::NoFlowers, 1),
                (FanName::ConcealedHand, 1),
                (FanName::LastCatch, 1),
            ],
            7,
            Points::new(512),
            [
                Points::new(0),
                Points::new(-512),
                Points::new(512),
                Points::new(0),
            ],
        );
        let events = events
            .into_iter()
            .chain(
                engine
                    .apply(Command::Win { by: Seat::West })
                    .expect("the ron is legal on the final discard"),
            )
            .collect::<Vec<Event>>();

        let state = engine.state();
        assert_eq!(state.phase, Phase::Terminal(outcome.clone()));
        assert!(
            events.iter().any(
                |e| matches!(e.kind, EventKind::Discard { by: Seat::South, tile } if tile == two_m)
            ),
            "the final discard is in the stream"
        );
        assert_eq!(
            events.last(),
            Some(&Event {
                seq: 79,
                kind: EventKind::Terminal {
                    outcome: outcome.clone(),
                },
            }),
            "the ron resolves at the discard's step"
        );
    }

    /// FR-K6 pinning (negative — the domain review's counterexample):
    /// the last live tile is a flower. South draws it, exposes the
    /// Spring, and the tail chain runs down the dead zone (Bamboo,
    /// Chrysanthemum, Orchid, Plum, Winter, Autumn, Summer); South's
    /// 14th tile is the chain's final tail replacement (position
    /// 136). The tsumo scores `WinOnKong` and **not** `LastCatch`,
    /// even though the live wall is empty.
    #[test]
    fn a_flower_final_live_tile_is_a_win_on_kong_not_a_last_catch() {
        // The labeled wall, default dead wall 14, with the
        // counterexample swap (129 ↔ 136): the last live tile
        // (position 129) is the Spring. The same low-kind deal and
        // draw layout as the positive pin builds South's winning
        // hand from its draws, and position 136 — the chain's final
        // tail replacement (143 → 136) — holds the pung-completing
        // 9m.
        let wall = swapped_wall(&[
            (129, 136),
            (136, 107),
            (69, 52),
            (73, 54),
            (77, 64),
            (81, 66),
            (85, 104),
            (101, 106),
            (105, 8),
            (109, 9),
            (113, 10),
            (117, 11),
            (121, 2),
            (125, 3),
        ]);
        let mut setup = labeled_setup();
        setup.wall = wall;

        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        assert!(
            engine.state().players.iter().all(|p| p.flowers.is_empty()),
            "no flower in the deal"
        );

        // 77 no-claim discards (steps 2–78). At step 78 South
        // auto-draws the last live tile (position 129, the Spring),
        // exposes it, and the tail chain 143 → 136 runs out of the
        // dead zone's flowers; the final replacement (a 9m)
        // completes the pung.
        drive_discards(&mut engine, 77);
        let state = engine.state();
        assert_eq!(state.wall.live_remaining(), 0);
        assert_eq!(state.wall.dead_remaining(), 6);
        assert_eq!(
            state.players[1].flowers,
            vec![
                Flower::Spring,
                Flower::Bamboo,
                Flower::Chrysanthemum,
                Flower::Orchid,
                Flower::Plum,
                Flower::Winter,
                Flower::Autumn,
                Flower::Summer,
            ]
        );
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Tail
            }
        );
        assert_eq!(
            state.last_draw,
            Some((Seat::South, TurnSource::Tail)),
            "the 9m was the flower replacement"
        );
        assert_eq!(
            state.players[1].hand,
            hand_of(&[
                "5s", "5s", "5s", "6s", "7s", "8s", "8s", "8s", "5m", "6m", "7m", "9m", "9m", "9m"
            ])
        );

        // [AllFourFlowers, AllFourSeasons, SelfPick, ConcealedHand,
        // WinOnKong] = 7 faan → 128 points → +192/−64/−64/−64
        // (points; quarter units in the outcome).
        let outcome = win_outcome(
            Seat::South,
            vec![
                (FanName::AllFourFlowers, 2),
                (FanName::AllFourSeasons, 2),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
                (FanName::WinOnKong, 1),
            ],
            7,
            Points::new(512),
            [
                Points::new(-256),
                Points::new(768),
                Points::new(-256),
                Points::new(-256),
            ],
        );
        let events = engine
            .apply(Command::Tsumo { by: Seat::South })
            .expect("the tsumo is legal in turn");

        let state = engine.state();
        assert_eq!(state.phase, Phase::Terminal(outcome.clone()));
        // FR-K6 pinned on the terminal outcome: the fan list carries
        // `WinOnKong` and not `LastCatch` — the winning tile was a
        // tail flower replacement, not the last live tile.
        assert!(
            matches!(
                &state.phase,
                Phase::Terminal(Outcome::Win { winners, .. })
                    if winners.iter().any(|w| w.items.iter().any(|(name, _)| *name == FanName::WinOnKong))
                        && !winners
                            .iter()
                            .any(|w| w.items.iter().any(|(name, _)| *name == FanName::LastCatch))
            ),
            "the fan list must carry WinOnKong and not LastCatch (FR-K6)"
        );
        assert_eq!(
            events,
            vec![Event {
                seq: 79,
                kind: EventKind::Terminal {
                    outcome: outcome.clone(),
                },
            }]
        );
    }

    /// FR-L5/FR-B4 pinning: a tsumo rejected by the `CompletedHand`
    /// check (a corrupt in-turn seat holding 13 tiles and no melds)
    /// leaves the state byte-identical — the `seq` does not advance
    /// (a rejected command is not a step).
    #[test]
    fn a_rejected_tsumo_leaves_the_seq_unchanged() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        // Craft the corrupt state: the in-turn dealer holds 13
        // tiles (one 1d removed) and no melds, so no `CompletedHand`
        // can be built.
        engine.state.players[Seat::East.index()]
            .hand
            .remove("1d".parse().expect("a tile name"))
            .expect("East holds a 1d");

        let before = format!("{:?}", engine.state());
        let err = engine
            .apply(Command::Tsumo { by: Seat::East })
            .expect_err("a 13-tile hand is not complete");
        assert_eq!(err, CommandError::HandNotComplete { by: Seat::East });
        // The rejected command left the state byte-identical
        // (FR-L5) and the step counter did not advance (FR-B4).
        assert_eq!(
            format!("{:?}", engine.state()),
            before,
            "a rejected tsumo must not change the state"
        );
        assert_eq!(engine.state().seq, 1, "a rejected command is not a step");
    }

    /// T3.2.2 acceptance (AC-2): the mid-turn flower game — the same
    /// seat that auto-draws draws a flower, the engine exposes it and
    /// tail-replaces it, and the seat discards with 14 tiles; the
    /// `FlowerExposed` event fires in the discard's step.
    #[test]
    fn a_mid_turn_flower_is_exposed_and_tail_replaced() {
        // Bamboo (ID 143) to head index 53 — the first in-game head
        // draw (South's, after East's first discard) — and its ID 53
        // to the tail start, so the replacement is a plain tile (5s).
        let mut wall = TileId::all();
        wall.swap(53, 143);
        let mut setup = labeled_setup();
        setup.wall = wall;

        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let bamboo = crate::tile::Flower::Bamboo;

        // East discards; the auto-advance draws the flower for South.
        let east_tile = first_kind_of(&engine, Seat::East);
        let events = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: east_tile,
            })
            .expect("the discard is legal in turn");

        let state = engine.state();
        // South exposed the flower and drew the tail replacement:
        // 14 tiles, a `Tail` turn (the turn's final tile came from
        // the tail, FR-L2), the draw recorded.
        assert_eq!(state.players[1].hand.len(), 14);
        assert_eq!(state.players[1].flowers, vec![bamboo]);
        assert_eq!(
            state.players[1]
                .hand
                .get("5s".parse().expect("a tile name")),
            1
        );
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Tail
            }
        );
        assert_eq!(state.last_draw, Some((Seat::South, TurnSource::Tail)));

        // The step's events: the discard, the flower exposure, the
        // tile-less draw — one step, one seq (FR-B4).
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 2,
                    kind: EventKind::Discard {
                        by: Seat::East,
                        tile: east_tile,
                    },
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: bamboo,
                    },
                },
                Event {
                    seq: 2,
                    kind: EventKind::Drew { by: Seat::South },
                },
            ]
        );

        // South then discards; the loop continues on the head: West
        // draws a plain tile (wall index 54) and holds 14.
        let south_tile = first_kind_of(&engine, Seat::South);
        let events = engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: south_tile,
            })
            .expect("the discard is legal in turn");
        let state = engine.state();
        assert_eq!(state.players[2].hand.len(), 14);
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::West,
                source: TurnSource::Head
            }
        );
        assert_eq!(state.last_draw, Some((Seat::West, TurnSource::Head)));
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 3,
                    kind: EventKind::Discard {
                        by: Seat::South,
                        tile: south_tile,
                    },
                },
                Event {
                    seq: 3,
                    kind: EventKind::Drew { by: Seat::West },
                },
            ]
        );
    }

    /// T3.2.2 acceptance (AC-3): the exhaustion boundary is exact —
    /// the 77th in-game head draw is the last live tile (the live
    /// wall is empty, the in-turn seat holds it, no final-discard
    /// flag yet), and the 78th discard sets `pending_last_discard`
    /// and ends the hand in a draw.
    #[test]
    fn the_exhaustion_boundary_is_exact() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");

        // 77 discards consume the 77 in-game head draws: the last
        // live tile (wall index 129) is drawn.
        drive_discards(&mut engine, 77);
        let state = engine.state();
        assert_eq!(
            state.wall.live_remaining(),
            0,
            "the 77th head draw took the last live tile"
        );
        assert_eq!(state.wall.dead_remaining(), 14);
        let seat = match state.phase {
            Phase::InTurn { seat, .. } => seat,
            _ => panic!("the hand must still be live after 77 discards"),
        };
        assert_eq!(
            state.players[seat.index()].hand.len(),
            14,
            "the in-turn seat holds the last live tile"
        );
        assert!(
            !state.pending_last_discard,
            "the final discard has not happened yet"
        );
        assert_eq!(state.seq, 78, "the deal + 77 discard steps");

        // The 78th discard: the final discard — `pending_last_discard`
        // is set, the head cannot draw, and the hand ends in a draw.
        // (The final discard may open a claims phase — last-discard
        // wins exist — so pass through it on the no-claim path.)
        let tile = first_kind_of(&engine, seat);
        let mut events = engine
            .apply(Command::Discard { by: seat, tile })
            .expect("the discard is legal in turn");
        pass_through_claims(&mut engine, &mut events);
        let state = engine.state();
        assert!(state.pending_last_discard);
        assert!(matches!(state.phase, Phase::Terminal(Outcome::Draw)));
        assert_eq!(state.discards.iter().map(Vec::len).sum::<usize>(), 78);
        assert_eq!(
            events.last(),
            Some(&Event {
                seq: 79,
                kind: EventKind::Terminal {
                    outcome: Outcome::Draw
                },
            })
        );
    }

    /// The principal review's BLOCKING-1 construction wall, driven to
    /// the terminal `Draw` at the `dead_wall = 8` boundary: seven
    /// flowers at wall positions 53–59 (the first in-game head
    /// draws), the eighth at position 136 (the dead-zone boundary),
    /// the displaced non-flowers at 137–143 (the first tail draws).
    /// The no-claim game ends in `Draw` on live exhaustion without
    /// panicking — the eighth flower sits in the dead zone and is
    /// never exposed. (The same construction with `dead_wall < 8`
    /// crossed the streams: the eighth flower would be head-drawn at
    /// position 136 and the flower loop's `draw_tail` would panic in
    /// release; `begin_hand` now refuses such setups.)
    #[test]
    fn the_review_construction_reaches_the_terminal_draw_at_dead_wall_8() {
        // Seven flowers at positions 53–59, the eighth (Bamboo, ID
        // 143) at position 136, the displaced non-flowers (the
        // original 53–59 IDs) at 137–143; everything else labeled.
        let mut wall = TileId::all();
        for (pos, id) in (53..60).zip(136..143) {
            wall[pos] = TileId(id);
        }
        wall[136] = TileId(143);
        for (pos, id) in (137..144).zip(53..60) {
            wall[pos] = TileId(id);
        }
        let mut setup = labeled_setup();
        setup.rules.dead_wall = 8;
        setup.wall = wall;

        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        // No flowers in the deal (positions 0–52): no deal passes.
        assert!(engine.state().players.iter().all(|p| p.flowers.is_empty()));

        drive_until_terminal(&mut engine);

        let state = engine.state();
        // The hand ended in a draw on live exhaustion (FR-L4) with
        // no score change — no panic in the flower loop.
        assert!(matches!(state.phase, Phase::Terminal(Outcome::Draw)));
        for player in &state.players {
            assert_eq!(player.score, Points::new(0), "a draw changes no score");
        }

        // The first 7 in-game head draws (53–59) were the 7 flowers,
        // each tail-replaced from 143–137 (the displaced non-flowers);
        // the head then ran 60 → 136, the live/dead boundary.
        assert_eq!(state.wall.head, 136);
        assert_eq!(state.wall.live_remaining(), 0);
        // The eighth flower (Bamboo) sits at position 136 — the
        // dead-zone boundary — undrawn: 1 dead tile remains.
        assert_eq!(state.wall.tiles[136], TileId(143));
        assert_eq!(state.wall.tail, 136);
        assert_eq!(state.wall.dead_remaining(), 1);

        // Exactly 7 flowers were ever exposed; the 8th stayed in the
        // dead zone.
        assert_eq!(
            state.players.iter().map(|p| p.flowers.len()).sum::<usize>(),
            7,
            "the eighth flower is parked in the dead zone"
        );

        // 84 discards: 83 in-game head draws (53–135), each preceded
        // by a discard, and the 84th (final) discard on an exhausted
        // live wall — 21 per seat.
        let per_seat: [usize; 4] = [0, 1, 2, 3].map(|i| state.discards[i].len());
        assert_eq!(per_seat, [21, 21, 21, 21]);
    }

    /// The lap increments when the turn returns to the dealer, and
    /// the boat-rule `passed_wins` bookkeeping is cleared with it
    /// (FR-P5; the boat rule itself lands in T4.1.1).
    #[test]
    fn the_lap_increments_when_the_turn_returns_to_the_dealer() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let passed: TileKind = "1m".parse().expect("a tile name");
        // Seed the boat-rule bookkeeping the lap must clear (the
        // claims path that populates it lands in T4.1.1).
        for set in &mut engine.state.passed_wins {
            set.insert(passed);
        }
        assert_eq!(engine.state().lap, 0);

        // One full go-round: East, South, West, North → East.
        drive_discards(&mut engine, 4);

        let state = engine.state();
        assert_eq!(state.lap, 1, "the turn lapped back to the dealer");
        assert!(
            state.passed_wins.iter().all(|s| s.is_empty()),
            "the lap increment clears passed_wins"
        );
        // The dealer is in turn again, on a head draw.
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Head
            }
        );
        assert_eq!(state.last_draw, Some((Seat::East, TurnSource::Head)));
    }

    /// T4.2.1 part 2 (validation): on a FR-C8-legal turn (the deal
    /// turn), `Kong { Added }` is rejected `InvalidTile` when the
    /// seat holds no exposed pung of the kind — East holds the four
    /// 1d concealed, but no 1d pung; the state stays untouched.
    #[test]
    fn an_added_kong_without_an_exposed_pung_is_rejected() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");

        // On the deal turn (source Deal — FR-C8-legal), the added
        // kong is rejected on content: no exposed 1d pung.
        let cmd = Command::Kong {
            by: Seat::East,
            kind: KongKind::Added,
            tile: one_d,
        };
        let before = format!("{:?}", engine.state());
        let err = engine.apply(cmd).expect_err("no exposed pung of the kind");
        assert_eq!(
            err,
            CommandError::InvalidTile {
                by: cmd.by(),
                tile: one_d,
            },
            "an added kong without an exposed pung is InvalidTile"
        );
        assert_eq!(
            format!("{:?}", engine.state()),
            before,
            "a rejected command must not change the state"
        );
    }

    /// Commands after a terminal outcome are `WrongPhase` — pin the
    /// phase boundary on a crafted terminal state.
    #[test]
    fn commands_after_a_terminal_are_rejected() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        // Direct field access: the test module is a child of the
        // engine module (the win path that produces terminals lands in
        // T3.2.3).
        engine.state.phase = crate::phase::Phase::Terminal(crate::phase::Outcome::Draw);

        let err = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: "1d".parse().expect("a tile name"),
            })
            .unwrap_err();
        assert_eq!(
            err,
            CommandError::WrongPhase {
                by: Seat::East,
                command: Command::Discard {
                    by: Seat::East,
                    tile: "1d".parse().expect("a tile name")
                },
            }
        );
        // The terminal state is untouched.
        assert!(matches!(
            engine.state().phase,
            crate::phase::Phase::Terminal(crate::phase::Outcome::Draw)
        ));
    }

    /// The `NotYourTurn` error names the in-turn seat, and the
    /// `InvalidTile` error names the offending tile (FR-E1 context).
    #[test]
    fn error_messages_carry_context() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let err = engine
            .apply(Command::Discard {
                by: Seat::North,
                tile: "4d".parse().expect("a tile name"),
            })
            .unwrap_err();
        assert_eq!(err.to_string(), "North: not your turn (East is in turn)");

        let err = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: "2d".parse().expect("a tile name"),
            })
            .unwrap_err();
        assert_eq!(err.to_string(), "East: 2d is not in the concealed hand");
    }

    // ------------------------------------------------------------------
    // T4.1.1 acceptance: claims collection and resolution (ron, pung,
    // chow) — eligibility, the priority matrix, multiple winners, the
    // boat rule, the claim turn, and the rejected-claim path. The
    // open-kong claim is live (part 2, below); in-turn kongs (concealed
    // and added) remain rejected (T4.2.1).
    // ------------------------------------------------------------------

    /// The ron fixture wall (South rons East's 1d): South's 13-tile
    /// hand (2d, 3d, 4d, 5d, 6d, South×3, Red×3, 9d×2) completes to
    /// 1-2-3d, 4-5-6d, South pung (seat wind), Red pung, 9-9d pair on
    /// the 1d — concealed hand + seat wind + red dragon = 3 faan, the
    /// minimum. East keeps a 1d (his first kind); no other seat may
    /// claim the 1d.
    const RON_FIXTURE: [(usize, usize); 11] = [
        (5, 8),
        (6, 12),
        (7, 16),
        (21, 112),
        (22, 113),
        (23, 114),
        (36, 124),
        (37, 125),
        (38, 126),
        (39, 32),
        (49, 33),
    ];

    /// The multi-winner fixture: the ron fixture (South's 1d ron) plus
    /// West's hand (2d, 3d, 4s, 5s, 6s, W×3, Green×3, 9m×2), which
    /// completes to 1-2-3d, 4-5-6s, W pung (seat wind), Green pung,
    /// 9-9m pair on the same 1d — a second 3-fan ron.
    const MULTI_WINNER_FIXTURE: [(usize, usize); 22] = [
        (5, 8),
        (6, 12),
        (7, 16),
        (21, 112),
        (22, 113),
        (23, 114),
        (36, 124),
        (37, 125),
        (38, 126),
        (39, 32),
        (49, 33),
        (10, 51),
        (11, 53),
        (24, 56),
        (25, 116),
        (26, 117),
        (27, 118),
        (40, 128),
        (41, 129),
        (42, 130),
        (43, 104),
        (50, 105),
    ];

    fn ron_fixture_setup(rules: Ruleset) -> HandSetup {
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = swapped_wall(&RON_FIXTURE);
        setup
    }

    /// Extract the terminal win outcome, panicking if the phase is not a
    /// terminal win.
    fn terminal_win(engine: &Engine) -> &Outcome {
        match &engine.state().phase {
            Phase::Terminal(outcome) => outcome,
            _ => panic!("the hand ended in a terminal outcome"),
        }
    }

    /// T4.1.1: a pung claim forms the meld and hands the turn to the
    /// claimant (a claimed turn — discard only, no draw).
    #[test]
    fn a_pung_claim_forms_the_meld_and_hands_the_turn() {
        // East's 1d (his first kind) is punged by South, who holds a
        // pair of 1d (swapped in from East's 1d). No other seat may
        // claim the 1d.
        let wall = swapped_wall(&[(2, 4), (3, 5)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");

        let one_d: TileKind = "1d".parse().expect("a tile name");
        let events = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        // The discard step emits only the `Discard` — the claims phase
        // is open (no auto-advance).
        assert_eq!(
            events,
            vec![Event {
                seq: 2,
                kind: EventKind::Discard {
                    by: Seat::East,
                    tile: one_d,
                },
            }]
        );
        assert!(matches!(
            engine.state().phase,
            Phase::ClaimsOpen {
                discard,
                from: Seat::East,
            } if discard.kind() == one_d
        ));
        // South's observation offers the pung (and a pass, no ron);
        // the discarder's (East's) offers nothing.
        let south = engine.observe(Seat::South);
        assert!(south.my_claims.contains(&ClaimOption::Pung));
        assert!(south.my_claims.contains(&ClaimOption::Pass));
        assert!(!south.my_claims.contains(&ClaimOption::Win));
        assert!(engine.observe(Seat::East).my_claims.is_empty());

        let events = engine
            .apply(Command::Pung { by: Seat::South })
            .expect("the pung is legal");
        // The pung resolves at the discard's step (seq 2).
        assert_eq!(
            events,
            vec![Event {
                seq: 2,
                kind: EventKind::Pung {
                    by: Seat::South,
                    tile: one_d,
                    from: Seat::East,
                },
            }]
        );
        let state = engine.state();
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Claim,
            }
        ));
        // South's pair left the hand and joined the meld; the discard
        // left East's river.
        assert_eq!(state.players[1].hand.get(one_d), 0);
        assert_eq!(
            state.players[1].melds,
            vec![Meld {
                kind: MeldKind::Pung,
                tile: one_d,
                source: Some(Seat::East),
            }]
        );
        assert!(
            state.discards[0].is_empty(),
            "the punged discard left East's river"
        );
        // South holds 11 concealed + the 3-tile pung = 14 (one over the
        // steady 13) and must discard without drawing.
        assert_eq!(state.players[1].hand.len(), 11);
    }

    /// T4.1.1: a chow claim — only the discarder's left seat may, on a
    /// valid window — forms the run and hands the turn to the claimant.
    #[test]
    fn a_chow_claim_forms_the_run_and_hands_the_turn() {
        // East's 1d (his first kind) is chowed by South (East's left
        // seat) as 1-2-3d: South holds a 2d and a 3d (the 3d swapped
        // in from West). No other seat may claim the 1d.
        let wall = swapped_wall(&[(8, 6)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");

        let one_d: TileKind = "1d".parse().expect("a tile name");
        let two_d: TileKind = "2d".parse().expect("a tile name");
        let three_d: TileKind = "3d".parse().expect("a tile name");
        let events = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        assert_eq!(
            events.len(),
            1,
            "the claims phase opens on the discard (no auto-advance)"
        );
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));

        // South's observation offers the 1-2-3d chow (and a pass, no
        // pung); the other seats (not the left seat) may not chow.
        let south = engine.observe(Seat::South);
        assert!(south.my_claims.contains(&ClaimOption::Chow {
            run: [one_d, two_d, three_d]
        }));
        assert!(south.my_claims.contains(&ClaimOption::Pass));
        assert!(!south.my_claims.contains(&ClaimOption::Pung));
        assert!(engine.observe(Seat::West).my_claims.is_empty());
        assert!(engine.observe(Seat::North).my_claims.is_empty());

        let events = engine
            .apply(Command::Chow {
                by: Seat::South,
                run: [one_d, two_d, three_d],
            })
            .expect("the chow is legal");
        assert_eq!(
            events,
            vec![Event {
                seq: 2,
                kind: EventKind::Chow {
                    by: Seat::South,
                    run: [one_d, two_d, three_d],
                    from: Seat::East,
                },
            }]
        );
        let state = engine.state();
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Claim,
            }
        ));
        // South's 2d and 3d left the hand and joined the run; the
        // discard left East's river.
        assert_eq!(state.players[1].hand.get(two_d), 2);
        assert_eq!(state.players[1].hand.get(three_d), 0);
        let run = [one_d, two_d, three_d];
        assert_eq!(
            state.players[1].melds,
            vec![Meld {
                kind: MeldKind::Chow(Chow::try_new(run).expect("a valid run")),
                tile: one_d,
                source: Some(Seat::East),
            }]
        );
        assert!(state.discards[0].is_empty());
        assert_eq!(state.players[1].hand.len(), 11);
    }

    /// T4.1.1: a ron claim wins the hand — the discarder pays the full
    /// amount (DiscarderAll, the default), the transfers are exact and
    /// zero-sum, and the discard leaves the discarder's river.
    #[test]
    fn a_ron_claim_wins_with_the_discarder_paying() {
        let (mut engine, _) =
            Engine::begin_hand(ron_fixture_setup(Ruleset::default())).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");

        // South's observation offers the win (and a pass); East's
        // (the discarder) offers nothing.
        let south = engine.observe(Seat::South);
        assert!(south.my_claims.contains(&ClaimOption::Win));
        assert!(south.my_claims.contains(&ClaimOption::Pass));
        assert!(engine.observe(Seat::East).my_claims.is_empty());

        let events = engine
            .apply(Command::Win { by: Seat::South })
            .expect("the ron is legal");
        let outcome = terminal_win(&engine);
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the ron is a win")
        };
        // A single winner (South). The ron is on the dealer's first
        // discard — an earthly hand (FR-V4): the limit formula scores
        // the highest limit fan (Earthly, 13) plus the non-limit
        // win-condition fan (concealed hand, 1); the wind/dragon fans
        // (seat wind, red dragon) do not stack on a limit hand. Raw
        // 14, capped at 13; the discarder (East) pays the full 8192
        // points (32768 quarter units), zero-sum.
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].seq, 2, "the ron resolves at the discard's step");
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::South);
        assert_eq!(winners[0].total, 13);
        assert_eq!(winners[0].points, Points::new(32768));
        assert_eq!(
            *transfers,
            [
                Points::new(-32768),
                Points::new(32768),
                Points::new(0),
                Points::new(0),
            ]
        );
        // The fan list under the limit formula: Earthly plus the
        // concealed-hand fan only (the wind/dragon fans are excluded).
        let items = winners[0].items.clone();
        assert_eq!(items.len(), 2);
        assert!(items.contains(&(FanName::Earthly, 13)));
        assert!(items.contains(&(FanName::ConcealedHand, 1)));
        // The claimed discard left East's river; the winner's terminal
        // observation reveals South's hand to every seat.
        assert!(engine.state().discards[0].is_empty());
        let revealed = hand_to_ids(&engine.state().players[Seat::South.index()].hand);
        for seat in [Seat::East, Seat::South, Seat::West, Seat::North] {
            let obs = engine.observe(seat);
            assert_eq!(obs.winner_hand, Some(revealed.clone()));
            assert_eq!(
                obs.winner_hands.as_ref().map(|h| h.len()),
                Some(1),
                "a single-winner ron reveals one hand"
            );
        }
    }

    /// T4.1.1: the same ron under `DiscarderHalf` — the discarder pays
    /// half and the other two pay a quarter each, exact and zero-sum.
    #[test]
    fn a_ron_claim_splits_the_discarder_half() {
        let rules = Ruleset {
            ron_payer: RonPayer::DiscarderHalf,
            ..Default::default()
        };
        let (mut engine, _) = Engine::begin_hand(ron_fixture_setup(rules)).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        let events = engine
            .apply(Command::Win { by: Seat::South })
            .expect("the ron is legal");
        let Outcome::Win { winners, transfers } = terminal_win(&engine) else {
            panic!("the ron is a win")
        };
        assert_eq!(events.len(), 1);
        assert_eq!(winners[0].winner, Seat::South);
        // An earthly ron (the dealer's first discard): capped at 13
        // faan — 8192 points, 32768 quarter units.
        assert_eq!(winners[0].total, 13);
        // Half/quarter split: East −16384, South +32768, West −8192,
        // North −8192.
        assert_eq!(
            *transfers,
            [
                Points::new(-16384),
                Points::new(32768),
                Points::new(-8192),
                Points::new(-8192),
            ]
        );
        assert_eq!(
            transfers.iter().copied().fold(Points::new(0), |a, b| a + b),
            Points::new(0),
            "the transfers are zero-sum"
        );
    }

    /// T4.1.1 priority: a ron resolves immediately and voids a pending
    /// lower claim (a pung) — the hand ends in the win, the pung never
    /// forms.
    #[test]
    fn a_ron_voids_a_pending_lower_claim() {
        // The ron fixture, plus a 1d pair for North (swapped in from
        // East's 1d) so North may pung the same discard.
        let mut wall = swapped_wall(&RON_FIXTURE);
        wall.swap(0, 14);
        wall.swap(1, 15);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");

        // South may ron; North may pung.
        assert!(
            engine
                .observe(Seat::South)
                .my_claims
                .contains(&ClaimOption::Win)
        );
        assert!(
            engine
                .observe(Seat::North)
                .my_claims
                .contains(&ClaimOption::Pung)
        );

        // North pungs first (a pending lower claim)…
        let before = format!("{:?}", engine.state());
        let events = engine
            .apply(Command::Pung { by: Seat::North })
            .expect("the pung is legal");
        assert!(
            events.is_empty(),
            "a pending claim is bookkeeping (no event until resolution)"
        );
        // …then South rons: the hand ends in the win, North's pung is
        // voided and never forms.
        let events = engine
            .apply(Command::Win { by: Seat::South })
            .expect("the ron is legal");
        assert_eq!(events.len(), 1);
        let Outcome::Win { winners, .. } = terminal_win(&engine) else {
            panic!("the ron is a win")
        };
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::South);
        // North's pung never formed: no meld, the 1d pair still in
        // hand, and the state is not the pre-ron bookkeeping.
        assert!(engine.state().players[3].melds.is_empty());
        assert_eq!(engine.state().players[3].hand.get(one_d), 2);
        assert_ne!(format!("{:?}", engine.state()), before);
    }

    /// T4.1.1 priority: a pung beats a chow — the left seat's chow is
    /// voided in favour of the other seat's pung.
    #[test]
    fn a_pung_beats_a_chow() {
        // East's 1d: South (the left seat) may chow 1-2-3d (a 2d and a
        // 3d, the 3d swapped in from West) but not pung; West may pung
        // (a 1d pair swapped in from East's 1d).
        let wall = swapped_wall(&[(8, 6), (0, 9), (1, 10)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let two_d: TileKind = "2d".parse().expect("a tile name");
        let three_d: TileKind = "3d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");

        // South (left) chows; West pungs.
        assert!(
            engine
                .observe(Seat::South)
                .my_claims
                .contains(&ClaimOption::Chow {
                    run: [one_d, two_d, three_d]
                })
        );
        assert!(
            engine
                .observe(Seat::West)
                .my_claims
                .contains(&ClaimOption::Pung)
        );

        // Both answer (order-independent): the pung wins.
        let _ = engine
            .apply(Command::Chow {
                by: Seat::South,
                run: [one_d, two_d, three_d],
            })
            .expect("the chow is a legal pending claim");
        let events = engine
            .apply(Command::Pung { by: Seat::West })
            .expect("the pung is legal");
        // The resolution is the pung (not the chow): one Pung event.
        assert_eq!(
            events,
            vec![Event {
                seq: 2,
                kind: EventKind::Pung {
                    by: Seat::West,
                    tile: one_d,
                    from: Seat::East,
                },
            }]
        );
        let state = engine.state();
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::West,
                source: TurnSource::Claim,
            }
        ));
        // West pungs; South's chow is voided (South's 2d/3d are
        // intact, no meld).
        assert_eq!(
            state.players[2].melds,
            vec![Meld {
                kind: MeldKind::Pung,
                tile: one_d,
                source: Some(Seat::East),
            }]
        );
        assert!(state.players[1].melds.is_empty());
        assert_eq!(state.players[1].hand.get(two_d), 3);
        assert_eq!(state.players[1].hand.get(three_d), 1);
    }

    /// T4.1.1: the claimant discards without drawing (a claimed turn
    /// holds one tile over the steady state); on a claimed turn a
    /// `Tsumo` or a `Kong` is rejected `WrongPhase` (FR-C8, D5).
    #[test]
    fn the_claimant_discards_without_drawing_and_cannot_tsumo_or_kong() {
        let wall = swapped_wall(&[(2, 4), (3, 5)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let one_s: TileKind = "1s".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        engine
            .apply(Command::Pung { by: Seat::South })
            .expect("the pung is legal");

        // South is in turn (Claim source) with 11 concealed + the pung
        // = 14: it discards without drawing. A `Tsumo` or `Kong` on the
        // claimed turn is rejected `WrongPhase` (FR-C8 — a kong may
        // not follow a claimed turn, part 1), state untouched.
        let before = format!("{:?}", engine.state());
        assert_eq!(
            engine
                .apply(Command::Tsumo { by: Seat::South })
                .unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::South,
                command: Command::Tsumo { by: Seat::South },
            }
        );
        let kong = Command::Kong {
            by: Seat::South,
            kind: KongKind::Open,
            tile: one_d,
        };
        assert_eq!(
            engine.apply(kong).unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::South,
                command: kong,
            }
        );
        // FR-C8 (T4.2.1 part 1): the in-turn concealed kong is legal
        // only on a draw-entered turn — South holds a 1s×4 (a legal
        // concealed kong, had it not been on a claimed turn), and the
        // claimed turn rejects it `WrongPhase` too.
        let concealed = Command::Kong {
            by: Seat::South,
            kind: KongKind::Concealed,
            tile: one_s,
        };
        assert_eq!(
            engine.apply(concealed).unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::South,
                command: concealed,
            }
        );
        assert_eq!(format!("{:?}", engine.state()), before);

        // South discards a tile it holds (no draw): the turn advances
        // and the wall draws for the next seat (West) — the claimant
        // did not draw.
        let tile = first_kind_of(&engine, Seat::South);
        let mut events = engine
            .apply(Command::Discard {
                by: Seat::South,
                tile,
            })
            .expect("the claimant's discard is legal");
        // The claimant's discard opens its own claims phase; the
        // eligible seats pass and the turn advances to West.
        pass_through_claims(&mut engine, &mut events);
        assert!(
            events
                .iter()
                .any(|e| matches!(e.kind, EventKind::Drew { by: Seat::West }))
        );
    }

    /// T4.1.1: a claim command from a seat that may not claim it is
    /// rejected `ClaimUnavailable` with the state byte-identical and
    /// the seq unchanged.
    #[test]
    fn a_claim_without_eligibility_is_rejected_and_leaves_state_untouched() {
        let wall = swapped_wall(&[(2, 4), (3, 5)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");

        // West may not pung the 1d (it holds none): rejected, state
        // byte-identical, seq unchanged.
        let before = format!("{:?}", engine.state());
        let seq = engine.state().seq;
        assert_eq!(
            engine.apply(Command::Pung { by: Seat::West }).unwrap_err(),
            CommandError::ClaimUnavailable {
                by: Seat::West,
                command: Command::Pung { by: Seat::West },
            }
        );
        assert_eq!(format!("{:?}", engine.state()), before);
        assert_eq!(engine.state().seq, seq);

        // South may not chow the 1d (the left seat, but no window):
        // rejected the same way.
        let bad_chow = Command::Chow {
            by: Seat::South,
            run: [one_d, one_d, one_d],
        };
        assert_eq!(
            engine.apply(bad_chow).unwrap_err(),
            CommandError::ClaimUnavailable {
                by: Seat::South,
                command: bad_chow,
            }
        );
        assert_eq!(format!("{:?}", engine.state()), before);
        assert_eq!(engine.state().seq, seq);
    }

    /// T4.1.1 / T4.2.1 part 2: the in-turn `Kong { Added }` on the
    /// deal turn is rejected `InvalidTile` (FR-C8-legal phase, no
    /// exposed pung of the kind), and the `Open` kong claim on an
    /// open claims phase is **live** (T4.1.1 part 2) — but a seat
    /// that is not kong-eligible (a pair in hand, not a triplet) is
    /// rejected `ClaimUnavailable` there, exactly like the other
    /// claims. (The in-turn `Kong { Concealed }` is live, T4.2.1 part
    /// 1 — the acceptance tests below pin it.)
    #[test]
    fn kong_commands_are_rejected_outside_their_phases() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let kong = Command::Kong {
            by: Seat::East,
            kind: KongKind::Added,
            tile: one_d,
        };
        // In turn (the deal turn): the phase admits the declaration
        // (FR-C8-legal), the content does not (no exposed 1d pung).
        assert_eq!(
            engine.apply(kong).unwrap_err(),
            CommandError::InvalidTile {
                by: Seat::East,
                tile: one_d,
            }
        );
        // And as the open claim on an open claims phase: the claim is
        // live, but South holds a pair of 1d (pung-eligible, not
        // kong-eligible) — rejected `ClaimUnavailable`, not
        // `WrongPhase`.
        let wall = swapped_wall(&[(2, 4), (3, 5)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        let open = Command::Kong {
            by: Seat::South,
            kind: KongKind::Open,
            tile: one_d,
        };
        assert_eq!(
            engine.apply(open).unwrap_err(),
            CommandError::ClaimUnavailable {
                by: Seat::South,
                command: open,
            }
        );
    }

    /// T4.1.1: with `claim_dealers_first_discard` off, the dealer's
    /// first discard is unclaimable (the auto-advance stands) and the
    /// second is claimable.
    #[test]
    fn the_dealers_first_discard_is_unclaimable_when_the_rule_is_off() {
        let rules = Ruleset {
            claim_dealers_first_discard: false,
            ..Default::default()
        };
        let wall = swapped_wall(&[(2, 4), (3, 5)]);
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");

        // The dealer's first discard (1d) is unclaimable: even though
        // South holds a 1d pair, the step auto-advances (South draws)
        // and no claims phase opens.
        let events = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        assert!(
            matches!(
                engine.state().phase,
                Phase::InTurn {
                    seat: Seat::South,
                    ..
                }
            ),
            "the unclaimable first discard auto-advances to South"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e.kind, EventKind::Drew { by: Seat::South }))
        );

        // Drive South, West, North; East's second discard (1d again)
        // is now claimable (South's pair stands) — the claims phase
        // opens.
        for seat in [Seat::South, Seat::West, Seat::North] {
            // Discard a non-1d kind: South keeps its 1d pair for the
            // pung on East's second discard.
            let tile = first_kind_other_than(&engine, seat, one_d);
            let mut ev = engine
                .apply(Command::Discard { by: seat, tile })
                .expect("the discard is legal in turn");
            pass_through_claims(&mut engine, &mut ev);
        }
        assert!(
            matches!(
                engine.state().phase,
                Phase::InTurn {
                    seat: Seat::East,
                    ..
                }
            ),
            "the turn has returned to the dealer for its second discard"
        );
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the second discard is legal in turn");
        assert!(
            matches!(engine.state().phase, Phase::ClaimsOpen { .. }),
            "the dealer's second discard is claimable"
        );
    }

    /// T4.1.1: a ron on the dealer's first discard by a non-dealer is
    /// an earthly hand — the `Earthly` fan (a 13-fan limit) caps the
    /// total (FR-V4).
    #[test]
    fn a_ron_on_the_dealers_first_discard_is_an_earthly_hand() {
        let (mut engine, _) =
            Engine::begin_hand(ron_fixture_setup(Ruleset::default())).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        engine
            .apply(Command::Win { by: Seat::South })
            .expect("the ron is legal");
        let Outcome::Win { winners, transfers } = terminal_win(&engine) else {
            panic!("the ron is a win")
        };
        // The earthly hand: the `Earthly` fan is present and the total
        // is capped at the fan cap (13) — a limit hand.
        assert_eq!(winners[0].winner, Seat::South);
        assert!(winners[0].items.contains(&(FanName::Earthly, 13)));
        assert_eq!(winners[0].total, 13, "the earthly hand is a limit hand");
        // 13-fan payout: the discarder pays the full amount.
        assert_eq!(winners[0].points, Points::new(32768));
        assert_eq!(
            *transfers,
            [
                Points::new(-32768),
                Points::new(32768),
                Points::new(0),
                Points::new(0),
            ]
        );
    }

    /// T4.1.1: a pass on a discard the seat could have won feeds the
    /// boat rule — the same kind discarded again in the lap is
    /// `BoatRuleBlocked` (a `Win` from that seat is rejected).
    #[test]
    fn a_pass_on_a_winning_kind_blocks_a_repeat_ron_in_the_lap() {
        // The ron fixture, plus a 1d for West (so West discards 1d as
        // its first kind, in the same lap as East's 1d). South's hand
        // wins on the 1d; it passes the first 1d (recording the kind),
        // then West's 1d is discarded again in the lap — South's ron
        // is blocked.
        let mut wall = swapped_wall(&RON_FIXTURE);
        wall.swap(3, 9);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");

        // South may win; it passes (the boat rule records the 1d).
        assert!(
            engine
                .observe(Seat::South)
                .my_claims
                .contains(&ClaimOption::Win)
        );
        engine
            .apply(Command::Pass { by: Seat::South })
            .expect("the pass is legal");
        // The game continues (the discard stands): South discards the
        // tile it just drew (5s — head draw position 53 of this wall),
        // keeping its 1d wait intact, then West discards its 1d (the
        // same kind, the same lap). South's discard opens its own
        // claims phase — the eligible seats pass.
        let south_tile: TileKind = "5s".parse().expect("a tile name");
        let mut events = engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: south_tile,
            })
            .expect("the discard is legal in turn");
        pass_through_claims(&mut engine, &mut events);
        assert_eq!(
            in_turn(&engine),
            Seat::West,
            "the turn has moved to West for the repeat 1d"
        );
        engine
            .apply(Command::Discard {
                by: Seat::West,
                tile: one_d,
            })
            .expect("West's repeat 1d is legal in turn");
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));
        // South's `Win` is rejected `BoatRuleBlocked` (the kind was
        // passed on earlier in the lap).
        assert_eq!(
            engine.apply(Command::Win { by: Seat::South }).unwrap_err(),
            CommandError::BoatRuleBlocked {
                by: Seat::South,
                tile: one_d,
            }
        );
    }

    /// T4.1.1 (一炮多響): with `multiple_winners` on (the default),
    /// every ron-eligible seat that has not passed wins — the outcome
    /// carries both winners and the discarder pays the sum of both
    /// payouts (exact, zero-sum).
    #[test]
    fn multiple_ron_winners_all_win_with_summed_transfers() {
        let mut setup = labeled_setup();
        setup.wall = swapped_wall(&MULTI_WINNER_FIXTURE);
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");

        // Both South and West may ron the 1d.
        assert!(
            engine
                .observe(Seat::South)
                .my_claims
                .contains(&ClaimOption::Win)
        );
        assert!(
            engine
                .observe(Seat::West)
                .my_claims
                .contains(&ClaimOption::Win)
        );

        // South rons: both win (一炮多響).
        let events = engine
            .apply(Command::Win { by: Seat::South })
            .expect("the ron is legal");
        let Outcome::Win { winners, transfers } = terminal_win(&engine) else {
            panic!("the ron is a win")
        };
        assert_eq!(events.len(), 1);
        assert_eq!(winners.len(), 2, "both ron-eligible seats win");
        // Seat order: South first, then West.
        assert_eq!(winners[0].winner, Seat::South);
        assert_eq!(winners[1].winner, Seat::West);
        // Both are earthly hands (a ron on the dealer's first
        // discard): each capped at 13 faan — 8192 points, 32768
        // quarter units.
        assert_eq!(winners[0].total, 13);
        assert_eq!(winners[1].total, 13);
        // The discarder pays the sum of both payouts (2 × 32768):
        // East −65536, South +32768, West +32768, North 0.
        assert_eq!(
            *transfers,
            [
                Points::new(-65536),
                Points::new(32768),
                Points::new(32768),
                Points::new(0),
            ]
        );
        assert_eq!(
            transfers.iter().copied().fold(Points::new(0), |a, b| a + b),
            Points::new(0),
            "the summed transfers are zero-sum"
        );
        // The terminal observation reveals both winners' hands.
        assert_eq!(
            engine
                .observe(Seat::North)
                .winner_hands
                .as_ref()
                .map(|h| h.len()),
            Some(2)
        );
    }

    /// T4.1.1 (截胡): with `multiple_winners` off, only the nearest
    /// counterclockwise ron-eligible seat from the discarder wins.
    #[test]
    fn the_nearest_ron_winner_wins_when_multiple_winners_is_off() {
        let rules = Ruleset {
            multiple_winners: false,
            ..Default::default()
        };
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = swapped_wall(&MULTI_WINNER_FIXTURE);
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        let events = engine
            .apply(Command::Win { by: Seat::South })
            .expect("the ron is legal");
        let Outcome::Win { winners, transfers } = terminal_win(&engine) else {
            panic!("the ron is a win")
        };
        assert_eq!(events.len(), 1);
        // South (nearest to East) wins alone; West does not. An
        // earthly ron: capped at 13 faan (32768 quarter units).
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::South);
        assert_eq!(
            *transfers,
            [
                Points::new(-32768),
                Points::new(32768),
                Points::new(0),
                Points::new(0),
            ]
        );
    }

    // ──────────────────────────────────────────────────────────────
    // T4.1.1 part 2 acceptance: the open kong from a discard —
    // eligibility (exactly the seats holding the triplet, minus
    // exposed-pung and own-discard cases), the priority it holds
    // against other claims, the meld / river / tail-draw resolution,
    // the win-condition flags on a kong replacement, tail
    // exhaustion (D1), and the pass semantics (D6).
    // ──────────────────────────────────────────────────────────────

    /// T4.1.1 part 2 (AC-1): the open-kong claim. South holds the
    /// other three copies of East's 1d discard, claims the kong, and
    /// the resolution is the full AC-1 checklist: the triplet leaves
    /// South's hand and joins the face-up kong (East as its source),
    /// the claimed tile leaves East's river, and South draws its
    /// replacement from the tail — here the tail's eight flowers are
    /// exposed and re-replaced before the 9th tail tile (a White) enters
    /// South's hand. South then holds the turn (`InTurn { Tail }`) and
    /// its following discard opens its own claims phase, where East
    /// (2d×3) is itself offered the kong.
    #[test]
    fn an_open_kong_claim_forms_the_meld_and_draws_the_replacement() {
        // East's 1d (his first kind) is konged by South, who holds the
        // other three copies (swapped in from East's 2d). No other
        // seat holds a 1d, so South is the only eligible seat.
        let wall = swapped_wall(&[(1, 5), (2, 6), (3, 7)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");

        let one_d: TileKind = "1d".parse().expect("a tile name");
        let two_d: TileKind = "2d".parse().expect("a tile name");
        let events = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        assert_eq!(events.len(), 1, "the claims phase opens on the discard");
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));

        // South's observation offers the kong first (priority order),
        // then the pung, then pass; the discarder and the other two
        // seats offer nothing (no 1d left to claim).
        assert_eq!(
            engine.observe(Seat::South).my_claims,
            vec![ClaimOption::Kong, ClaimOption::Pung, ClaimOption::Pass]
        );
        assert!(engine.observe(Seat::East).my_claims.is_empty());
        assert!(engine.observe(Seat::West).my_claims.is_empty());
        assert!(engine.observe(Seat::North).my_claims.is_empty());

        let events = engine
            .apply(Command::Kong {
                by: Seat::South,
                kind: KongKind::Open,
                tile: one_d,
            })
            .expect("the kong is legal");
        // The kong resolves at the discard's step (seq 2): the `Kong`
        // event, then the eight tail flowers exposed and re-replaced
        // (tail order: bamboo → spring), then the tile-less `Drew` —
        // the 9th tail tile (White c3) is private to South.
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 2,
                    kind: EventKind::Kong {
                        by: Seat::South,
                        tile: one_d,
                        from: Seat::East
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Bamboo
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Chrysanthemum
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Orchid
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Plum
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Winter
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Autumn
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Summer
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Spring
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Drew { by: Seat::South }
                },
            ]
        );
        let state = engine.state();
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Tail
            }
        ));
        // The triplet left South's hand and joined the face-up kong,
        // East as its source; the claimed tile left East's river (the
        // dealer's first-discard flag resets — the river is empty
        // again).
        assert_eq!(state.players[1].hand.get(one_d), 0);
        assert_eq!(
            state.players[1].melds,
            vec![Meld {
                kind: MeldKind::Kong { concealed: false },
                tile: one_d,
                source: Some(Seat::East),
            }]
        );
        assert!(state.discards[0].is_empty());
        assert!(!state.first_dealer_discard_seen);
        // The replacement: 10 + 1 = 11 concealed tiles (one over the
        // steady 10 of a kong seat — the 14 − 3·kong invariant), the
        // rack holds all eight tail flowers, and the last tail draw
        // was a kong replacement (D2).
        assert_eq!(state.players[1].hand.len(), 11);
        assert_eq!(
            state.players[1].flowers,
            vec![
                Flower::Bamboo,
                Flower::Chrysanthemum,
                Flower::Orchid,
                Flower::Plum,
                Flower::Winter,
                Flower::Autumn,
                Flower::Summer,
                Flower::Spring,
            ]
        );
        assert_eq!(state.last_draw, Some((Seat::South, TurnSource::Tail)));
        assert!(state.last_tail_draw_was_kong);

        // South's following discard opens its own claims phase — East
        // (2d×3) may kong it, and is offered so.
        let events = engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: two_d,
            })
            .expect("the discard is legal in turn");
        assert_eq!(events.len(), 1);
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));
        assert_eq!(
            engine.observe(Seat::East).my_claims,
            vec![ClaimOption::Kong, ClaimOption::Pung, ClaimOption::Pass]
        );
        let mut ev = Vec::new();
        pass_through_claims(&mut engine, &mut ev);
        // Everyone passed: the discard stands, the turn advances to
        // South's left (West) with a head draw.
        assert!(matches!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::West,
                source: TurnSource::Head
            }
        ));
    }

    /// T4.1.1 part 2 (AC-2): priority — a pending kong beats a
    /// pending chow (FR-P2: win > kong > pung > chow). West (1d×3)
    /// kongs East's 1d while South (East's left seat) chows it as
    /// 1-2-3d: the kong resolves, the chow is void.
    ///
    /// (The other priority rows are structurally impossible on a
    /// discard: a kong needs three of the kind and a pung two — three
    /// plus two plus the discarder's copy is five of the four copies
    /// that exist, so a kong and a pung can never be pending
    /// together; a ron needs at least one copy in the winner's hand,
    /// so a kong and a ron likewise; kong versus kong is the same
    /// arithmetic. Chow is the only co-claimant, since its two tiles
    /// are a different kind.)
    #[test]
    fn a_kong_beats_a_pending_chow() {
        // East's 1d (his first kind): West holds the other three
        // copies (swapped in from East's 3d); South (East's left
        // seat) holds a 2d and a 3d — the 1-2-3d chow. North may not
        // claim the 1d at all.
        let wall = swapped_wall(&[(1, 10), (2, 11), (3, 8), (7, 9)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");

        let one_d: TileKind = "1d".parse().expect("a tile name");
        let two_d: TileKind = "2d".parse().expect("a tile name");
        let three_d: TileKind = "3d".parse().expect("a tile name");
        let events = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        assert_eq!(events.len(), 1);
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));

        // South offers only the chow (and pass); West offers the kong
        // and the pung. Both must answer before resolution.
        assert_eq!(
            engine.observe(Seat::South).my_claims,
            vec![
                ClaimOption::Chow {
                    run: [one_d, two_d, three_d]
                },
                ClaimOption::Pass
            ]
        );
        assert_eq!(
            engine.observe(Seat::West).my_claims,
            vec![ClaimOption::Kong, ClaimOption::Pung, ClaimOption::Pass]
        );

        // South chows first; West kongs second — the kong must still
        // win (priority, not arrival order, decides).
        engine
            .apply(Command::Chow {
                by: Seat::South,
                run: [one_d, two_d, three_d],
            })
            .expect("the chow is legal");
        let events = engine
            .apply(Command::Kong {
                by: Seat::West,
                kind: KongKind::Open,
                tile: one_d,
            })
            .expect("the kong is legal");
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 2,
                    kind: EventKind::Kong {
                        by: Seat::West,
                        tile: one_d,
                        from: Seat::East
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::West,
                        flower: Flower::Bamboo
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::West,
                        flower: Flower::Chrysanthemum
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::West,
                        flower: Flower::Orchid
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::West,
                        flower: Flower::Plum
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::West,
                        flower: Flower::Winter
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::West,
                        flower: Flower::Autumn
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::West,
                        flower: Flower::Summer
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::West,
                        flower: Flower::Spring
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Drew { by: Seat::West }
                },
            ]
        );
        let state = engine.state();
        // West kongs: the meld, the triplet gone from its hand, the
        // tail replacement, the claim turn. South's chow is void —
        // its hand is unchanged (2d×3 and the 3d all still in).
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::West,
                source: TurnSource::Tail
            }
        ));
        assert_eq!(
            state.players[2].melds,
            vec![Meld {
                kind: MeldKind::Kong { concealed: false },
                tile: one_d,
                source: Some(Seat::East),
            }]
        );
        assert_eq!(state.players[2].hand.get(one_d), 0);
        assert_eq!(state.players[2].hand.len(), 11);
        assert_eq!(state.players[1].hand.get(one_d), 0);
        assert_eq!(state.players[1].hand.get(two_d), 3);
        assert_eq!(state.players[1].hand.get(three_d), 1);
        assert!(state.discards[0].is_empty());
        assert!(state.players[2].flowers.len() == 8);
    }

    /// T4.1.1 part 2 (AC-3): an exposed pung disqualifies the kong
    /// claim on that kind — the triplet is already face-up, so the
    /// kind's remaining copy cannot complete another kong. South
    /// pungs East's 1d; when East discards his second 1d two rounds
    /// later, no claims phase opens: South holds none in hand (and no
    /// other seat holds a 1d at all — the four copies are exhausted
    /// by the pung and the discard).
    #[test]
    fn an_exposed_pung_disqualifies_the_kong_claim() {
        // East: 1d×2, 2d×2, 5d×4, 9d×4, 4s, 5s. South: 1d×2, 2d×2,
        // 6d×4, 1s×4, 4s. West and North are base.
        let wall = swapped_wall(&[(1, 5), (2, 6)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");

        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        let claims = engine
            .state()
            .claims
            .as_ref()
            .expect("the claims phase carries its record");
        assert!(claims.eligible[1].pung, "South may pung the 1d");
        assert!(
            !claims.eligible[1].kong,
            "two in hand is a pung, not a kong"
        );
        engine
            .apply(Command::Pung { by: Seat::South })
            .expect("the pung is legal");

        // South's turn: it discards a 2d (East, 2d×2, is pung-eligible
        // and passes); West and North follow with their first kinds.
        engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: first_kind_of(&engine, Seat::South),
            })
            .expect("the discard is legal in turn");
        let mut ev = Vec::new();
        pass_through_claims(&mut engine, &mut ev);
        for _ in 0..2 {
            let seat = in_turn(&engine);
            engine
                .apply(Command::Discard {
                    by: seat,
                    tile: first_kind_of(&engine, seat),
                })
                .expect("a discard is legal in turn");
        }
        // East's turn: his second 1d. South has an exposed pung and no
        // 1d in hand; West and North hold no 1d at all. No seat may
        // claim — the discard stands and the turn auto-advances to
        // South (East's left), no claims phase.
        assert_eq!(in_turn(&engine), Seat::East);
        let events = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        // No seat may claim — the discard stands and the turn
        // auto-advances in the same step (the 1d stands in East's
        // river; South draws a head tile).
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 6,
                    kind: EventKind::Discard {
                        by: Seat::East,
                        tile: one_d
                    }
                },
                Event {
                    seq: 6,
                    kind: EventKind::Drew { by: Seat::South }
                },
            ]
        );
        assert!(matches!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Head
            }
        ));
        // The boat rule was never fed (no win was passed, no claim at
        // all).
        assert!(engine.state().passed_wins.iter().all(BTreeSet::is_empty));
    }

    /// T4.1.1 part 2 (AC-4): tsumo on a kong replacement — the
    /// win-condition flags (FR-C3). South kongs East's 1d; the tail's
    /// eight flowers are exposed and re-replaced, and the 9th tail
    /// tile (5d, placed there by the fixture) completes South's hand:
    /// 3-4-5d, 1-2-3s, a Red pung, and the S pair — the kong is the
    /// fourth set. The tsumo scores SelfPick + WinOnKong + RedDragon,
    /// plus AllFourSeasons and AllFourFlowers — the tail's eight
    /// flowers are exactly the four seasons and the four bamboos, and
    /// South exposed all of them as its replacement (7 faan), and the
    /// tsumo split pays. `WinOnKong` is present because the winning
    /// draw was a kong replacement (`on_kong_replacement` set, `on_flower_replacement`
    /// clear — the replacement's flowers were exposed, not the
    /// winning tile).
    ///
    /// The fixture is a sequential (not disjoint-pair) swap list, so
    /// it is documented by its final layout: South's 13 tiles are the
    /// winning hand minus the 5d (1d×3, 3d, 4d, Red×3, S×2, 1-2-3s);
    /// East's first kind is the 1d; the tail's 9th position (135) is
    /// the 5d; and no seat holds a 1d but East (1) and South (3).
    const KONG_TSUMO_FIXTURE: [(usize, usize); 26] = [
        (1, 49),
        (2, 50),
        (3, 51),
        (4, 49),
        (5, 50),
        (6, 51),
        (7, 9),
        (9, 49),
        (13, 50),
        (17, 51),
        (20, 50),
        (21, 124),
        (22, 125),
        (23, 126),
        (36, 112),
        (37, 113),
        (38, 113),
        (39, 41),
        (41, 49),
        (45, 50),
        (49, 50),
        (51, 135),
        (112, 124),
        (113, 125),
        (124, 126),
        (125, 126),
    ];

    #[test]
    fn a_tsumo_on_the_kong_replacement_scores_win_on_kong() {
        let wall = swapped_wall(&KONG_TSUMO_FIXTURE);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");

        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));
        // Only South may claim (the kong and the pung — its hand plus
        // the 1d is not a win; no other seat holds a 1d).
        assert_eq!(
            engine.observe(Seat::South).my_claims,
            vec![ClaimOption::Kong, ClaimOption::Pung, ClaimOption::Pass]
        );
        assert!(engine.observe(Seat::West).my_claims.is_empty());
        assert!(engine.observe(Seat::North).my_claims.is_empty());

        engine
            .apply(Command::Kong {
                by: Seat::South,
                kind: KongKind::Open,
                tile: one_d,
            })
            .expect("the kong is legal");
        let state = engine.state();
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Tail
            }
        ));
        // The flag inputs (D2): the last tail draw was South's kong
        // replacement — 11 concealed tiles (the 5d), after the eight
        // tail flowers were exposed and re-replaced.
        assert_eq!(state.last_draw, Some((Seat::South, TurnSource::Tail)));
        assert!(state.last_tail_draw_was_kong);
        assert_eq!(state.players[1].hand.len(), 11);
        assert_eq!(state.players[1].flowers.len(), 8);

        let events = engine
            .apply(Command::Tsumo { by: Seat::South })
            .expect("the tsumo is legal");
        let Outcome::Win { winners, transfers } = terminal_win(&engine) else {
            panic!("the kong replacement is a win")
        };
        assert_eq!(events.len(), 1);
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::South);
        assert_eq!(winners[0].total, 7);
        assert_eq!(winners[0].points, Points::new(512));
        let items = winners[0].items.clone();
        assert_eq!(items.len(), 5);
        assert!(items.contains(&(FanName::SelfPick, 1)));
        assert!(
            items.contains(&(FanName::WinOnKong, 1)),
            "the win is on a kong replacement — the win-on-kong fan"
        );
        assert!(items.contains(&(FanName::RedDragon, 1)));
        assert!(items.contains(&(FanName::AllFourSeasons, 2)));
        assert!(items.contains(&(FanName::AllFourFlowers, 2)));
        assert!(
            !items.iter().any(|(name, _)| *name == FanName::NoFlowers),
            "South exposed the tail's eight flowers — no no-flowers fan"
        );
        // The tsumo split at 7 faan (base 8 × spicy 128 ÷ 2 = 512
        // quarter units): +192 points to South, −64 from each
        // opponent.
        assert_eq!(
            *transfers,
            [
                Points::new(-256),
                Points::new(768),
                Points::new(-256),
                Points::new(-256)
            ]
        );
    }

    /// T4.1.1 part 2 (AC-5, D1): a kong replacement that exhausts the
    /// tail ends the hand in an explicit draw — never a panic or a
    /// `.expect`.
    ///
    /// The fixture: `dead_wall` 8 (the dead zone is the last eight
    /// positions); the eight flowers sit at in-game positions 53–60,
    /// so the first eight turns each draw a flower and take one tail
    /// replacement (draining the tail from 143 to 136). The remaining
    /// 75 head draws (61–135) then exhaust the live wall, and the
    /// final discard — North's 9d, which East kongs with the 9d×3
    /// swapped into his hand — finds the tail already empty (135 <
    /// 136): the kong meld forms, and the hand ends in
    /// `Terminal(Draw)`.
    #[test]
    fn a_kong_replacement_that_exhausts_the_tail_ends_in_a_draw() {
        let rules = Ruleset {
            dead_wall: 8,
            ..Default::default()
        };
        let wall = swapped_wall(&[
            (53, 136),
            (54, 137),
            (55, 138),
            (56, 139),
            (57, 140),
            (58, 141),
            (59, 142),
            (60, 143),
            (33, 44),
            (34, 48),
        ]);
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let nine_d: TileKind = "9d".parse().expect("a tile name");

        // Everyone discards their first kind, keeping the 9d: East
        // keeps its 9d×3 (the kong), North keeps its 9d for the final
        // discard. The 84th discard (North's) finds the live wall
        // empty.
        let mut kong_events = Vec::new();
        loop {
            match engine.state().phase {
                Phase::Terminal(_) => break,
                _ => {
                    let seat = in_turn(&engine);
                    let tile = if seat == Seat::North && engine.state().wall.live_remaining() == 0 {
                        nine_d
                    } else {
                        first_kind_other_than(&engine, seat, nine_d)
                    };
                    engine
                        .apply(Command::Discard { by: seat, tile })
                        .expect("a discard is legal in turn");
                    if matches!(engine.state().phase, Phase::ClaimsOpen { .. }) {
                        let claims = engine
                            .state()
                            .claims
                            .as_ref()
                            .expect("the claims phase carries its record");
                        if claims.eligible[Seat::East.index()].kong {
                            kong_events = engine
                                .apply(Command::Kong {
                                    by: Seat::East,
                                    kind: KongKind::Open,
                                    tile: nine_d,
                                })
                                .expect("the kong is legal");
                        } else {
                            let mut ev = Vec::new();
                            pass_through_claims(&mut engine, &mut ev);
                        }
                    }
                }
            }
        }
        // The kong's step (seq 85 — the deal is seq 1, 84 discards
        // follow): the `Kong` event, then the explicit terminal draw —
        // the replacement hit the exhausted tail (D1).
        assert_eq!(
            kong_events,
            vec![
                Event {
                    seq: 85,
                    kind: EventKind::Kong {
                        by: Seat::East,
                        tile: nine_d,
                        from: Seat::North
                    },
                },
                Event {
                    seq: 85,
                    kind: EventKind::Terminal {
                        outcome: Outcome::Draw
                    }
                },
            ]
        );
        let state = engine.state();
        assert!(matches!(state.phase, Phase::Terminal(Outcome::Draw)));
        // The kong meld formed before the draw ended the hand, the
        // triplet left East's hand, and the claimed 9d left North's
        // river. The wall is fully exhausted: head 136, tail 135.
        assert_eq!(
            state.players[0].melds,
            vec![Meld {
                kind: MeldKind::Kong { concealed: false },
                tile: nine_d,
                source: Some(Seat::North),
            }]
        );
        assert_eq!(state.players[0].hand.get(nine_d), 0);
        assert_eq!(
            state.discards[3].len(),
            20,
            "the claimed 9d left North's river"
        );
        assert_eq!(state.wall.head, 136);
        assert_eq!(state.wall.tail, 135);
        // A draw pays nothing: the scores are untouched.
        assert!(state.players.iter().all(|p| p.score.quarter_points() == 0));
    }

    /// T4.1.1 part 2 (AC-6, D6): a pass on a kong-eligible (non-winning)
    /// discard feeds the boat rule nothing — `passed_wins` is win-based
    /// (FR-P5). South may kong East's 1d but passes: the pass records
    /// no kind (a later same-kind ron by South would not be blocked),
    /// and the discard stands.
    #[test]
    fn a_pass_on_a_kong_eligible_discard_feeds_no_boat_rule() {
        let wall = swapped_wall(&[(1, 5), (2, 6), (3, 7)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        assert!(
            matches!(engine.state().phase, Phase::ClaimsOpen { .. }),
            "South (1d×3) may claim the 1d"
        );
        engine
            .apply(Command::Pass { by: Seat::South })
            .expect("the pass is legal");
        // South was the only eligible seat: the phase resolves on the
        // pass — the 1d stands in East's river, and the turn advances
        // to South (East's left) with a head draw.
        let state = engine.state();
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Head
            }
        ));
        assert_eq!(state.discards[0].len(), 1);
        assert_eq!(state.discards[0][0].kind(), one_d);
        // The boat rule is untouched: the pass on a non-winning
        // discard records no kind.
        assert!(state.passed_wins.iter().all(BTreeSet::is_empty));
    }

    // T4.2.1 part 1 acceptance: the in-turn concealed kong — the
    // direct formation (rob flag off), the rob-claims phase (the
    // default flag on), its pass bookkeeping and command legality,
    // the kind privacy (FR-K4), the win-condition flags on the
    // replacement (FR-K2), the menzen-break wiring (FR-V6), the D1
    // tail exhaustion, and the FR-C8 claim-side rejection.
    // ──────────────────────────────────────────────────────────────

    /// T4.2.1 part 1 (AC-1): with `orphans_may_rob_concealed_kong`
    /// off, an in-turn concealed kong forms **directly** on the
    /// declaration — the four copies leave the hand and join the
    /// concealed meld (no source), the tail's eight flowers are
    /// exposed and re-replaced, and the 9th tail tile (a White) enters
    /// the hand. The konger holds the turn with the replacement
    /// (`InTurn { Tail }`, D2), and its following discard opens its
    /// own claims phase.
    #[test]
    fn a_concealed_kong_forms_directly_when_robbing_is_off() {
        // North gains a 4s (West's jump slot): after the kong,
        // East's 4s discard is claimable — North (a 4s pair) pungs.
        // West (a 3s, no 4s) and South (one 4s, no chow window) are
        // not eligible: the chow belongs to the discarder's left
        // (South) alone. The second swap (20, 41) breaks the
        // labeled wall's seven-pairs trap: with a 6d×3, South's
        // 4s discard would otherwise complete a seven-pairs win
        // (2d×4, 6d×4, 1s×4, 4s×2).
        let wall = swapped_wall(&[(50, 44), (20, 41)]);
        let rules = Ruleset {
            orphans_may_rob_concealed_kong: false,
            ..Default::default()
        };
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");

        // East (the dealer, in turn on the deal) holds 1d×4 and
        // declares the concealed kong.
        let events = engine
            .apply(Command::Kong {
                by: Seat::East,
                kind: KongKind::Concealed,
                tile: one_d,
            })
            .expect("the concealed kong is legal in turn (FR-K2)");
        // One step (seq 2): the `ConcealedKong` event (no tile —
        // FR-K4), then the replacement's eight tail flowers exposed
        // and re-replaced (tail order: bamboo → spring), then the
        // tile-less `Drew` — the White is private to East.
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 2,
                    kind: EventKind::ConcealedKong { by: Seat::East }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Bamboo
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Chrysanthemum
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Orchid
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Plum
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Winter
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Autumn
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Summer
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Spring
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Drew { by: Seat::East }
                },
            ]
        );
        let state = engine.state();
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Tail
            }
        ));
        // The four 1d left East's hand and joined the concealed kong
        // (no source — the tiles never touched a river); the
        // replacement (10 + 1 = 11 concealed tiles, the kong seat's
        // 14 − 3 invariant) and the rack's eight tail flowers;
        // D2: the last tail draw was a kong replacement.
        assert_eq!(state.players[0].hand.get(one_d), 0);
        assert_eq!(
            state.players[0].melds,
            vec![Meld {
                kind: MeldKind::Kong { concealed: true },
                tile: one_d,
                source: None,
            }]
        );
        assert_eq!(state.players[0].hand.len(), 11);
        assert_eq!(state.players[0].flowers.len(), 8);
        assert_eq!(state.last_draw, Some((Seat::East, TurnSource::Tail)));
        assert!(state.last_tail_draw_was_kong);
        // No river moved: a concealed kong never touches a river.
        assert!(state.discards.iter().all(Vec::is_empty));

        // East's following discard (4s) opens its own claims phase —
        // North (a 4s pair) pungs.
        let four_s: TileKind = "4s".parse().expect("a tile name");
        let events = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: four_s,
            })
            .expect("the discard is legal in turn");
        assert_eq!(events.len(), 1, "the claims phase opens on the discard");
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));
        assert_eq!(
            engine.observe(Seat::North).my_claims,
            vec![ClaimOption::Pung, ClaimOption::Pass]
        );
        assert!(
            engine.observe(Seat::West).my_claims.is_empty(),
            "West holds no 4s (and is not the left seat): no claim"
        );
        assert!(
            engine.observe(Seat::South).my_claims.is_empty(),
            "South holds one 4s, no chow window, and the 6d×3
            breaks its seven-pairs shape: no claim"
        );
        let mut ev = Vec::new();
        pass_through_claims(&mut engine, &mut ev);
        // North passed: the discard stands and the turn advances
        // to South (East's left) with a head draw.
        assert!(matches!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Head
            }
        ));
    }

    /// T4.2.1 part 1 (AC-2): the default (rob allowed) — the
    /// declaration opens the `RobKongClaims` phase: the kong is **not
    /// formed yet** (the four tiles stay in the konger's hand — it
    /// holds its pre-kong 14-tile turn), the other three seats each
    /// hold exactly a `Pass` (the konger nothing), and only the
    /// pass-all forms the kong and draws the replacement (the A2
    /// replacement pattern, at the declaration's seq).
    #[test]
    fn a_concealed_kong_opens_the_rob_phase_by_default() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");

        let events = engine
            .apply(Command::Kong {
                by: Seat::East,
                kind: KongKind::Concealed,
                tile: one_d,
            })
            .expect("the concealed kong is legal in turn (FR-K2)");
        // One event: the `ConcealedKong` (no tile — FR-K4). The kong
        // is not formed yet — no replacement draw, no `Drew`.
        assert_eq!(
            events,
            vec![Event {
                seq: 2,
                kind: EventKind::ConcealedKong { by: Seat::East }
            }]
        );
        let state = engine.state();
        assert_eq!(
            state.phase,
            Phase::RobKongClaims {
                tile: TileId(0),
                konger: Seat::East,
                added: false,
            }
        );
        // The kong is not formed: East still holds the four 1d (its
        // 14-tile turn), no meld, no replacement.
        assert_eq!(state.players[0].hand.get(one_d), 4);
        assert_eq!(state.players[0].hand.len(), 14);
        assert!(state.players[0].melds.is_empty());
        // The public projection: the konger is public, the concealed
        // kong's kind is not.
        assert_eq!(
            engine.observe(Seat::South).phase,
            PhasePublic::RobKongClaims {
                konger: Seat::East,
                tile: None
            }
        );
        // The other three seats each hold exactly a `Pass` (part 1 —
        // the rob `Win` lands in part 2); the konger holds nothing
        // (it is not a claimant), and its own view keeps its 14-tile
        // hand.
        for seat in [Seat::South, Seat::West, Seat::North] {
            assert_eq!(
                engine.observe(seat).my_claims,
                vec![ClaimOption::Pass],
                "seat {seat:?} may pass the rob claim"
            );
        }
        assert!(engine.observe(Seat::East).my_claims.is_empty());
        // The kong is not formed for the other seats either: no meld
        // is visible while the phase is open.
        for seat in [Seat::South, Seat::West, Seat::North] {
            assert!(engine.observe(seat).melds.is_empty());
        }

        // The konger is not a claimant: its `Pass` is
        // `ClaimUnavailable` (like a claim from a non-eligible seat in
        // the claims phase).
        assert_eq!(
            engine.apply(Command::Pass { by: Seat::East }).unwrap_err(),
            CommandError::ClaimUnavailable {
                by: Seat::East,
                command: Command::Pass { by: Seat::East },
            }
        );
        // Part 1: no seat is rob-win-eligible — a `Win` is
        // `ClaimUnavailable` for every seat (part 2 adds the win).
        assert_eq!(
            engine.apply(Command::Win { by: Seat::South }).unwrap_err(),
            CommandError::ClaimUnavailable {
                by: Seat::South,
                command: Command::Win { by: Seat::South },
            }
        );
        // Non-rob commands are `WrongPhase` (the phase is not in
        // turn, and `Discard` is not a rob answer).
        assert_eq!(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: one_d
                })
                .unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::East,
                command: Command::Discard {
                    by: Seat::East,
                    tile: one_d
                }
            }
        );

        // The passes: bookkeeping within the declaration's step (no
        // seq increment) until the last, which resolves.
        assert!(engine.apply(Command::Pass { by: Seat::South }).is_ok());
        assert!(engine.state().seq == 2, "a pass is not a step (FR-B4)");
        assert!(
            matches!(engine.state().phase, Phase::RobKongClaims { .. }),
            "the phase stays open until every non-konger seat passes"
        );
        // A repeat `Pass` is `WrongPhase` (the seat has answered, D7).
        assert_eq!(
            engine.apply(Command::Pass { by: Seat::South }).unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::South,
                command: Command::Pass { by: Seat::South },
            }
        );
        assert!(engine.apply(Command::Pass { by: Seat::West }).is_ok());
        let events = engine
            .apply(Command::Pass { by: Seat::North })
            .expect("the last pass is legal");
        // The resolution carries the declaration's seq (2): the
        // replacement's eight tail flowers and the tile-less `Drew`
        // (the White is private to East).
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Bamboo
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Chrysanthemum
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Orchid
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Plum
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Winter
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Autumn
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Summer
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::East,
                        flower: Flower::Spring
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Drew { by: Seat::East }
                },
            ]
        );
        let state = engine.state();
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Tail
            }
        ));
        assert_eq!(state.players[0].hand.get(one_d), 0);
        assert_eq!(
            state.players[0].melds,
            vec![Meld {
                kind: MeldKind::Kong { concealed: true },
                tile: one_d,
                source: None,
            }]
        );
        assert_eq!(state.players[0].hand.len(), 11);
        assert!(
            state.rob_kong.is_none(),
            "the record is dropped at resolution"
        );
        assert!(state.last_tail_draw_was_kong);
    }

    /// T4.2.1 part 1 (AC-3, FR-K4/§11): the konged kind is private
    /// to the konger. The fixture is crafted so the kind (1d) is a
    /// neighbor's live chow window — South holds the 2d and a 3d, so
    /// a 1d discard would complete a 1-2-3d run — and the kong is
    /// exactly the fact that kills that window (all four 1d are gone).
    /// The other seats' observations show the meld as `tile: None`
    /// (the kind `Some` only to the owner), the phase projection
    /// carries no kind, and no event in the stream carries one.
    #[test]
    fn a_concealed_kong_leaks_no_kind_to_the_other_seats() {
        // South's jump slot (49) becomes a 3d (from West's 8): South
        // holds the 2d×4 + 3d — a live 1-2-3d window on the 1d.
        let wall = swapped_wall(&[(49, 8)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, deal_events) = Engine::begin_hand(setup).expect("a valid setup");
        let mut events = deal_events;
        let one_d: TileKind = "1d".parse().expect("a tile name");

        // South's live window (the kind the kong kills, if leaked):
        // the 2d and the 3d in hand.
        let two_d: TileKind = "2d".parse().expect("a tile name");
        let three_d: TileKind = "3d".parse().expect("a tile name");
        assert!(engine.state().players[1].hand.get(two_d) >= 1);
        assert!(engine.state().players[1].hand.get(three_d) >= 1);

        // The declaration: the phase is public (the konger), the kind
        // is not.
        events.extend(
            engine
                .apply(Command::Kong {
                    by: Seat::East,
                    kind: KongKind::Concealed,
                    tile: one_d,
                })
                .expect("the concealed kong is legal in turn"),
        );
        assert_eq!(
            engine.observe(Seat::South).phase,
            PhasePublic::RobKongClaims {
                konger: Seat::East,
                tile: None
            }
        );
        // While the phase is open the kong is not formed at all: the
        // other seats see no meld (and nothing else new).
        for seat in [Seat::South, Seat::West, Seat::North] {
            assert!(engine.observe(seat).melds.is_empty());
        }

        // The three passes resolve the phase (the kong forms, the
        // replacement is drawn).
        for seat in [Seat::South, Seat::West, Seat::North] {
            events.extend(
                engine
                    .apply(Command::Pass { by: seat })
                    .expect("the pass is legal"),
            );
        }

        // After formation: every seat sees the kong meld, but only
        // the konger sees the kind — the others see `tile: None` (the
        // staged opacity rule, FR-K4).
        for seat in [Seat::South, Seat::West, Seat::North] {
            let melds = engine.observe(seat).melds;
            assert_eq!(
                melds,
                vec![MeldView {
                    by: Seat::East,
                    tile: None,
                    kind: MeldKind::Kong { concealed: true },
                    source: None,
                }],
                "seat {seat:?} must not see the konged kind"
            );
        }
        let own = engine.observe(Seat::East).melds;
        assert_eq!(
            own,
            vec![MeldView {
                by: Seat::East,
                tile: Some(one_d),
                kind: MeldKind::Kong { concealed: true },
                source: None,
            }]
        );
        // The event stream never carries the kind: every event is a
        // kind-free one (the deal, the declaration, the replacement's
        // flowers and draw).
        for event in &events {
            assert!(
                matches!(
                    event.kind,
                    EventKind::HandStarted { .. }
                        | EventKind::ConcealedKong { .. }
                        | EventKind::FlowerExposed { .. }
                        | EventKind::Drew { .. }
                ),
                "the event stream must not leak the konged kind: {event:?}"
            );
        }
    }

    /// T4.2.1 part 1 (AC-4, FR-K2): a tsumo on the concealed kong's
    /// replacement scores `WinOnKong`. The fixture: East's deal is
    /// 1d×4 + 2s/3s/4s/5s/6s/7s + Red×3 + an 8s; East discards the
    /// 8s, draws the 5s back from the head (position 56), kongs the
    /// 1d (rob flag off — the formation is direct), and the kong's
    /// tail replacement (the 5s at position 137) completes the hand:
    /// 2-3-4s, 5-6-7s, a Red pung, and the 5s pair. The tsumo scores
    /// ConcealedHand + RedDragon + SelfPick + WinOnKong = 4 faan.
    ///
    /// The fixture is a sequential (not disjoint-pair) swap list, so
    /// it is documented by its final layout: East's deal slots hold
    /// 1d×4 (0–3), 2s (16), 3s (17), 4s (18), 5s (19), 6s (32), 7s
    /// (33), Red×3 (34, 35, 48), and the 8s (52); head position 56
    /// (East's next draw) is the 5s (ID 53); the tail zone holds
    /// Bamboo (143), Chrysanthemum (142), Orchid (141), and the 5s
    /// (ID 55) at position 140 — the kong's replacement chain
    /// exposes the three flowers and then takes the 5s. The Plum
    /// sits at the unused position 100, and the four seasons
    /// (Spring 136, Summer 137, Autumn 138, Winter 139) sit undrawn
    /// below the stop: the winner holds three plant flowers — no
    /// own-wind flower (East's plum is absent) and no all-four
    /// flowers — and no seasons at all, so the score stays at the
    /// four pinned fans. No seat but East holds a Red, a 1d, or more
    /// than one 5s.
    const CONCEALED_KONG_TSUMO_FIXTURE: [(usize, usize); 13] = [
        (16, 40),  // 2s into East's slot 16.
        (17, 44),  // 3s into East's slot 17.
        (18, 48),  // 4s into East's slot 18.
        (19, 52),  // 5s into East's slot 19.
        (32, 56),  // 6s into East's slot 32.
        (33, 60),  // 7s into East's slot 33.
        (34, 124), // a Red dragon into East's slot 34.
        (35, 125), // a Red dragon into East's slot 35.
        (48, 126), // a Red dragon into East's slot 48.
        (52, 64),  // 8s into East's slot 52.
        (56, 53),  // the 5s (ID 53) at East's head draw, position 56.
        (140, 55), // the 5s (ID 55) at tail position 140 (the stop).
        (55, 100), // the Plum into the unused position 100.
    ];

    /// Drives the AC-4/AC-7 fixture to the tsumo: East discards the
    /// 8s, the three opponents discard unclaimable kinds (South its
    /// 2d, West a 7d, North a 4d), East draws the 5s from the head,
    /// declares the concealed kong (rob flag off), and tsumos on the
    /// replacement.
    fn drive_concealed_kong_tsumo(engine: &mut Engine) -> (Vec<Event>, Vec<Event>) {
        let eight_s: TileKind = "8s".parse().expect("a tile name");
        let two_d: TileKind = "2d".parse().expect("a tile name");
        let seven_d: TileKind = "7d".parse().expect("a tile name");
        let four_d: TileKind = "4d".parse().expect("a tile name");
        let one_d: TileKind = "1d".parse().expect("a tile name");

        // East's deal-turn discard: the 8s (unclaimable — no seat
        // holds an 8s or a 6/7/9s window).
        let mut events = engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: eight_s,
            })
            .expect("the discard is legal in turn");
        assert!(
            matches!(
                engine.state().phase,
                Phase::InTurn {
                    seat: Seat::South,
                    ..
                }
            ),
            "the 8s is unclaimable — the turn advances to South"
        );
        // South discards its 2d (unclaimable — no seat holds a 2d).
        let seat = in_turn(engine);
        let tile = first_kind_of(engine, seat);
        assert_eq!(tile, two_d, "South's first kind is the 2d");
        events.extend(
            engine
                .apply(Command::Discard { by: seat, tile })
                .expect("a discard is legal in turn"),
        );
        // West discards a 7d (unclaimable — no seat holds a 7d, and
        // North lacks the 6d for the 5-6-7d / 6-7-8d windows); North
        // a 4d (unclaimable — no seat holds a 4d).
        for (expected, tile) in [(Seat::West, seven_d), (Seat::North, four_d)] {
            let seat = in_turn(engine);
            assert_eq!(seat, expected);
            events.extend(
                engine
                    .apply(Command::Discard { by: seat, tile })
                    .expect("a discard is legal in turn"),
            );
        }
        // East draws the 5s from the head (position 56) and declares
        // the concealed kong (rob flag off — the formation is
        // direct: the meld, the three tail flowers, the 5s
        // replacement).
        let kong_events = engine
            .apply(Command::Kong {
                by: Seat::East,
                kind: KongKind::Concealed,
                tile: one_d,
            })
            .expect("the concealed kong is legal in turn");
        let state = engine.state();
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Tail
            }
        ));
        // The replacement: the 5s (the chain exposed the three tail
        // flowers first) — the last tail draw was a kong replacement
        // (D2), 11 concealed tiles.
        assert_eq!(state.last_draw, Some((Seat::East, TurnSource::Tail)));
        assert!(state.last_tail_draw_was_kong);
        assert_eq!(state.players[0].hand.len(), 11);
        let five_s: TileKind = "5s".parse().expect("a tile name");
        assert_eq!(state.players[0].hand.get(five_s), 3);
        // The tsumo on the replacement (234s + 567s + Red×3 + 5s pair).
        let tsumo_events = engine
            .apply(Command::Tsumo { by: Seat::East })
            .expect("the tsumo is legal");
        (
            events,
            kong_events.into_iter().chain(tsumo_events).collect(),
        )
    }

    #[test]
    fn a_tsumo_on_the_concealed_kong_replacement_scores_win_on_kong() {
        let wall = swapped_wall(&CONCEALED_KONG_TSUMO_FIXTURE);
        let rules = Ruleset {
            orphans_may_rob_concealed_kong: false,
            ..Default::default()
        };
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        drive_concealed_kong_tsumo(&mut engine);

        let Outcome::Win { winners, transfers } = terminal_win(&engine) else {
            panic!("the replacement is a win")
        };
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::East);
        assert_eq!(winners[0].total, 4);
        // 4 faan: the hand value is 2^4 = 16 points = 64 quarter
        // units (the `points` field).
        assert_eq!(winners[0].points, Points::new(64));
        let items = winners[0].items.clone();
        assert_eq!(items.len(), 4);
        assert!(items.contains(&(FanName::SelfPick, 1)));
        assert!(items.contains(&(FanName::ConcealedHand, 1)));
        assert!(items.contains(&(FanName::RedDragon, 1)));
        assert!(
            items.contains(&(FanName::WinOnKong, 1)),
            "the win is on a concealed-kong replacement — the win-on-kong fan"
        );
        // The tsumo split at 4 faan: each loser pays half the hand
        // value (8 points = 32 quarter units), the dealer collects
        // 24 points = 96 quarter units.
        assert_eq!(
            *transfers,
            [
                Points::new(96),
                Points::new(-32),
                Points::new(-32),
                Points::new(-32)
            ]
        );
    }

    /// T4.2.1 part 1 (AC-5, D1): a concealed-kong replacement that
    /// exhausts the tail ends the hand in an explicit draw — never a
    /// panic or an `.expect`.
    ///
    /// The fixture (the A2 pattern): `dead_wall` 8 (the dead zone is
    /// the last eight positions); the eight flowers sit at in-game
    /// head positions 53–60, so the first eight turns each draw a
    /// flower and take one tail replacement (draining the tail from
    /// 143 to 135 — the tail never moves again, no flower remains in
    /// the live stream). The drive is the A2 long loop: every seat
    /// discards its first kind other than the 4d (North keeps its
    /// 4d×4 — the reserved kong), the claims pass through, and the
    /// head stream runs to the live/dead boundary (position 135 is
    /// the last live tile). North's turn on which its own draw takes
    /// that last live tile (`live_remaining` 0) declares the
    /// concealed kong: the replacement draw finds the pointers
    /// crossed (tail 135 below head 136) — the kong meld forms, and
    /// the hand ends in `Terminal(Draw)`.
    #[test]
    fn a_concealed_kong_replacement_that_exhausts_the_tail_ends_in_a_draw() {
        let rules = Ruleset {
            dead_wall: 8,
            orphans_may_rob_concealed_kong: false,
            ..Default::default()
        };
        let wall = swapped_wall(&[
            (53, 136),
            (54, 137),
            (55, 138),
            (56, 139),
            (57, 140),
            (58, 141),
            (59, 142),
            (60, 143),
        ]);
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let four_d: TileKind = "4d".parse().expect("a tile name");
        // No flowers in the deal: the tail is untouched (the flowers
        // ride the head stream at positions 53–60), and the deal took
        // the first 53 head tiles (the 13×4 + the dealer's 14th).
        assert_eq!(engine.state().wall.head, 53);
        assert_eq!(engine.state().wall.tail, 143);

        // The long drive: every seat discards its first kind other
        // than the 4d (North keeps its 4d×4 — the reserved kong),
        // the claims pass through, and the head runs to the last
        // live tile. North's turn whose draw took the last live tile
        // (live 0 at turn start) is the kong turn: the replacement
        // hits the exhausted tail (D1).
        let mut kong_events = Vec::new();
        loop {
            match engine.state().phase {
                Phase::Terminal(_) => break,
                _ => {
                    let seat = in_turn(&engine);
                    if seat == Seat::North && engine.state().wall.live_remaining() == 0 {
                        kong_events = engine
                            .apply(Command::Kong {
                                by: Seat::North,
                                kind: KongKind::Concealed,
                                tile: four_d,
                            })
                            .expect("the concealed kong is legal in turn");
                    } else {
                        let tile = first_kind_other_than(&engine, seat, four_d);
                        engine
                            .apply(Command::Discard { by: seat, tile })
                            .expect("a discard is legal in turn");
                        if matches!(engine.state().phase, Phase::ClaimsOpen { .. }) {
                            let mut ev = Vec::new();
                            pass_through_claims(&mut engine, &mut ev);
                        }
                    }
                }
            }
        }
        // The declaration's step (seq 85 — the deal is seq 1, 83
        // discards follow): the `ConcealedKong` event, then the
        // explicit terminal draw — the replacement hit the exhausted
        // tail (D1).
        assert_eq!(
            kong_events,
            vec![
                Event {
                    seq: 85,
                    kind: EventKind::ConcealedKong { by: Seat::North }
                },
                Event {
                    seq: 85,
                    kind: EventKind::Terminal {
                        outcome: Outcome::Draw
                    }
                }
            ]
        );
        let state = engine.state();
        assert!(matches!(state.phase, Phase::Terminal(Outcome::Draw)));
        // The kong meld formed before the draw ended the hand, and
        // the four 4d left North's hand. The wall is exhausted with
        // the pointers crossed (head 136, tail 135). A draw pays
        // nothing.
        assert_eq!(
            state.players[3].melds,
            vec![Meld {
                kind: MeldKind::Kong { concealed: true },
                tile: four_d,
                source: None,
            }]
        );
        assert_eq!(state.players[3].hand.get(four_d), 0);
        assert_eq!(state.wall.head, 136);
        assert_eq!(state.wall.tail, 135);
        assert!(state.players.iter().all(|p| p.score.quarter_points() == 0));
    }

    /// T4.2.1 part 1 (AC-6, FR-C8): a kong may not follow a claimed
    /// turn. South pungs East's 1d and enters `InTurn { Claim }` —
    /// with a 1s×4 in hand (a legal concealed kong, had it not been
    /// on a claimed turn), and the in-turn concealed kong is rejected
    /// `WrongPhase` on the claimed turn.
    #[test]
    fn the_claimant_cannot_declare_a_concealed_kong() {
        let wall = swapped_wall(&[(2, 4), (3, 5)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        engine
            .apply(Command::Pung { by: Seat::South })
            .expect("the pung is legal");
        assert!(matches!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Claim
            }
        ));
        let one_s: TileKind = "1s".parse().expect("a tile name");
        assert_eq!(
            engine.state().players[1].hand.get(one_s),
            4,
            "South holds a legal concealed kong (a claimed turn forbids it)"
        );
        let kong = Command::Kong {
            by: Seat::South,
            kind: KongKind::Concealed,
            tile: one_s,
        };
        assert_eq!(
            engine.apply(kong).unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::South,
                command: kong,
            }
        );
    }

    /// T4.2.1 part 1 (AC-7, FR-V6): `FaanContext::concealed_kong_broke_menzen`
    /// is wired from the rule + the kong bookkeeping at the scoring
    /// sites — with `concealed_kong_breaks_concealed_hand` on, the
    /// concealed kong breaks the menzen and the tsumo on the
    /// replacement scores RedDragon + SelfPick + WinOnKong = 3 faan
    /// (no ConcealedHand); with the rule off (the default) the same
    /// hand scores the ConcealedHand too (4 faan). No scoring logic
    /// changes — only the flag's input.
    #[test]
    fn concealed_kong_breaks_menzen_only_when_the_rule_is_on() {
        let wall = swapped_wall(&CONCEALED_KONG_TSUMO_FIXTURE);
        for (breaks, expected_total, expected_points) in [(false, 4u8, 64i64), (true, 3u8, 32i64)] {
            let rules = Ruleset {
                orphans_may_rob_concealed_kong: false,
                concealed_kong_breaks_concealed_hand: breaks,
                ..Default::default()
            };
            let mut setup = labeled_setup();
            setup.rules = rules;
            setup.wall = wall;
            let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
            drive_concealed_kong_tsumo(&mut engine);

            let Outcome::Win { winners, .. } = terminal_win(&engine) else {
                panic!("the replacement is a win")
            };
            let winner = &winners[0];
            assert_eq!(
                winner.total, expected_total,
                "rule on: {breaks}, expected total {expected_total}"
            );
            assert_eq!(
                winner.points,
                Points::new(expected_points),
                "rule on: {breaks}"
            );
            let items = winner.items.clone();
            assert!(
                items.contains(&(FanName::WinOnKong, 1)),
                "rule on: {breaks}"
            );
            assert!(items.contains(&(FanName::SelfPick, 1)), "rule on: {breaks}");
            assert!(
                items.contains(&(FanName::RedDragon, 1)),
                "rule on: {breaks}"
            );
            assert_eq!(
                items.contains(&(FanName::ConcealedHand, 1)),
                !breaks,
                "the menzen is broken exactly when the rule is on"
            );
        }
    }

    // ─────────────────────────────────────────────────────────────
    // T4.2.1 part 2: the in-turn added kong (FR-K1) and the double
    // kong (FR-K5).
    //
    // Fixture design — the deal is three 4-tile packets in seat
    // order (E, S, W, N) plus the 5-tile jump block (E, S, W, N, E),
    // so with dealer East:
    //   E: 0–3, 16–19, 32–35, 48, 52
    //   S: 4–7, 20–23, 36–39, 49
    //   W: 8–11, 24–27, 40–43, 50
    //   N: 12–15, 28–31, 44–47, 51
    // and the head stream starts at position 53 (5s). Every discard
    // below is checked unclaimable against all three other hands
    // (no ron — the labeled walls keep three kong-sets apart from a
    // winning pair, no pung, no chow for the discarder's next seat).
    //
    // The double-kong line (ADDED_KONG_FIXTURE): South = 1d×2, 2m,
    // 3m, 4m, 6d×3, 6s, 7s, 8s, 9s, 5m; East = 7s, 2d×2, 1d, 6d,
    // 5d×3, 9d×4, 4s, 5s.
    //   - East discards 1d (step 2); South pungs it (its 1d×2).
    //   - South discards 5m (3); West 3d (4); North 8d (5) — all
    //     unclaimable (no win, no pung, no chow — the 5m is
    //     isolated in every 13-tile hand). Head draws: W 53, N 54,
    //     E 55 (all 5s).
    //   - East discards 6d (6); South kongs (its 6d×3 + the
    //     discard). Replacement: 143 = Bamboo (flower), 142 = 1d —
    //     the fourth 1d is the kong's own replacement (FR-K5).
    //   - South declares the added kong of 1d (step 7) — a genuine
    //     double kong (its fourth tile is the kong-replacement
    //     draw). Its replacement: 141 = 6s — the tsumo (234m +
    //     789s + 6s pair, KongOnKong + SelfPick = 9 faan).
    //
    // The 1d at 142 is chained through live position 61, and the
    // displaced flowers (Chrysanthemum at 61, Orchid at 57) sit at
    // head positions no test on this line draws (W's next draw is
    // the 5d at 56).
    const ADDED_KONG_FIXTURE: [(usize, usize); 14] = [
        (0, 61),   // 7s into East's slot 0; 1d into live 61;
        (61, 142), // 1d at tail 142 (the open-kong replacement); the
        //          // Chrysanthemum into live 61.
        (1, 4),   // 1d into South's slot 4 (2d into 1);
        (2, 5),   // 1d into South's slot 5 (2d into 2);
        (6, 80),  // 3m into South's slot 6 (2d into 80);
        (7, 76),  // 2m into South's slot 7 (2d into 76);
        (16, 23), // 6d into East's slot 16 (5d into 23);
        (23, 56), // 6s into South's slot 23 (5d into live 56);
        (36, 84), // 4m into South's slot 36 (1s into 84);
        (37, 60), // 7s into 37 (1s into 60);
        (38, 64), // 8s into 38 (1s into 64);
        (39, 68), // 9s into 39 (1s into 68);
        (49, 88), // 5m into South's slot 49 (4s into 88).
        (141, 57), // 6s at tail 141 (the added-kong replacement); the
                  //          // Orchid into live 57.
    ];

    // The negative double-kong line (ADDED_KONG_DEALT_FOURTH_
    // FIXTURE): the fourth 1d is from the deal, not a kong
    // replacement — South = 1d×3, 2m, 3m, 4m, 6d×3, 7s, 8s, 9s, 5m;
    // East = 2d×3, 1d, 6d, 5d×3, 9d×4, 4s, 5s. Same drive as the
    // double-kong line (South discards the 5m), but the open-kong
    // replacement settles on the 6s (142), so the 1d in hand is the
    // dealt copy: declaring the added kong on the replacement turn
    // must NOT set the double-kong fact (FR-K5 is the 4th tile's
    // provenance, not the declaration turn).
    const ADDED_KONG_DEALT_FOURTH_FIXTURE: [(usize, usize); 13] = [
        (0, 4),    // 1d into South's slots 4,
        (1, 5),    // 5,
        (2, 6),    // 6 (East's 2d goes to 0, 1, 2).
        (16, 23),  // 6d into East's slot 16 (5d into 23);
        (23, 80),  // 3m into South's slot 23 (5d into 80).
        (7, 76),   // 2m into South's slot 7 (2d into 76).
        (36, 84),  // 4m into South's slot 36 (1s into 84);
        (37, 60),  // 7s into 37 (1s into 60);
        (38, 64),  // 8s into 38 (1s into 64);
        (39, 68),  // 9s into 39 (1s into 68).
        (49, 88),  // 5m into South's slot 49 (4s into 88).
        (142, 57), // 6s at tail 142 (the open-kong replacement); the
        //          // Chrysanthemum into the live wall (57).
        (141, 58), // 6s at tail 141 (the added-kong replacement); the
                   //          // Orchid into the live wall (58).
    ];

    // The deferred double-kong line (DEFERRED_DOUBLE_KONG_FIXTURE):
    // the genuine line, but South keeps its replacement 1d and
    // declares the added kong on a later HEAD turn — the fact must
    // survive the intervening round (the provenance outlives the
    // declaration turn, FR-K5). South discards the 5m on the
    // replacement turn (step 7), then the 4m on its next turn;
    // West 3d (8, drawing the 5d at 56), North 8d (9, the 6s at
    // 57), East 5d (10, the 6s at 58); South draws the 9s at 59
    // (step 11) and declares the added kong of the 1d on its head
    // turn. Its replacement: 141 = 4m — the tsumo (234m + 678s +
    // 9s pair, KongOnKong + SelfPick = 9 faan — the Bamboo at 143
    // is exposed on the open kong's replacement, so no NoFlowers).
    const DEFERRED_DOUBLE_KONG_FIXTURE: [(usize, usize); 15] = [
        (0, 61),   // 7s into East's slot 0; 1d into live 61;
        (61, 142), // 1d at tail 142 (the open-kong replacement); the
        //          // Chrysanthemum into live 61.
        (1, 4),   // 1d into South's slot 4 (2d into 1);
        (2, 5),   // 1d into South's slot 5 (2d into 2);
        (6, 80),  // 3m into South's slot 6 (2d into 80);
        (7, 76),  // 2m into South's slot 7 (2d into 76);
        (16, 23), // 6d into East's slot 16 (5d into 23);
        (23, 56), // 6s into South's slot 23 (5d into live 56);
        (36, 87), // 4m into South's slot 36 (1s into 87);
        (37, 60), // 7s into 37 (1s into 60);
        (38, 64), // 8s into 38 (1s into 64);
        (39, 71), // 9s into 39 (1s into 71);
        (49, 88), // 5m into South's slot 49 (4s into 88).
        (59, 68), // 9s into live 59 (South's step-11 draw); 6s into 68.
        (141, 84), // 4m at tail 141 (the added-kong replacement); the
                  //          // Orchid into live 84.
    ];

    /// Drives the double-kong line (any of the fixtures above) to
    /// South's turn on the open kong's replacement: East discards
    /// the 1d (step 2), South pungs, the three opponents discard
    /// unclaimable kinds (South 5m, West 3d, North 8d), East
    /// discards the 6d (step 6), and South kongs it (replacement:
    /// the Bamboo flower, then the fixture's tail tile). Returns the
    /// engine (South in turn on `Tail`) and every event so far.
    fn drive_to_open_kong_replacement(
        rules: Ruleset,
        fixture: &[(usize, usize)],
    ) -> (Engine, Vec<Event>) {
        let wall = swapped_wall(fixture);
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = wall;
        let (mut engine, mut events) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let three_d: TileKind = "3d".parse().expect("a tile name");
        let eight_d: TileKind = "8d".parse().expect("a tile name");
        let six_d: TileKind = "6d".parse().expect("a tile name");

        // Step 2: East discards the 1d; South's options depend on
        // its copies (no win — its hand plus the 1d has no pair;
        // no chow — S is not the discarder's next seat for a
        // 1-2-3d window anyway, it holds 2m, not 2d): a triple
        // may kong, a pair only pungs.
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: one_d,
                })
                .expect("the discard is legal in turn"),
        );
        let s_copies = engine.state().players[Seat::South.index()].hand.get(one_d);
        let expected = if s_copies >= 3 {
            vec![ClaimOption::Kong, ClaimOption::Pung, ClaimOption::Pass]
        } else {
            vec![ClaimOption::Pung, ClaimOption::Pass]
        };
        assert_eq!(engine.observe(Seat::South).my_claims, expected);
        events.extend(
            engine
                .apply(Command::Pung { by: Seat::South })
                .expect("the pung is eligible"),
        );
        // Steps 3–5: the unclaimable discards (the head stream: W
        // draws 53, N 54, E 55 — all 5s).
        for (seat, tile) in [
            (Seat::South, five_m_of()),
            (Seat::West, three_d),
            (Seat::North, eight_d),
        ] {
            assert_eq!(in_turn(&engine), seat);
            events.extend(
                engine
                    .apply(Command::Discard { by: seat, tile })
                    .expect("a discard is legal in turn"),
            );
        }
        // Step 6: East discards the 6d; South's options are the
        // kong, the pung, and the pass (no win — 6d×4 + the other
        // sets leave no pair).
        assert_eq!(in_turn(&engine), Seat::East);
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: six_d,
                })
                .expect("the discard is legal in turn"),
        );
        assert_eq!(
            engine.observe(Seat::South).my_claims,
            vec![ClaimOption::Kong, ClaimOption::Pung, ClaimOption::Pass]
        );
        events.extend(
            engine
                .apply(Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Open,
                    tile: six_d,
                })
                .expect("the open kong is eligible"),
        );
        // South holds the turn on the kong replacement: the tail
        // exposed the Bamboo flower (143) and settled on the
        // fixture's tail tile — 8 concealed tiles, the last tail
        // draw was a kong replacement (D2), and its provenance is
        // tracked (FR-K5).
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Tail
                }
            ),
            "the open kong replaced from the tail"
        );
        assert_eq!(state.last_draw, Some((Seat::South, TurnSource::Tail)));
        assert!(state.last_tail_draw_was_kong);
        assert!(
            !state.double_kong_pending,
            "an open kong never sets the double-kong fact (added kongs only)"
        );
        assert_eq!(state.players[1].hand.len(), 8);
        assert_eq!(state.players[1].hand.get(one_d), 1);
        (engine, events)
    }

    /// T4.2.1 part 2 (AC-1, FR-K1): the added kong on an in-turn
    /// head turn — the all-pass behavior. South pungs East's 1d,
    /// draws the 6s from the head (step 6), and declares the added
    /// kong of the 1d (step 7). The fourth tile leaves the hand and
    /// is pending in the rob phase; when the other three seats each
    /// pass, the exposed pung is upgraded to the face-up kong
    /// (`source: None` — the pung's discarder is dropped), and the
    /// tail replacement exposes the Bamboo flower (143) and settles
    /// on the White (142). The turn returns to South on a Tail turn,
    /// one kong-replacement draw deep (D2), and the double-kong
    /// fact is **not** set (the declaration was not on a
    /// kong-replacement turn).
    #[test]
    fn an_added_kong_pass_all_upgrades_the_pung_and_draws_the_replacement() {
        // South = 1d×3, 2m, 3m, 4m, 6d×3, 7s, 8s, 9s, 5m (the
        // double-kong line without the 141 swap — the open kong is
        // never declared: East discards its 5d, and South draws the
        // head). Tail 142 carries the White (the 142↔135 swap) so
        // the added-kong replacement is a single non-flower after
        // the Bamboo; tail 141 stays the Orchid (undrawn).
        const PASS_FIXTURE: [(usize, usize); 11] = [
            (0, 4),
            (1, 5),
            (2, 6),
            (7, 76),
            (23, 80),
            (36, 84),
            (37, 60),
            (38, 64),
            (39, 68),
            (49, 88),
            (142, 135),
        ];
        let wall = swapped_wall(&PASS_FIXTURE);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, mut events) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let five_m: TileKind = "5m".parse().expect("a tile name");
        let three_d: TileKind = "3d".parse().expect("a tile name");
        let eight_d: TileKind = "8d".parse().expect("a tile name");
        let five_d: TileKind = "5d".parse().expect("a tile name");
        let six_d: TileKind = "6d".parse().expect("a tile name");
        let six_s: TileKind = "6s".parse().expect("a tile name");

        // Steps 2–6: East discards the 1d (South pungs), the
        // unclaimable discards (5m, 3d, 8d), and East discards the
        // 5d — South draws the 6s from the head (position 56, the
        // first head tile the flow has not consumed).
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: one_d,
                })
                .expect("the discard is legal in turn"),
        );
        events.extend(
            engine
                .apply(Command::Pung { by: Seat::South })
                .expect("the pung is eligible"),
        );
        for (seat, tile) in [
            (Seat::South, five_m),
            (Seat::West, three_d),
            (Seat::North, eight_d),
            (Seat::East, five_d),
        ] {
            assert_eq!(in_turn(&engine), seat);
            events.extend(
                engine
                    .apply(Command::Discard { by: seat, tile })
                    .expect("a discard is legal in turn"),
            );
        }
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Head
                }
            ),
            "South holds the turn on its head draw"
        );
        assert_eq!(
            state.players[1].hand,
            hand_of(&[
                "1d", "2m", "3m", "4m", "6d", "6d", "6d", "6s", "7s", "8s", "9s"
            ])
        );

        // Step 7: the added kong declaration — the fourth 1d leaves
        // the hand (pending in the phase, not in any hand/river/
        // meld/wall), the pung is still a pung (the upgrade happens
        // on the resolution), and the head draw means the
        // double-kong fact is NOT set.
        events.extend(
            engine
                .apply(Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Added,
                    tile: one_d,
                })
                .expect("the added kong is legal in turn"),
        );
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::RobKongClaims {
                    tile,
                    konger: Seat::South,
                    added: true
                } if tile.kind() == one_d
            ),
            "the rob-kong phase is open for the added kong"
        );
        assert!(
            !state.double_kong_pending,
            "the declaration was on a head turn, not a kong replacement"
        );
        // The pending fourth tile: the invariants bookkeep it (one
        // short of the wall + hands + rivers total) and the pung
        // has not been upgraded yet.
        state.debug_assert_invariants();
        let south = &state.players[1];
        assert_eq!(south.hand.len(), 10);
        assert_eq!(south.hand.get(one_d), 0);
        assert_eq!(
            south.melds,
            vec![Meld {
                kind: MeldKind::Pung,
                tile: one_d,
                source: Some(Seat::East)
            }]
        );

        // The other three seats pass (bookkeeping — no events until
        // the last answer resolves).
        for seat in [Seat::West, Seat::North] {
            events.extend(
                engine
                    .apply(Command::Pass { by: seat })
                    .expect("a pass is legal in the rob-kong phase"),
            );
            assert!(
                matches!(engine.state().phase, Phase::RobKongClaims { .. }),
                "the phase stays open until every non-konger seat passes"
            );
        }
        // East's pass resolves the phase: the pung upgrades to the
        // face-up kong (source None), the tail exposes the Bamboo
        // flower (143) and settles on the White (142) — South holds
        // the turn on the Tail turn with 11 concealed tiles.
        events.extend(
            engine
                .apply(Command::Pass { by: Seat::East })
                .expect("the last pass resolves the phase"),
        );
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Tail
                }
            ),
            "the kong replacement returns the turn to South"
        );
        assert_eq!(state.last_draw, Some((Seat::South, TurnSource::Tail)));
        assert!(state.last_tail_draw_was_kong);
        let south = &state.players[1];
        assert_eq!(
            south.melds,
            vec![Meld {
                kind: MeldKind::Kong { concealed: false },
                tile: one_d,
                source: None
            }],
            "the exposed pung is upgraded to the face-up kong, source None"
        );
        assert_eq!(
            south.hand,
            hand_of(&[
                "2m", "3m", "4m", "6d", "6d", "6d", "6s", "7s", "8s", "9s", "White"
            ])
        );
        // Step 8: South discards a 6d (unclaimable — no other seat
        // holds a 6d or a 4/5/6, 5/6/7, or 6/7/8d window), and West
        // draws the 6s from the head (position 57).
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::South,
                    tile: six_d,
                })
                .expect("the discard is legal in turn"),
        );
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::West,
                    source: TurnSource::Head
                }
            ),
            "the 6d is unclaimable — the turn advances to West"
        );
        assert_eq!(state.players[2].hand.get(six_s), 1);

        // The complete event stream (one seq per step; the claim
        // answers and the rob passes carry the step of the
        // declaration they answer, the rob passes emit nothing
        // until the last one resolves).
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 1,
                    kind: EventKind::HandStarted {
                        dealer: Seat::East,
                        round_wind: Honor::East
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Discard {
                        by: Seat::East,
                        tile: one_d
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Pung {
                        by: Seat::South,
                        tile: one_d,
                        from: Seat::East
                    }
                },
                Event {
                    seq: 3,
                    kind: EventKind::Discard {
                        by: Seat::South,
                        tile: five_m
                    }
                },
                Event {
                    seq: 3,
                    kind: EventKind::Drew { by: Seat::West }
                },
                Event {
                    seq: 4,
                    kind: EventKind::Discard {
                        by: Seat::West,
                        tile: three_d
                    }
                },
                Event {
                    seq: 4,
                    kind: EventKind::Drew { by: Seat::North }
                },
                Event {
                    seq: 5,
                    kind: EventKind::Discard {
                        by: Seat::North,
                        tile: eight_d
                    }
                },
                Event {
                    seq: 5,
                    kind: EventKind::Drew { by: Seat::East }
                },
                Event {
                    seq: 6,
                    kind: EventKind::Discard {
                        by: Seat::East,
                        tile: five_d
                    }
                },
                Event {
                    seq: 6,
                    kind: EventKind::Drew { by: Seat::South }
                },
                Event {
                    seq: 7,
                    kind: EventKind::AddedKong {
                        by: Seat::South,
                        tile: one_d
                    }
                },
                Event {
                    seq: 7,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Bamboo
                    }
                },
                Event {
                    seq: 7,
                    kind: EventKind::Drew { by: Seat::South }
                },
                Event {
                    seq: 8,
                    kind: EventKind::Discard {
                        by: Seat::South,
                        tile: six_d
                    }
                },
                Event {
                    seq: 8,
                    kind: EventKind::Drew { by: Seat::West }
                },
            ]
        );
    }

    /// T4.2.1 part 2 (FR-K1): the added kong requires a fourth copy
    /// of the kind in the concealed hand — with an exposed pung but
    /// no copy in hand the declaration is `InvalidTile`, and the
    /// state is untouched (no seq increment, no phase change).
    #[test]
    fn an_added_kong_without_a_copy_in_hand_is_rejected() {
        // South holds exactly a pair of 1d (both leave with the
        // pung claim): East = 2d×2, 1d×2, 5d×4, 9d×4, 4s, 5s;
        // South = 1d×2, 2d×2, 6d×4, 1s×4, 4s.
        const PAIR_WALL: [(usize, usize); 2] = [(0, 4), (1, 5)];
        let wall = swapped_wall(&PAIR_WALL);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _events) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let six_d: TileKind = "6d".parse().expect("a tile name");
        let seven_d: TileKind = "7d".parse().expect("a tile name");
        let eight_d: TileKind = "8d".parse().expect("a tile name");
        let five_d: TileKind = "5d".parse().expect("a tile name");

        // Step 2: East discards the 1d; South's options are the
        // pung and the pass only (its pair of 1d is not a triplet —
        // no kong; no win).
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        assert_eq!(
            engine.observe(Seat::South).my_claims,
            vec![ClaimOption::Pung, ClaimOption::Pass]
        );
        engine
            .apply(Command::Pung { by: Seat::South })
            .expect("the pung is eligible");
        // Steps 3–6: the unclaimable discards (South 6d, West 7d,
        // North 8d, East 5d); South draws the 6s from the head
        // (position 56 — untouched in this wall).
        for (seat, tile) in [
            (Seat::South, six_d),
            (Seat::West, seven_d),
            (Seat::North, eight_d),
            (Seat::East, five_d),
        ] {
            assert_eq!(in_turn(&engine), seat);
            engine
                .apply(Command::Discard { by: seat, tile })
                .expect("a discard is legal in turn");
        }
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Head
                }
            ),
            "South holds the turn on its head draw"
        );
        // The exposed pung exists, but no 1d is left in the hand:
        // the declaration is `InvalidTile`...
        let before = state.players[1].hand;
        let before_seq = state.seq;
        assert_eq!(state.players[1].hand.get(one_d), 0);
        assert_eq!(
            engine
                .apply(Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Added,
                    tile: one_d,
                })
                .unwrap_err(),
            CommandError::InvalidTile {
                by: Seat::South,
                tile: one_d
            }
        );
        // ...and the state is untouched (the failed declaration
        // emits nothing and advances nothing).
        let state = engine.state();
        assert_eq!(state.seq, before_seq);
        assert_eq!(state.players[1].hand, before);
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Head
                }
            ),
            "the phase is unchanged after the rejection"
        );
    }

    /// T4.2.1 part 2 (FR-C8): the added kong is an in-turn
    /// declaration — `KongKind::Added` is rejected `WrongPhase` in
    /// the claims phase and on a claimed turn (like the concealed
    /// kong and the tsumo), and `InvalidTile` in turn when the hand
    /// lacks the fourth copy.
    #[test]
    fn an_added_kong_is_rejected_on_a_claimed_turn_and_in_the_claims_phase() {
        const PAIR_WALL: [(usize, usize); 2] = [(0, 4), (1, 5)];
        let wall = swapped_wall(&PAIR_WALL);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _events) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let six_d: TileKind = "6d".parse().expect("a tile name");

        // Step 2: East discards the 1d — the claims phase is open.
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("the discard is legal in turn");
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));
        // In the claims phase: `WrongPhase` (the added kong is not
        // a claim — only the open kong is).
        assert_eq!(
            engine
                .apply(Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Added,
                    tile: one_d,
                })
                .unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::South,
                command: Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Added,
                    tile: one_d,
                }
            }
        );
        // South pungs the 1d (both of its copies leave the hand) —
        // the claimed turn.
        engine
            .apply(Command::Pung { by: Seat::South })
            .expect("the pung is eligible");
        assert!(
            matches!(
                engine.state().phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Claim
                }
            ),
            "the claim hands South a claimed turn"
        );
        assert_eq!(engine.state().players[1].hand.get(one_d), 0);
        // On the claimed turn: `WrongPhase` (a claimed turn may
        // only discard — FR-C8, D5).
        assert_eq!(
            engine
                .apply(Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Added,
                    tile: one_d,
                })
                .unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::South,
                command: Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Added,
                    tile: one_d,
                }
            }
        );
        // Step 3: South discards the 6d (unclaimable) — the turn
        // advances to West, and South's hand still holds no 1d.
        engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: six_d,
            })
            .expect("the discard is legal on the claimed turn");
        assert!(
            matches!(
                engine.state().phase,
                Phase::InTurn {
                    seat: Seat::West,
                    source: TurnSource::Head
                }
            ),
            "the 6d is unclaimable — the turn advances to West"
        );
    }

    /// T4.2.1 part 2 (FR-K5, E2): the tsumo on a genuine double
    /// kong's replacement scores exactly KongOnKong + SelfPick = 9
    /// faan — the win-on-kong fan is excluded for the double kong,
    /// and the concealed-hand fan does not apply (two open kongs).
    /// The fourth 1d is the 6d kong's own replacement (142), so the
    /// fact is set by the tile's provenance, not the declaration
    /// turn.
    #[test]
    fn a_tsumo_on_the_double_kong_replacement_scores_kong_on_kong() {
        let (mut engine, mut events) =
            drive_to_open_kong_replacement(Ruleset::default(), &ADDED_KONG_FIXTURE);
        let one_d: TileKind = "1d".parse().expect("a tile name");
        // The provenance fact: South's last kong replacement was the
        // 1d (142) — it sits in hand, and it is the fourth copy.
        assert_eq!(
            engine.state().last_kong_replacement[Seat::South.index()],
            Some(one_d),
            "the open kong's replacement is the fourth 1d"
        );
        // Step 7: South declares the added kong of the 1d on the
        // kong-replacement turn — the genuine double kong (FR-K5):
        // the fact is set by the 4th tile's provenance, the fourth
        // tile leaves the hand, and the rob phase opens.
        events.extend(
            engine
                .apply(Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Added,
                    tile: one_d,
                })
                .expect("the added kong is legal in turn"),
        );
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::RobKongClaims {
                    tile,
                    konger: Seat::South,
                    added: true
                } if tile.kind() == one_d
            ),
            "the rob-kong phase is open for the added kong"
        );
        assert!(
            state.double_kong_pending,
            "the 4th tile is the kong's own replacement (FR-K5)"
        );
        assert_eq!(state.players[1].hand.len(), 7);
        assert_eq!(state.players[1].hand.get(one_d), 0);

        // The other three seats pass (no events until the last);
        // East's pass resolves the phase: no flower at 141 (the 6s
        // settles the replacement directly) — 8 concealed tiles:
        // 2m, 3m, 4m, 7s, 8s, 9s, 6s, 6s.
        for seat in [Seat::West, Seat::North, Seat::East] {
            events.extend(
                engine
                    .apply(Command::Pass { by: seat })
                    .expect("a pass is legal in the rob-kong phase"),
            );
        }
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Tail
                }
            ),
            "the double kong's replacement returns the turn to South"
        );
        assert!(
            state.double_kong_pending,
            "the fact is still pending on the replacement turn"
        );
        assert_eq!(
            state.players[1].hand,
            hand_of(&["2m", "3m", "4m", "6s", "6s", "7s", "8s", "9s"])
        );

        // Step 8: the tsumo (234m + 789s + 6s pair, behind the 1d
        // added kong and the 6d open kong) — KongOnKong + SelfPick
        // = 9 faan (the win-on-kong fan is excluded for the double
        // kong).
        events.extend(
            engine
                .apply(Command::Tsumo { by: Seat::South })
                .expect("the tsumo is legal"),
        );
        let Outcome::Win { winners, transfers } = terminal_win(&engine) else {
            panic!("the replacement is a win");
        };
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::South);
        assert_eq!(winners[0].total, 9);
        // 9 faan: the hand value is 2^9 = 512 points = 2048 quarter
        // units.
        assert_eq!(winners[0].points, Points::new(2048));
        let items = winners[0].items.clone();
        assert_eq!(items.len(), 2, "exactly KongOnKong and SelfPick: {items:?}");
        assert!(items.contains(&(FanName::KongOnKong, 8)));
        assert!(items.contains(&(FanName::SelfPick, 1)));
        assert!(
            !items
                .iter()
                .any(|(name, _)| matches!(name, FanName::WinOnKong)),
            "the win-on-kong fan is excluded for the double kong"
        );
        // The tsumo split at 9 faan: each loser pays half the hand
        // value (256 points = 1024 quarter units), the non-dealer
        // winner collects 768 points = 3072 quarter units.
        assert_eq!(
            *transfers,
            [
                Points::new(-1024),
                Points::new(3072),
                Points::new(-1024),
                Points::new(-1024)
            ]
        );
        // The complete event stream.
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 1,
                    kind: EventKind::HandStarted {
                        dealer: Seat::East,
                        round_wind: Honor::East
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Discard {
                        by: Seat::East,
                        tile: one_d
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Pung {
                        by: Seat::South,
                        tile: one_d,
                        from: Seat::East
                    }
                },
                Event {
                    seq: 3,
                    kind: EventKind::Discard {
                        by: Seat::South,
                        tile: five_m_of()
                    }
                },
                Event {
                    seq: 3,
                    kind: EventKind::Drew { by: Seat::West }
                },
                Event {
                    seq: 4,
                    kind: EventKind::Discard {
                        by: Seat::West,
                        tile: three_d_of()
                    }
                },
                Event {
                    seq: 4,
                    kind: EventKind::Drew { by: Seat::North }
                },
                Event {
                    seq: 5,
                    kind: EventKind::Discard {
                        by: Seat::North,
                        tile: eight_d_of()
                    }
                },
                Event {
                    seq: 5,
                    kind: EventKind::Drew { by: Seat::East }
                },
                Event {
                    seq: 6,
                    kind: EventKind::Discard {
                        by: Seat::East,
                        tile: six_d_of()
                    }
                },
                Event {
                    seq: 6,
                    kind: EventKind::Kong {
                        by: Seat::South,
                        tile: six_d_of(),
                        from: Seat::East
                    }
                },
                Event {
                    seq: 6,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Bamboo
                    }
                },
                Event {
                    seq: 6,
                    kind: EventKind::Drew { by: Seat::South }
                },
                Event {
                    seq: 7,
                    kind: EventKind::AddedKong {
                        by: Seat::South,
                        tile: one_d
                    }
                },
                Event {
                    seq: 7,
                    kind: EventKind::Drew { by: Seat::South }
                },
                Event {
                    seq: 8,
                    kind: EventKind::Terminal {
                        outcome: Outcome::Win {
                            winners: winners.clone(),
                            transfers: *transfers
                        }
                    }
                },
            ]
        );
    }

    /// T4.2.1 part 2 (FR-K5, the domain-review fix): the double-kong
    /// fact is the fourth tile's **provenance**, not the declaration
    /// turn — the fourth 1d is from the deal (the open-kong
    /// replacement is the 6s), so declaring the added kong on the
    /// kong-replacement turn scores the ordinary added kong (WinOnKong
    /// + SelfPick), never KongOnKong.
    #[test]
    fn an_added_kong_on_a_replacement_turn_with_a_dealt_fourth_tile_is_not_a_double_kong() {
        let rules = Ruleset {
            // the win below scores 2 faan
            min_fan: 2,
            ..Default::default()
        };
        let (mut engine, mut events) =
            drive_to_open_kong_replacement(rules, &ADDED_KONG_DEALT_FOURTH_FIXTURE);
        let six_s: TileKind = "6s".parse().expect("a tile name");
        // The provenance fact: South's last kong replacement was the
        // 6s (142) — the 1d in hand is the dealt copy, not it.
        assert_eq!(
            engine.state().last_kong_replacement[Seat::South.index()],
            Some(six_s),
            "the open kong's replacement is the 6s"
        );
        // Step 7: South declares the added kong of the 1d on the
        // kong-replacement turn — the old engine scored this as a
        // double kong; the fact must NOT be set (FR-K5 is the 4th
        // tile's provenance, not the declaration turn).
        events.extend(
            engine
                .apply(Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Added,
                    tile: one_d_of(),
                })
                .expect("the added kong is legal in turn"),
        );
        assert!(
            !engine.state().double_kong_pending,
            "the 4th 1d is the dealt copy — no double kong (FR-K5)"
        );
        // The other three seats pass; East's pass resolves the
        // phase (the 6s at 141 settles the replacement).
        for seat in [Seat::West, Seat::North, Seat::East] {
            events.extend(
                engine
                    .apply(Command::Pass { by: seat })
                    .expect("a pass is legal in the rob-kong phase"),
            );
        }
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Tail
                }
            ),
            "the added kong's replacement returns the turn to South"
        );
        assert_eq!(
            state.players[1].hand,
            hand_of(&["2m", "3m", "4m", "6s", "6s", "7s", "8s", "9s"])
        );
        // Step 8: the tsumo (234m + 789s + 6s pair) — the ordinary
        // added kong: WinOnKong + SelfPick = 2 faan (no KongOnKong,
        // no NoFlowers — South exposed the bamboo).
        events.extend(
            engine
                .apply(Command::Tsumo { by: Seat::South })
                .expect("the tsumo is legal"),
        );
        let Outcome::Win { winners, transfers } = terminal_win(&engine) else {
            panic!("the replacement is a win");
        };
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::South);
        assert_eq!(winners[0].total, 2);
        // 2 faan: the hand value is 2^2 = 4 points = 16 quarter
        // units.
        assert_eq!(winners[0].points, Points::new(16));
        let items = winners[0].items.clone();
        assert_eq!(items.len(), 2, "exactly WinOnKong and SelfPick: {items:?}");
        assert!(items.contains(&(FanName::WinOnKong, 1)));
        assert!(items.contains(&(FanName::SelfPick, 1)));
        assert!(
            !items
                .iter()
                .any(|(name, _)| matches!(name, FanName::KongOnKong)),
            "the double-kong fan is the 4th tile's provenance, not the declaration turn (FR-K5)"
        );
        // The tsumo split at 2 faan: each loser pays half the hand
        // value (2 points = 8 quarter units), the non-dealer winner
        // collects 6 points = 24 quarter units.
        assert_eq!(
            *transfers,
            [
                Points::new(-8),
                Points::new(24),
                Points::new(-8),
                Points::new(-8)
            ]
        );
        // The complete event stream (the declared-but-not-double
        // kong line).
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 1,
                    kind: EventKind::HandStarted {
                        dealer: Seat::East,
                        round_wind: Honor::East
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Discard {
                        by: Seat::East,
                        tile: one_d_of()
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Pung {
                        by: Seat::South,
                        tile: one_d_of(),
                        from: Seat::East
                    }
                },
                Event {
                    seq: 3,
                    kind: EventKind::Discard {
                        by: Seat::South,
                        tile: five_m_of()
                    }
                },
                Event {
                    seq: 3,
                    kind: EventKind::Drew { by: Seat::West }
                },
                Event {
                    seq: 4,
                    kind: EventKind::Discard {
                        by: Seat::West,
                        tile: three_d_of()
                    }
                },
                Event {
                    seq: 4,
                    kind: EventKind::Drew { by: Seat::North }
                },
                Event {
                    seq: 5,
                    kind: EventKind::Discard {
                        by: Seat::North,
                        tile: eight_d_of()
                    }
                },
                Event {
                    seq: 5,
                    kind: EventKind::Drew { by: Seat::East }
                },
                Event {
                    seq: 6,
                    kind: EventKind::Discard {
                        by: Seat::East,
                        tile: six_d_of()
                    }
                },
                Event {
                    seq: 6,
                    kind: EventKind::Kong {
                        by: Seat::South,
                        tile: six_d_of(),
                        from: Seat::East
                    }
                },
                Event {
                    seq: 6,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Bamboo
                    }
                },
                Event {
                    seq: 6,
                    kind: EventKind::Drew { by: Seat::South }
                },
                Event {
                    seq: 7,
                    kind: EventKind::AddedKong {
                        by: Seat::South,
                        tile: one_d_of()
                    }
                },
                Event {
                    seq: 7,
                    kind: EventKind::Drew { by: Seat::South }
                },
                Event {
                    seq: 8,
                    kind: EventKind::Terminal {
                        outcome: Outcome::Win {
                            winners: winners.clone(),
                            transfers: *transfers
                        }
                    }
                },
            ]
        );
    }

    /// T4.2.1 part 2 (FR-K5): the double kong is deferred — South
    /// keeps its replacement 1d, plays an entire round, and declares
    /// the added kong on a later **head** turn: the provenance
    /// outlives the declaration turn, so the tsumo on the added
    /// kong's replacement still scores KongOnKong.
    #[test]
    fn a_deferred_double_kong_declared_on_a_head_turn_scores_kong_on_kong() {
        let (mut engine, mut events) =
            drive_to_open_kong_replacement(Ruleset::default(), &DEFERRED_DOUBLE_KONG_FIXTURE);
        // The provenance fact: South's last kong replacement was the
        // 1d (142).
        assert_eq!(
            engine.state().last_kong_replacement[Seat::South.index()],
            Some(one_d_of()),
            "the open kong's replacement is the fourth 1d"
        );
        // Step 7: South keeps the 1d and discards the 4m (unclaimable
        // — no other seat holds a character tile); the provenance
        // survives the discard (the 4m is not the tracked kind).
        engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: four_m_of(),
            })
            .expect("the discard is legal in turn");
        assert_eq!(
            engine.state().last_kong_replacement[Seat::South.index()],
            Some(one_d_of()),
            "the provenance survives an unrelated discard"
        );
        // Steps 8–11: the round completes (W 3d, drawing the 6d at
        // 56; N 8d, the 6s at 57; E 5d, the 6s at 58) and South
        // draws the 9s at 59 — all unclaimable.
        let three_d: TileKind = "3d".parse().expect("a tile name");
        let eight_d: TileKind = "8d".parse().expect("a tile name");
        let five_d: TileKind = "5d".parse().expect("a tile name");
        for (seat, tile) in [
            (Seat::West, three_d),
            (Seat::North, eight_d),
            (Seat::East, five_d),
        ] {
            assert_eq!(in_turn(&engine), seat);
            events.extend(
                engine
                    .apply(Command::Discard { by: seat, tile })
                    .expect("a discard is legal in turn"),
            );
        }
        assert_eq!(in_turn(&engine), Seat::South);
        // Step 11: South declares the added kong of the 1d on its
        // HEAD turn — the deferred double kong (FR-K5): the fact is
        // set by the 4th tile's provenance, not the declaration turn.
        events.extend(
            engine
                .apply(Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Added,
                    tile: one_d_of(),
                })
                .expect("the added kong is legal in turn"),
        );
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::RobKongClaims {
                    tile,
                    konger: Seat::South,
                    added: true
                } if tile.kind() == one_d_of()
            ),
            "the rob-kong phase is open for the added kong"
        );
        assert!(
            state.double_kong_pending,
            "the 4th tile is the kong's own replacement, declared on a head turn (FR-K5)"
        );
        assert_eq!(
            state.players[1].hand,
            hand_of(&["2m", "3m", "6s", "7s", "8s", "9s", "9s"])
        );
        // The other three seats pass; East's pass resolves the phase
        // (the 4m at 141 settles the replacement) — 8 concealed
        // tiles: 2m, 3m, 4m, 6s, 7s, 8s, 9s, 9s.
        for seat in [Seat::West, Seat::North, Seat::East] {
            events.extend(
                engine
                    .apply(Command::Pass { by: seat })
                    .expect("a pass is legal in the rob-kong phase"),
            );
        }
        let state = engine.state();
        assert_eq!(
            state.players[1].hand,
            hand_of(&["2m", "3m", "4m", "6s", "7s", "8s", "9s", "9s"])
        );
        // Step 12: the tsumo (234m + 678s + 9s pair, behind the 1d
        // added kong and the 6d open kong) — KongOnKong + SelfPick =
        // 9 faan (no NoFlowers — South exposed the bamboo; the
        // win-on-kong fan is excluded for the double kong).
        events.extend(
            engine
                .apply(Command::Tsumo { by: Seat::South })
                .expect("the tsumo is legal"),
        );
        let Outcome::Win { winners, transfers } = terminal_win(&engine) else {
            panic!("the replacement is a win");
        };
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::South);
        assert_eq!(winners[0].total, 9);
        assert_eq!(winners[0].points, Points::new(2048));
        let items = winners[0].items.clone();
        assert_eq!(items.len(), 2, "exactly KongOnKong and SelfPick: {items:?}");
        assert!(items.contains(&(FanName::KongOnKong, 8)));
        assert!(items.contains(&(FanName::SelfPick, 1)));
        // The tsumo split at 9 faan: each loser pays half the hand
        // value (256 points = 1024 quarter units), the non-dealer
        // winner collects 768 points = 3072 quarter units.
        assert_eq!(
            *transfers,
            [
                Points::new(-1024),
                Points::new(3072),
                Points::new(-1024),
                Points::new(-1024)
            ]
        );
    }

    /// T4.2.1 part 2 (FR-K5): the provenance is cleared when the
    /// tracked kind leaves the hand — South discards its kong
    /// replacement 1d, so the fact is gone and the fourth copy no
    /// longer exists (the added kong is undeclarable).
    #[test]
    fn discarding_the_kong_replacement_clears_its_provenance() {
        let (mut engine, _events) =
            drive_to_open_kong_replacement(Ruleset::default(), &ADDED_KONG_FIXTURE);
        // The provenance is tracked: South's last kong replacement
        // was the 1d (142).
        assert_eq!(
            engine.state().last_kong_replacement[Seat::South.index()],
            Some(one_d_of()),
            "the open kong's replacement is the fourth 1d"
        );
        // Step 7: South discards the 1d itself (unclaimable — East
        // discarded its copy at step 2, so no other seat holds one)
        // — the provenance leaves the hand with the tile (FR-K5).
        engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: one_d_of(),
            })
            .expect("the discard is legal in turn");
        let state = engine.state();
        assert_eq!(
            state.last_kong_replacement[Seat::South.index()],
            None,
            "the provenance leaves the hand with the tile"
        );
        assert!(!state.double_kong_pending);
        assert_eq!(
            state.players[1].hand.get(one_d_of()),
            0,
            "the fourth 1d is on the river, not in hand"
        );
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::West,
                    source: TurnSource::Head
                }
            ),
            "the 1d is unclaimable — the turn advances to West, which
             drew the 5d parked at 56"
        );
        assert_eq!(state.players[2].hand.get(five_d_of()), 1);
    }

    /// T4.2.1 part 2 (FR-K5): the double-kong fact expires on the
    /// konger's next discard — a tsumo on a later turn (or a ron by
    /// another seat, part 3) does not score the double kong.
    #[test]
    fn the_double_kong_expires_on_the_kongers_discard() {
        let (mut engine, _events) =
            drive_to_open_kong_replacement(Ruleset::default(), &ADDED_KONG_FIXTURE);
        let two_m: TileKind = "2m".parse().expect("a tile name");

        // Step 7: the genuine double kong (the 4th 1d is the
        // replacement) — the fact is set…
        engine
            .apply(Command::Kong {
                by: Seat::South,
                kind: KongKind::Added,
                tile: one_d_of(),
            })
            .expect("the added kong is legal in turn");
        assert!(engine.state().double_kong_pending);
        // …and the other three seats pass; East's pass resolves the
        // phase (the 6s at 141 settles the replacement).
        for seat in [Seat::West, Seat::North, Seat::East] {
            engine
                .apply(Command::Pass { by: seat })
                .expect("a pass is legal in the rob-kong phase");
        }
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Tail
                }
            ),
            "the double kong's replacement returns the turn to South"
        );
        assert!(state.double_kong_pending);
        // Step 8: South discards the 2m (unclaimable — no other
        // seat holds a character tile) — the fact expires: the next
        // non-kong transition clears it (FR-K5). West draws the 6d
        // parked at the live wall (56).
        engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: two_m,
            })
            .expect("the discard is legal in turn");
        let state = engine.state();
        assert!(
            !state.double_kong_pending,
            "the double-kong fact expires on the konger's discard"
        );
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::West,
                    source: TurnSource::Head
                }
            ),
            "the 2m is unclaimable — the turn advances to West"
        );
        assert_eq!(state.players[2].hand.get(five_d_of()), 1);
    }

    /// T4.2.1 part 2 (D1): an added-kong replacement that exhausts
    /// the tail ends the hand in an explicit draw — never a panic
    /// or an `.expect`.
    ///
    /// Parity design (dead wall 8 — the head stream runs to
    /// position 135; the tail stays canonical, all eight tail tiles
    /// flowers at 143–136): North is the konger. North pungs
    /// East's 1d on step 2 (keeping one 1d in the hand for the
    /// added kong) and pungs West's 8d (West's fourth discard,
    /// step 18) — the two claim turns shift the head-draw rotation
    /// so that North draws the last live tile (position 135) on
    /// step 86. North declares the added kong (step 87); its
    /// replacement walks the whole untouched tail (143, 142, …,
    /// 136 — all flowers), finds the streams crossed (tail 135 <
    /// head 136), and the hand ends in a draw.
    #[test]
    fn an_added_kong_replacement_that_exhausts_the_tail_ends_in_a_draw() {
        // The deal (dead wall 8):
        // - North = 1d×3, 8d×2, 3d×4, 7d×3, 6d: pungs the 1d (one
        //   copy stays), pungs West's 8d, and never discards either
        //   kind.
        // - West  = 2d×3, 8d, 9d×4, 1s×4, 5s: its own discards run
        //   2d, 2d, 2d, then the 8d (the pung target) on its fourth
        //   discard (step 18).
        // - East  = 4d×3, 1d, 5d×4, 6d×3, 7d, 4s, 6s: discards the
        //   1d on step 2 (the drive never asks East for it again).
        // - South = 3s×4, 2d, 4d, 8d, 4s×2, 5s×3, 6s: its own 8d
        //   (step 13) also passes through the drive — North's 8d
        //   pung is reserved for West's discard (parity).
        // The head stream (53–135) holds no 1d and no flowers.
        let mut wall = TileId::all();
        const D1_WALL: [(usize, u16); 52] = [
            (0, 12),
            (1, 13),
            (2, 14),
            (4, 44),
            (5, 45),
            (6, 46),
            (7, 47),
            (8, 30),
            (9, 4),
            (10, 5),
            (11, 6),
            (12, 0),
            (13, 1),
            (14, 2),
            (15, 28),
            (20, 7),
            (21, 15),
            (22, 31),
            (23, 49),
            (24, 32),
            (25, 33),
            (26, 34),
            (27, 35),
            (28, 29),
            (29, 24),
            (30, 25),
            (31, 26),
            (32, 20),
            (33, 21),
            (34, 22),
            (35, 27),
            (36, 50),
            (37, 53),
            (38, 54),
            (39, 55),
            (40, 36),
            (41, 37),
            (42, 38),
            (43, 39),
            (44, 8),
            (45, 9),
            (46, 10),
            (47, 11),
            (49, 56),
            (50, 52),
            (51, 23),
            (52, 57),
            (53, 40),
            (54, 41),
            (55, 42),
            (56, 43),
            (57, 51),
        ];
        for (pos, id) in D1_WALL {
            wall[pos] = TileId(id);
        }
        let rules = Ruleset {
            dead_wall: 8, // the head stream runs to position 136
            ..Default::default()
        };
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = wall;
        let (mut engine, mut events) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let eight_d: TileKind = "8d".parse().expect("a tile name");

        // Step 2: East discards the 1d; North's options are the
        // kong, the pung, and the pass (no win — its 1d×4 plus
        // 3d×4 / 7d×3 / 8d×2 leaves no pair and no fourth set).
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: one_d,
                })
                .expect("the discard is legal in turn"),
        );
        assert_eq!(
            engine.observe(Seat::North).my_claims,
            vec![ClaimOption::Kong, ClaimOption::Pung, ClaimOption::Pass]
        );
        events.extend(
            engine
                .apply(Command::Pung { by: Seat::North })
                .expect("the pung is eligible"),
        );

        // The long drive: every seat discards its first kind other
        // than the 1d (North never discards its reserved copy;
        // West's own discards run 2d, 2d, 2d, 8d), and every claim
        // passes through ("nobody claims" — the passes are
        // bookkeeping and keep the turn order) except North's pung
        // of West's 8d and North's added kong when the head runs to
        // the last live tile (position 135, step 86).
        let mut eight_d_punged = false;
        loop {
            match engine.state().phase {
                Phase::Terminal(_) => break,
                _ => {
                    let seat = in_turn(&engine);
                    if seat == Seat::North && engine.state().wall.live_remaining() == 0 {
                        events.extend(
                            engine
                                .apply(Command::Kong {
                                    by: Seat::North,
                                    kind: KongKind::Added,
                                    tile: one_d,
                                })
                                .expect("the added kong is legal in turn"),
                        );
                        break;
                    }
                    let tile = first_kind_other_than(&engine, seat, one_d);
                    events.extend(
                        engine
                            .apply(Command::Discard { by: seat, tile })
                            .expect("a discard is legal in turn"),
                    );
                    // North pungs West's 8d (its 8d×2 plus the
                    // discard); South's own 8d (step 13) passes
                    // through — the pung is reserved for West's
                    // discard (the parity of North's added-kong
                    // turn).
                    if matches!(engine.state().phase, Phase::ClaimsOpen { .. })
                        && seat == Seat::West
                        && tile == eight_d
                        && !eight_d_punged
                    {
                        assert_eq!(
                            engine.observe(Seat::North).my_claims,
                            vec![
                                ClaimOption::Pung,
                                ClaimOption::Chow {
                                    run: [
                                        "6d".parse().expect("a tile name"),
                                        "7d".parse().expect("a tile name"),
                                        eight_d
                                    ]
                                },
                                ClaimOption::Pass
                            ]
                        );
                        events.extend(
                            engine
                                .apply(Command::Pung { by: Seat::North })
                                .expect("the pung is eligible"),
                        );
                        eight_d_punged = true;
                    }
                    pass_through_claims(&mut engine, &mut events);
                }
            }
        }
        assert!(
            eight_d_punged,
            "the parity depends on North's 8d pung (West, step 18)"
        );
        // The rob phase is open: the other three seats pass
        // (bookkeeping — no events until the last one resolves).
        for seat in [Seat::West, Seat::South, Seat::East] {
            events.extend(
                engine
                    .apply(Command::Pass { by: seat })
                    .expect("a pass is legal in the rob-kong phase"),
            );
        }
        let state = engine.state();
        assert!(
            matches!(state.phase, Phase::Terminal(Outcome::Draw)),
            "the exhausted tail ends the hand in a draw"
        );
        // The kong formed (the 1d pung upgraded to the face-up kong,
        // the 8d pung intact) but no replacement tile was added —
        // North holds its seven remaining concealed tiles (the
        // seven honors) and all eight exposed flowers.
        let north = &state.players[3];
        assert_eq!(
            north.melds,
            vec![
                Meld {
                    kind: MeldKind::Kong { concealed: false },
                    tile: one_d,
                    source: None
                },
                Meld {
                    kind: MeldKind::Pung,
                    tile: eight_d,
                    source: Some(Seat::West)
                }
            ]
        );
        assert_eq!(
            north.hand,
            hand_of(&["Red", "Green", "White", "E", "S", "W", "N"])
        );
        assert_eq!(
            north.flowers,
            vec![
                Flower::Bamboo,
                Flower::Chrysanthemum,
                Flower::Orchid,
                Flower::Plum,
                Flower::Winter,
                Flower::Autumn,
                Flower::Summer,
                Flower::Spring
            ]
        );

        // The resolution carries the declaration's step (seq 87):
        // the AddedKong, the eight exposed tail flowers, and the
        // explicit terminal draw. Each step is one discard plus the
        // next seat's draw (claim steps: the discard plus the
        // claim), so the stream is 181 events: the deal (1), the
        // 85 steps 2–86 (170), and the ten-event resolution (10).
        assert_eq!(events.len(), 181, "one draw and one discard per step");
        assert_eq!(
            events[events.len() - 10..],
            vec![
                Event {
                    seq: 87,
                    kind: EventKind::AddedKong {
                        by: Seat::North,
                        tile: one_d
                    }
                },
                Event {
                    seq: 87,
                    kind: EventKind::FlowerExposed {
                        by: Seat::North,
                        flower: Flower::Bamboo
                    }
                },
                Event {
                    seq: 87,
                    kind: EventKind::FlowerExposed {
                        by: Seat::North,
                        flower: Flower::Chrysanthemum
                    }
                },
                Event {
                    seq: 87,
                    kind: EventKind::FlowerExposed {
                        by: Seat::North,
                        flower: Flower::Orchid
                    }
                },
                Event {
                    seq: 87,
                    kind: EventKind::FlowerExposed {
                        by: Seat::North,
                        flower: Flower::Plum
                    }
                },
                Event {
                    seq: 87,
                    kind: EventKind::FlowerExposed {
                        by: Seat::North,
                        flower: Flower::Winter
                    }
                },
                Event {
                    seq: 87,
                    kind: EventKind::FlowerExposed {
                        by: Seat::North,
                        flower: Flower::Autumn
                    }
                },
                Event {
                    seq: 87,
                    kind: EventKind::FlowerExposed {
                        by: Seat::North,
                        flower: Flower::Summer
                    }
                },
                Event {
                    seq: 87,
                    kind: EventKind::FlowerExposed {
                        by: Seat::North,
                        flower: Flower::Spring
                    }
                },
                Event {
                    seq: 87,
                    kind: EventKind::Terminal {
                        outcome: Outcome::Draw
                    }
                },
            ]
        );
    }

    /// T4.2.1 part 2 (FR-R1, FR-K3): the added kong opens the rob
    /// phase unconditionally — the `orphans_may_rob_concealed_kong`
    /// flag gates only the concealed kong (part 1). With the flag
    /// off, the added kong's declaration still enters
    /// `RobKongClaims` with the pass-only answer set for the other
    /// three seats (the rob `Win` lands in part 3).
    #[test]
    fn the_rob_flag_does_not_gate_the_added_kong_phase() {
        let rules = Ruleset {
            orphans_may_rob_concealed_kong: false,
            ..Default::default()
        };
        let (mut engine, _events) = drive_to_open_kong_replacement(rules, &ADDED_KONG_FIXTURE);
        let one_d: TileKind = "1d".parse().expect("a tile name");
        // South declares the added kong of the 1d (the genuine
        // double kong — the 4th 1d is the open kong's replacement).
        engine
            .apply(Command::Kong {
                by: Seat::South,
                kind: KongKind::Added,
                tile: one_d,
            })
            .expect("the added kong is legal in turn");
        let state = engine.state();
        // The phase is open for the added kong (the flag is off —
        // it gates only the concealed kong).
        assert!(
            matches!(
                state.phase,
                Phase::RobKongClaims {
                    tile,
                    konger: Seat::South,
                    added: true
                } if tile.kind() == one_d
            ),
            "the added kong opens the rob phase even with the flag off"
        );
        let rob = state
            .rob_kong
            .as_ref()
            .expect("the rob-kong phase carries its record");
        assert!(!rob.answered.iter().any(|&a| a));
        assert!(!rob.eligible.iter().any(|&e| e));
        // West's observation: the only available answer is the pass
        // (the rob `Win` lands in part 3).
        assert_eq!(
            engine.observe(Seat::West).my_claims,
            vec![ClaimOption::Pass]
        );
        // The passes resolve the phase: the replacement settles on
        // the 6s (141 — the fixture parks it there, no flower) —
        // South holds the turn on a Tail turn (the phase behavior,
        // not the outcome, is under test).
        for seat in [Seat::West, Seat::North, Seat::East] {
            engine
                .apply(Command::Pass { by: seat })
                .expect("a pass is legal in the rob-kong phase");
        }
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Tail
                }
            ),
            "the resolution runs the replacement and returns the turn"
        );
        let six_s: TileKind = "6s".parse().expect("a tile name");
        assert_eq!(
            state.players[1].hand.get(six_s),
            2,
            "the open-kong replacement (142) and the added-kong replacement (141) are both 6s"
        );
    }

    /// T4.2.1 part 2 (E2): the tsumo on an **open** kong's
    /// replacement scores SelfPick + WinOnKong + one dragon = 3
    /// faan — the open kong sets the kong-replacement fact (D2) but
    /// never the double-kong fact (added kongs only).
    #[test]
    fn a_tsumo_on_the_open_kong_replacement_scores_win_on_kong_with_one_dragon() {
        // South = 1d×3, Red×3, 2m, 3m, 4m, 7s, 8s, 9s, 6s; East =
        // 2d×3, 1d, 5d×4, 9d×4, 4s, 5s. East discards the 1d
        // (step 2); South kongs it (replacement: the Bamboo flower
        // (143), then the 6s (142)) and tsumos on the replacement
        // (Red×3 + 234m + 789s + 6s pair, step 3).
        const WIN_ON_KONG_FIXTURE: [(usize, usize); 14] = [
            (0, 4),
            (1, 5),
            (2, 6),
            (7, 124),
            (20, 125),
            (21, 126),
            (22, 76),
            (23, 80),
            (36, 84),
            (37, 60),
            (38, 64),
            (39, 68),
            (49, 56),
            (142, 57),
        ];
        let wall = swapped_wall(&WIN_ON_KONG_FIXTURE);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, mut events) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");

        // Step 2: East discards the 1d; South's options are the
        // kong, the pung, and the pass.
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: one_d,
                })
                .expect("the discard is legal in turn"),
        );
        assert_eq!(
            engine.observe(Seat::South).my_claims,
            vec![ClaimOption::Kong, ClaimOption::Pung, ClaimOption::Pass]
        );
        events.extend(
            engine
                .apply(Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Open,
                    tile: one_d,
                })
                .expect("the open kong is eligible"),
        );
        let state = engine.state();
        assert!(
            matches!(
                state.phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Tail
                }
            ),
            "the open kong replaced from the tail"
        );
        assert_eq!(state.last_draw, Some((Seat::South, TurnSource::Tail)));
        assert!(state.last_tail_draw_was_kong);
        assert!(
            !state.double_kong_pending,
            "the open kong never sets the double-kong fact"
        );
        assert_eq!(
            state.players[1].hand,
            hand_of(&[
                "2m", "3m", "4m", "6s", "6s", "7s", "8s", "9s", "Red", "Red", "Red"
            ])
        );

        // Step 3: the tsumo (Red×3 + 234m + 789s + 6s pair) —
        // SelfPick + WinOnKong + RedDragon = 3 faan.
        events.extend(
            engine
                .apply(Command::Tsumo { by: Seat::South })
                .expect("the tsumo is legal"),
        );
        let Outcome::Win { winners, transfers } = terminal_win(&engine) else {
            panic!("the replacement is a win");
        };
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::South);
        assert_eq!(winners[0].total, 3);
        // 3 faan: the hand value is 2^3 = 8 points = 32 quarter
        // units.
        assert_eq!(winners[0].points, Points::new(32));
        let items = winners[0].items.clone();
        assert_eq!(
            items.len(),
            3,
            "exactly SelfPick, WinOnKong, and RedDragon: {items:?}"
        );
        assert!(items.contains(&(FanName::SelfPick, 1)));
        assert!(items.contains(&(FanName::WinOnKong, 1)));
        assert!(items.contains(&(FanName::RedDragon, 1)));
        assert!(
            !items
                .iter()
                .any(|(name, _)| matches!(name, FanName::KongOnKong)),
            "the open kong is not a double kong"
        );
        // The tsumo split at 3 faan: each loser pays half the hand
        // value (4 points = 16 quarter units), the non-dealer
        // winner collects 12 points = 48 quarter units.
        assert_eq!(
            *transfers,
            [
                Points::new(-16),
                Points::new(48),
                Points::new(-16),
                Points::new(-16)
            ]
        );

        // The complete event stream.
        assert_eq!(
            events,
            vec![
                Event {
                    seq: 1,
                    kind: EventKind::HandStarted {
                        dealer: Seat::East,
                        round_wind: Honor::East
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Discard {
                        by: Seat::East,
                        tile: one_d
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Kong {
                        by: Seat::South,
                        tile: one_d,
                        from: Seat::East
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::FlowerExposed {
                        by: Seat::South,
                        flower: Flower::Bamboo
                    }
                },
                Event {
                    seq: 2,
                    kind: EventKind::Drew { by: Seat::South }
                },
                Event {
                    seq: 3,
                    kind: EventKind::Terminal {
                        outcome: Outcome::Win {
                            winners: winners.clone(),
                            transfers: *transfers
                        }
                    }
                },
            ]
        );
    }

    // ----------------------------------------------------------------
    // T4.2.1 part 3a: robbing the added kong (FR-K3, D7, D8) —
    // eligibility, immediate resolution, and payout.
    //
    // The rob fixtures share one line (East dealer, `labeled_setup`):
    // East discards the kong kind (step 2); South pungs it (South
    // holds three); South discards 1s (3); West 5s (4); North and
    // East discard their unclaimable kinds (5, 6 — the head draws
    // are 53, 54, 55 = 5s, 5s, 5s); South draws the head (56) and
    // declares the added kong (7). Every discard is checked
    // unclaimable (or ron-eligible where noted) against all three
    // other hands — the model in the task notes pins the walls.
    //
    // Fixture A — the basic rob (West robs 5d). South = 5d×3, 2m,
    // 3m, 4m, 8m, 9m, 1s, 2s, Green×2, 6s; East = 5d, 3d, 4d, 8d,
    // 9d, 1s, 2s, 6m, 7m, 8m, Green×2, North×2; West = 4d, 6d,
    // East×3, Red×3, 2m, 3m, 4m, South×2; North = 3d×2, 4d, 6d×2,
    // 1s, 2s, 6s, 8m, 9m×2, South×2.
    //   - At step 2 West is ron-eligible on the 5d (PrevailingWind +
    //     RedDragon + ConcealedHand = 3) and passes it — the rob
    //     then proves the boat rule does not apply to a kong.
    //   - West's rob scores 4 faan (the same three + RobTheKong).
    const ROB_KONG_FIXTURE_A: [(usize, usize); 82] = [
        (0, 16),
        (1, 8),
        (2, 12),
        (3, 28),
        (4, 17),
        (5, 18),
        (6, 19),
        (7, 76),
        (8, 13),
        (9, 20),
        (10, 108),
        (11, 109),
        (12, 20),
        (13, 108),
        (15, 21),
        (16, 32),
        (17, 36),
        (18, 40),
        (19, 92),
        (20, 80),
        (21, 84),
        (22, 101),
        (23, 104),
        (24, 110),
        (25, 124),
        (26, 125),
        (27, 126),
        (28, 101),
        (29, 38),
        (30, 42),
        (31, 57),
        (32, 96),
        (33, 100),
        (34, 128),
        (35, 129),
        (36, 37),
        (37, 41),
        (38, 130),
        (39, 131),
        (40, 77),
        (41, 81),
        (42, 85),
        (43, 112),
        (44, 102),
        (45, 105),
        (46, 106),
        (47, 114),
        (48, 120),
        (49, 56),
        (50, 113),
        (51, 115),
        (52, 121),
        (56, 96),
        (57, 108),
        (76, 80),
        (77, 101),
        (80, 81),
        (81, 101),
        (84, 92),
        (85, 101),
        (92, 109),
        (96, 109),
        (100, 104),
        (101, 110),
        (102, 124),
        (104, 125),
        (105, 126),
        (106, 130),
        (108, 110),
        (109, 110),
        (110, 125),
        (112, 128),
        (113, 129),
        (114, 131),
        (115, 128),
        (120, 124),
        (121, 126),
        (124, 130),
        (125, 131),
        (126, 130),
        (128, 131),
        (130, 131),
    ];

    // Fixture C — the double rob (East and West both rob 5d). East =
    // 5d, 4d, 6d, 2m, 3m, 4m, 7s, 8s, 9s, East×3, South×2; West =
    // 4d, 6d, 2m, 3m, 4m, 7s, 8s, 9s, Red×3, North×2; South and
    // North as in fixture A.
    //   - At step 2 West's 5d win is a shape win below the minimum
    //     (2 faan) — ron-ineligible, so South's pung is the only
    //     claim.
    //   - On the added kong both East (PrevailingWind + ConcealedHand
    //     + RobTheKong) and West (RedDragon + ConcealedHand +
    //     RobTheKong) are eligible — 3 faan each.
    const ROB_KONG_FIXTURE_C: [(usize, usize); 82] = [
        (0, 16),
        (1, 12),
        (2, 20),
        (3, 76),
        (4, 17),
        (5, 18),
        (6, 19),
        (7, 78),
        (8, 13),
        (9, 21),
        (10, 77),
        (11, 81),
        (12, 13),
        (13, 21),
        (15, 22),
        (16, 80),
        (17, 84),
        (18, 60),
        (19, 64),
        (20, 82),
        (21, 86),
        (22, 100),
        (23, 104),
        (24, 85),
        (25, 61),
        (26, 65),
        (27, 69),
        (28, 104),
        (29, 37),
        (30, 41),
        (31, 57),
        (32, 68),
        (33, 108),
        (34, 109),
        (35, 110),
        (37, 40),
        (38, 128),
        (39, 129),
        (40, 124),
        (41, 125),
        (42, 126),
        (43, 120),
        (44, 101),
        (45, 105),
        (46, 106),
        (47, 114),
        (48, 112),
        (49, 56),
        (50, 121),
        (51, 115),
        (52, 113),
        (56, 80),
        (57, 86),
        (60, 82),
        (61, 76),
        (64, 84),
        (65, 82),
        (68, 84),
        (69, 78),
        (76, 77),
        (77, 81),
        (78, 100),
        (80, 85),
        (84, 100),
        (85, 104),
        (86, 124),
        (100, 125),
        (101, 124),
        (104, 125),
        (105, 108),
        (106, 109),
        (108, 110),
        (109, 128),
        (110, 129),
        (112, 126),
        (113, 120),
        (114, 124),
        (115, 129),
        (120, 128),
        (121, 124),
        (124, 126),
        (128, 129),
    ];

    // Fixture B — the thirteen-orphans rob (West robs 1d). East =
    // 1d, 8d×3, 7d×2, 6m×2, 5m×2, 4s×2, 3s, 2s; South = 1d×3, 2m,
    // 3m, 4m, 8m×2, 9m×2, 1s×2, 6s; West = 9d×2, 1s, 9s, 1m, 9m,
    // East, South, West, North, Red, Green, White (the 13 orphans
    // minus the 1d); North = 2d×2, 3d×2, 4d×2, 5d×2, 6d×2, 7d, 1s,
    // 9s.
    //   - At step 2 West is ron-eligible on the 1d (the 13-orphans
    //     limit, 13 + ConcealedHand) and passes it.
    //   - The rob scores the limit formula: ThirteenOrphans (13) +
    //     ConcealedHand + RobTheKong, raw 15, capped at 13.
    const ROB_KONG_FIXTURE_B: [(usize, usize); 70] = [
        (1, 28),
        (2, 29),
        (3, 30),
        (4, 28),
        (5, 29),
        (6, 30),
        (7, 76),
        (8, 32),
        (9, 38),
        (10, 68),
        (11, 72),
        (12, 28),
        (13, 29),
        (14, 32),
        (15, 38),
        (16, 24),
        (17, 25),
        (18, 92),
        (19, 93),
        (20, 80),
        (21, 84),
        (22, 100),
        (23, 101),
        (24, 106),
        (25, 108),
        (26, 112),
        (27, 116),
        (30, 106),
        (31, 108),
        (32, 88),
        (33, 89),
        (34, 48),
        (35, 49),
        (36, 104),
        (37, 105),
        (38, 104),
        (39, 105),
        (40, 120),
        (41, 124),
        (42, 128),
        (43, 132),
        (44, 80),
        (45, 84),
        (46, 112),
        (47, 105),
        (48, 80),
        (49, 56),
        (50, 89),
        (51, 69),
        (52, 120),
        (56, 106),
        (68, 76),
        (69, 76),
        (76, 88),
        (80, 104),
        (84, 92),
        (88, 93),
        (89, 100),
        (92, 101),
        (93, 116),
        (100, 108),
        (101, 104),
        (104, 106),
        (105, 124),
        (106, 128),
        (108, 132),
        (112, 128),
        (116, 128),
        (120, 124),
        (124, 132),
    ];

    /// Drives the rob-kong line (the three fixtures above) to the
    /// `RobKongClaims` phase: East discards `first_discard` (step
    /// 2); South pungs it, and — when `west_boat_pass` — West (the
    /// ron-eligible seat in fixtures A and B) passes the same
    /// discard (the boat-rule setup, FR-P5: the kind joins West's
    /// `passed_wins`); South discards 1s (3); West 5s (4); North
    /// `north_discard` (5); East `east_second_discard` (6); South
    /// draws the head (56) and declares the added kong of
    /// `kong_tile` (7). Returns the engine (in `RobKongClaims`)
    /// and every event so far.
    fn drive_to_rob_claims(
        rules: Ruleset,
        fixture: &[(usize, usize)],
        first_discard: TileKind,
        west_boat_pass: bool,
        north_discard: TileKind,
        east_second_discard: TileKind,
        kong_tile: TileKind,
    ) -> (Engine, Vec<Event>) {
        let wall = swapped_wall(fixture);
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = wall;
        let (mut engine, mut events) = Engine::begin_hand(setup).expect("a valid setup");

        // Step 2: East discards; South pungs (its three plus the
        // discard). West answers when it is ron-eligible — the
        // phase waits for every eligible seat.
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: first_discard,
                })
                .expect("the discard is legal in turn"),
        );
        events.extend(
            engine
                .apply(Command::Pung { by: Seat::South })
                .expect("the pung is eligible"),
        );
        if west_boat_pass {
            assert_eq!(
                engine.observe(Seat::West).my_claims,
                vec![ClaimOption::Win, ClaimOption::Pass],
                "West is ron-eligible on the kong kind (the boat setup)"
            );
            events.extend(
                engine
                    .apply(Command::Pass { by: Seat::West })
                    .expect("the pass is legal in the claims phase"),
            );
        }
        assert!(
            matches!(
                engine.state().phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Claim
                }
            ),
            "the pung hands South the claim turn"
        );
        // Steps 3–6: the unclaimable discards (the head draws: W 53,
        // N 54, E 55 — all 5s).
        for (seat, tile) in [
            (Seat::South, "1s".parse().expect("a tile name")),
            (Seat::West, "5s".parse().expect("a tile name")),
            (Seat::North, north_discard),
            (Seat::East, east_second_discard),
        ] {
            assert_eq!(in_turn(&engine), seat);
            events.extend(
                engine
                    .apply(Command::Discard { by: seat, tile })
                    .expect("a discard is legal in turn"),
            );
        }
        // Step 7: South (in turn on the head draw at 56) declares
        // the added kong.
        events.extend(
            engine
                .apply(Command::Kong {
                    by: Seat::South,
                    kind: KongKind::Added,
                    tile: kong_tile,
                })
                .expect("the added kong is legal in turn"),
        );
        (engine, events)
    }

    /// T4.2.1 part 3a (FR-K3, D7): the basic rob — West's 13-tile
    /// hand plus the added 5d is a winning shape at the minimum faan,
    /// so the phase is eligible for West (and no one else); West's
    /// `Win` resolves the hand immediately on the declaration's
    /// step, scored as a ron of the kong tile (the `RobTheKong` fan
    /// on top of West's four ron fans), paid by the konger (South)
    /// per the ron payer rule, zero-sum. The robbed tile lands in
    /// the winner's terminal hand (the reveal includes it), the
    /// konger's pung survives untouched, and the boat rule — West
    /// passed a 3-fan ron of the same kind at step 2 — does not
    /// block the rob.
    #[test]
    fn a_rob_win_wins_on_the_added_kong_and_is_paid_by_the_konger() {
        let (mut engine, _events) = drive_to_rob_claims(
            Ruleset::default(),
            &ROB_KONG_FIXTURE_A,
            "5d".parse().expect("a tile name"),
            true,
            "3d".parse().expect("a tile name"),
            "8d".parse().expect("a tile name"),
            "5d".parse().expect("a tile name"),
        );
        let five_d: TileKind = "5d".parse().expect("a tile name");
        let state = engine.state();
        // The phase: South's added kong of the 5d (the canonical
        // base ID), with the rob-win eligibility computed — West
        // only (East and North are shape wins away; South is the
        // konger).
        assert!(
            matches!(
                state.phase,
                Phase::RobKongClaims {
                    tile,
                    konger: Seat::South,
                    added: true
                } if tile.kind() == five_d
            ),
            "the added kong opens the rob phase"
        );
        let rob = state
            .rob_kong
            .as_ref()
            .expect("the rob-kong phase carries its record");
        assert!(!rob.answered.iter().any(|&a| a));
        assert_eq!(
            rob.eligible,
            [false, false, true, false],
            "only West may rob (seat order E, S, W, N)"
        );
        // The boat setup: West passed a winning 5d discard at
        // step 2 (FR-P5) — it was recorded in `passed_wins`, then
        // cleared by the lap increment at step 6 (the turn returned
        // to East before the kong at step 7). The rob must ignore
        // the boat record either way (T4.1.1 assumption: a robbed
        // kong is not a discard claim), so pin the kind back in and
        // require the rob to proceed regardless.
        engine.state.passed_wins[Seat::West.index()].insert(five_d);
        // The observations: West sees the win first (the FR-P2
        // priority order); East and North the pass alone; the
        // konger nothing.
        assert_eq!(
            engine.observe(Seat::West).my_claims,
            vec![ClaimOption::Win, ClaimOption::Pass]
        );
        assert_eq!(
            engine.observe(Seat::East).my_claims,
            vec![ClaimOption::Pass]
        );
        assert_eq!(
            engine.observe(Seat::North).my_claims,
            vec![ClaimOption::Pass]
        );
        assert!(engine.observe(Seat::South).my_claims.is_empty());

        // West robs. The win resolves within the declaration's step
        // (D7, no seq increment): the `RobKongWin` (who won, on
        // whose kong, the tile) precedes the `Terminal`, both at the
        // declaration's seq.
        let events = engine
            .apply(Command::Win { by: Seat::West })
            .expect("the rob is legal");
        let outcome = terminal_win(&engine);
        assert_eq!(
            engine.state().seq,
            7,
            "the rob resolves at the declaration's step (D7)"
        );
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0],
            Event {
                seq: 7,
                kind: EventKind::RobKongWin {
                    winner: Seat::West,
                    konger: Seat::South,
                    tile: five_d,
                },
            }
        );
        assert_eq!(events[1].seq, 7);
        assert!(matches!(events[1].kind, EventKind::Terminal { .. }));
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the rob is a win")
        };
        // A single winner (West). The konger (South) pays the full
        // amount (DiscarderAll, the default), zero-sum — no
        // liability (FR-N2: the robbed kong never triggers it).
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::West);
        assert_eq!(winners[0].total, 5, "items: {:?}", winners[0].items);
        assert_eq!(
            winners[0].points,
            Points::new(128),
            "5 faan: 32 points = 128 quarter units"
        );
        let items = winners[0].items.clone();
        assert_eq!(
            items.len(),
            5,
            "exactly PrevailingWind, RedDragon, NoFlowers, ConcealedHand, and RobTheKong: {items:?}"
        );
        assert!(items.contains(&(FanName::PrevailingWind, 1)));
        assert!(items.contains(&(FanName::RedDragon, 1)));
        assert!(items.contains(&(FanName::NoFlowers, 1)));
        assert!(items.contains(&(FanName::ConcealedHand, 1)));
        assert!(items.contains(&(FanName::RobTheKong, 1)));
        assert!(
            !items
                .iter()
                .any(|(name, _)| matches!(name, FanName::SelfPick)),
            "a rob is not self-drawn — the SelfPick fan does not score"
        );
        assert_eq!(
            *transfers,
            [
                Points::new(0),
                Points::new(-128),
                Points::new(128),
                Points::new(0)
            ]
        );
        // The robbed tile landed in the winner's hand — the terminal
        // reveal includes it — and the konger's pung survives
        // untouched (not upgraded to a kong; the hand ended first).
        let state = engine.state();
        let revealed = hand_to_ids(&state.players[Seat::West.index()].hand);
        assert_eq!(
            revealed.len(),
            14,
            "the winner holds its 14-tile completed hand"
        );
        assert!(
            revealed.iter().any(|id| id.kind() == five_d),
            "the reveal includes the robbed tile"
        );
        let south_melds = &state.players[Seat::South.index()].melds;
        assert_eq!(
            south_melds,
            &vec![Meld {
                kind: MeldKind::Pung,
                tile: five_d,
                source: Some(Seat::East),
            }],
            "the konger's pung survives untouched (no replacement, no upgrade)"
        );
        // Every seat sees the same reveal (FR-V5/§11).
        for seat in [Seat::East, Seat::South, Seat::West, Seat::North] {
            let obs = engine.observe(seat);
            assert_eq!(obs.winner_hand, Some(revealed.clone()));
        }
        // The invariants hold at the rob terminal (the pending tile
        // is now in the winner's hand; the record is dropped).
        assert!(
            state.invariant_violations().is_empty(),
            "the rob terminal is healthy: {:?}",
            state.invariant_violations()
        );
    }

    /// T4.2.1 part 3a (FR-S5): the same rob under
    /// `RonPayer::DiscarderHalf` — the konger pays half, the other
    /// two pay a quarter each, exact and zero-sum.
    #[test]
    fn a_rob_win_splits_the_konger_half() {
        let rules = Ruleset {
            ron_payer: RonPayer::DiscarderHalf,
            ..Default::default()
        };
        let (mut engine, _events) = drive_to_rob_claims(
            rules,
            &ROB_KONG_FIXTURE_A,
            "5d".parse().expect("a tile name"),
            true,
            "3d".parse().expect("a tile name"),
            "8d".parse().expect("a tile name"),
            "5d".parse().expect("a tile name"),
        );
        let events = engine
            .apply(Command::Win { by: Seat::West })
            .expect("the rob is legal");
        let outcome = terminal_win(&engine);
        assert_eq!(events.len(), 2, "the `RobKongWin` precedes the `Terminal`");
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the rob is a win")
        };
        assert_eq!(winners[0].winner, Seat::West);
        assert_eq!(winners[0].total, 5, "items: {:?}", winners[0].items);
        // 5 faan: 32 points = 128 quarter units; the konger pays
        // half (64), the other two a quarter each (32).
        assert_eq!(
            *transfers,
            [
                Points::new(-32),
                Points::new(-64),
                Points::new(128),
                Points::new(-32),
            ],
            "items: {:?}",
            winners[0].items
        );
    }

    /// T4.2.1 part 3a (D7, D8): the double rob — East and West are
    /// both eligible on South's added 5d. `multiple_winners` (the
    /// default) → both win, independent of which eligible seat sent
    /// the `Win` (West sent it; East had not answered) — the
    /// transfers are the sum of the two payouts, zero-sum.
    #[test]
    fn a_double_rob_wins_for_every_eligible_seat() {
        let (mut engine, _events) = drive_to_rob_claims(
            Ruleset::default(),
            &ROB_KONG_FIXTURE_C,
            "5d".parse().expect("a tile name"),
            true,
            "4d".parse().expect("a tile name"),
            "5s".parse().expect("a tile name"),
            "5d".parse().expect("a tile name"),
        );
        let five_d: TileKind = "5d".parse().expect("a tile name");
        let rob = engine
            .state()
            .rob_kong
            .as_ref()
            .expect("the rob-kong phase carries its record");
        assert_eq!(
            rob.eligible,
            [true, false, true, false],
            "East and West may rob (seat order E, S, W, N)"
        );
        // West robs before East has answered (D7: the winner set is
        // the eligible non-passed seats, independent of arrival
        // order).
        let events = engine
            .apply(Command::Win { by: Seat::West })
            .expect("the rob is legal");
        let outcome = terminal_win(&engine);
        assert_eq!(
            events.len(),
            3,
            "one `RobKongWin` per winner (D8) before the `Terminal`"
        );
        assert_eq!(
            events[0].kind,
            EventKind::RobKongWin {
                winner: Seat::East,
                konger: Seat::South,
                tile: five_d,
            },
            "the winners are in seat order"
        );
        assert_eq!(
            events[1].kind,
            EventKind::RobKongWin {
                winner: Seat::West,
                konger: Seat::South,
                tile: five_d,
            }
        );
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the rob is a win")
        };
        assert_eq!(winners.len(), 2);
        assert_eq!(winners[0].winner, Seat::East);
        assert_eq!(winners[1].winner, Seat::West);
        // The winners score different hands — each payout is the
        // winner's own fan value: East 5 (SeatWind, PrevailingWind,
        // NoFlowers, ConcealedHand, RobTheKong) = 32 points = 128
        // quarter units; West 4 (RedDragon, NoFlowers, ConcealedHand,
        // RobTheKong) = 16 points = 64.
        assert_eq!(winners[0].total, 5, "items: {:?}", winners[0].items);
        assert_eq!(winners[0].points, Points::new(128));
        assert_eq!(winners[1].total, 4, "items: {:?}", winners[1].items);
        assert_eq!(winners[1].points, Points::new(64));
        for w in winners {
            let items = w.items.clone();
            assert!(items.contains(&(FanName::ConcealedHand, 1)));
            assert!(items.contains(&(FanName::RobTheKong, 1)));
            assert!(items.contains(&(FanName::NoFlowers, 1)));
        }
        assert!(winners[0].items.contains(&(FanName::SeatWind, 1)));
        assert!(winners[0].items.contains(&(FanName::PrevailingWind, 1)));
        assert!(winners[1].items.contains(&(FanName::RedDragon, 1)));
        // South pays each winner the full amount (DiscarderAll):
        // East 128 + West 64 = −192 — zero-sum.
        assert_eq!(
            *transfers,
            [
                Points::new(128),
                Points::new(-192),
                Points::new(64),
                Points::new(0),
            ]
        );
        // Both winners hold the robbed tile (the duplicated physical
        // tile, one per winner — the conservation invariant accounts
        // for it), and the konger's pung survives.
        let state = engine.state();
        for winner in [Seat::East, Seat::West] {
            let revealed = hand_to_ids(&state.players[winner.index()].hand);
            assert!(
                revealed.iter().any(|id| id.kind() == five_d),
                "winner {winner:?}'s reveal includes the robbed tile"
            );
        }
        assert_eq!(
            state.players[Seat::South.index()].melds[0].kind,
            MeldKind::Pung
        );
        assert!(
            state.invariant_violations().is_empty(),
            "the double-rob terminal is healthy: {:?}",
            state.invariant_violations()
        );
    }

    /// T4.2.1 part 3a (D8): the same double-rob fixture with
    /// `multiple_winners` off — the nearest counterclockwise winner
    /// from the konger wins alone (West, the first eligible seat in
    /// play order after South).
    #[test]
    fn a_double_rob_picks_the_nearest_when_multiple_winners_is_off() {
        let rules = Ruleset {
            multiple_winners: false,
            ..Default::default()
        };
        let (mut engine, _events) = drive_to_rob_claims(
            rules,
            &ROB_KONG_FIXTURE_C,
            "5d".parse().expect("a tile name"),
            true,
            "4d".parse().expect("a tile name"),
            "5s".parse().expect("a tile name"),
            "5d".parse().expect("a tile name"),
        );
        let events = engine
            .apply(Command::Win { by: Seat::West })
            .expect("the rob is legal");
        let outcome = terminal_win(&engine);
        assert_eq!(
            events.len(),
            2,
            "one `RobKongWin` (the single winner) before the `Terminal`"
        );
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the rob is a win")
        };
        assert_eq!(winners.len(), 1);
        assert_eq!(
            winners[0].winner,
            Seat::West,
            "the nearest counterclockwise winner from South"
        );
        // West's 4-fan hand: 16 points = 64 quarter units, paid in
        // full by the konger (DiscarderAll).
        assert_eq!(
            *transfers,
            [
                Points::new(0),
                Points::new(-64),
                Points::new(64),
                Points::new(0)
            ]
        );
        // East (eligible, non-passed) did not win: its hand is the
        // steady 13 (no robbed tile).
        let state = engine.state();
        let five_d: TileKind = "5d".parse().expect("a tile name");
        assert_eq!(state.players[Seat::East.index()].hand.len(), 13);
        assert_eq!(
            state.players[Seat::East.index()].hand.get(five_d),
            0,
            "East holds no copy of the robbed tile"
        );
    }

    /// T4.2.1 part 3a (FR-V5): the thirteen-orphans rob — the limit
    /// formula scores the limit fan (ThirteenOrphans, 13) plus the
    /// non-limit win-condition fans (RobTheKong; ConcealedHand does
    /// not stack on special hands — the E2 pin); the raw 14 is
    /// capped at 13, and the konger pays the 13-fan value (8192
    /// points = 32768 quarter units) in full.
    #[test]
    fn a_thirteen_orphans_rob_scores_the_limit_formula() {
        let (mut engine, _events) = drive_to_rob_claims(
            Ruleset::default(),
            &ROB_KONG_FIXTURE_B,
            "1d".parse().expect("a tile name"),
            true,
            "9s".parse().expect("a tile name"),
            "8d".parse().expect("a tile name"),
            "1d".parse().expect("a tile name"),
        );
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let rob = engine
            .state()
            .rob_kong
            .as_ref()
            .expect("the rob-kong phase carries its record");
        assert_eq!(
            rob.eligible,
            [false, false, true, false],
            "only West's 13-orphans hand completes on the 1d"
        );
        let events = engine
            .apply(Command::Win { by: Seat::West })
            .expect("the rob is legal");
        let outcome = terminal_win(&engine);
        assert_eq!(events.len(), 2);
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the rob is a win")
        };
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::West);
        assert_eq!(winners[0].total, 13, "the raw 14 (13 + 1) is capped at 13");
        assert_eq!(
            winners[0].points,
            Points::new(32768),
            "13 faan: 8192 points = 32768 quarter units"
        );
        let items = winners[0].items.clone();
        assert_eq!(
            items.len(),
            2,
            "the limit fan plus the win-condition fans: {items:?}"
        );
        assert!(items.contains(&(FanName::ThirteenOrphans, 13)));
        assert!(items.contains(&(FanName::RobTheKong, 1)));
        assert_eq!(
            *transfers,
            [
                Points::new(0),
                Points::new(-32768),
                Points::new(32768),
                Points::new(0)
            ]
        );
        // The reveal is the complete 13 orphans — including the
        // robbed 1d.
        let revealed = hand_to_ids(&engine.state().players[Seat::West.index()].hand);
        assert_eq!(revealed.len(), 14);
        assert!(revealed.iter().any(|id| id.kind() == one_d));
    }

    /// T4.2.1 part 3a (D7 legality): the `Win` is only for an
    /// eligible non-konger seat — the konger and the non-eligible
    /// seats are `ClaimUnavailable`, an already-passed seat is
    /// `WrongPhase`, the other commands are `WrongPhase` in the
    /// phase, and every answer after the rob win is `WrongPhase`
    /// (the hand is over).
    #[test]
    fn rob_answers_outside_the_eligible_seat_are_rejected() {
        let (mut engine, _events) = drive_to_rob_claims(
            Ruleset::default(),
            &ROB_KONG_FIXTURE_A,
            "5d".parse().expect("a tile name"),
            true,
            "3d".parse().expect("a tile name"),
            "8d".parse().expect("a tile name"),
            "5d".parse().expect("a tile name"),
        );
        let five_d: TileKind = "5d".parse().expect("a tile name");
        // The konger is not a claimant (it declared the kong), and
        // the non-eligible seats hold no win.
        assert_eq!(
            engine.apply(Command::Win { by: Seat::South }).unwrap_err(),
            CommandError::ClaimUnavailable {
                by: Seat::South,
                command: Command::Win { by: Seat::South },
            }
        );
        assert_eq!(
            engine.apply(Command::Win { by: Seat::East }).unwrap_err(),
            CommandError::ClaimUnavailable {
                by: Seat::East,
                command: Command::Win { by: Seat::East },
            }
        );
        assert_eq!(
            engine.apply(Command::Win { by: Seat::North }).unwrap_err(),
            CommandError::ClaimUnavailable {
                by: Seat::North,
                command: Command::Win { by: Seat::North },
            }
        );
        // The other commands are not rob answers (A1/B1 convention:
        // `WrongPhase` in the phase).
        assert_eq!(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: five_d,
                })
                .unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::East,
                command: Command::Discard {
                    by: Seat::East,
                    tile: five_d,
                },
            }
        );
        assert_eq!(
            engine.apply(Command::Tsumo { by: Seat::East }).unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::East,
                command: Command::Tsumo { by: Seat::East },
            }
        );
        // An already-passed seat is `WrongPhase` (the rob is
        // committed for it — D7, like the claims phase).
        assert!(engine.apply(Command::Pass { by: Seat::West }).is_ok());
        assert_eq!(
            engine.apply(Command::Win { by: Seat::West }).unwrap_err(),
            CommandError::WrongPhase {
                by: Seat::West,
                command: Command::Win { by: Seat::West },
            }
        );
        // East (non-eligible) passes; the phase stays open for North.
        assert!(engine.apply(Command::Pass { by: Seat::East }).is_ok());
        // North passes too — West already passed its rob, so the
        // pass-all resolution runs: the pung upgrades to the kong
        // and South draws the tail replacement (the part-2 path,
        // unchanged when nobody robs).
        let events = engine
            .apply(Command::Pass { by: Seat::North })
            .expect("the last pass is legal");
        assert!(
            matches!(
                engine.state().phase,
                Phase::InTurn {
                    seat: Seat::South,
                    source: TurnSource::Tail
                }
            ),
            "the pass-all resolution hands South the replacement turn"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e.kind, EventKind::Drew { by: Seat::South })),
            "the replacement draw is announced"
        );
        assert_eq!(
            engine.state().players[Seat::South.index()].melds[0].kind,
            MeldKind::Kong { concealed: false },
            "the pass-all upgrades the pung to the face-up kong"
        );

        // A fresh drive to the rob phase: West robs, and every later
        // answer is `WrongPhase` (the hand is over — D7).
        let (mut engine, _events) = drive_to_rob_claims(
            Ruleset::default(),
            &ROB_KONG_FIXTURE_A,
            "5d".parse().expect("a tile name"),
            true,
            "3d".parse().expect("a tile name"),
            "8d".parse().expect("a tile name"),
            "5d".parse().expect("a tile name"),
        );
        // East passes first (a non-eligible seat may still pass).
        assert!(engine.apply(Command::Pass { by: Seat::East }).is_ok());
        assert!(
            matches!(engine.state().phase, Phase::RobKongClaims { .. }),
            "the phase stays open until the rob resolves it"
        );
        assert!(
            engine.apply(Command::Win { by: Seat::West }).is_ok(),
            "West robs (the win resolves immediately — D7)"
        );
        for cmd in [
            Command::Pass { by: Seat::East },
            Command::Pass { by: Seat::West },
            Command::Win { by: Seat::West },
            Command::Win { by: Seat::North },
            Command::Pass { by: Seat::North },
            Command::Win { by: Seat::South },
        ] {
            assert_eq!(
                engine.apply(cmd).unwrap_err(),
                CommandError::WrongPhase {
                    by: cmd.by(),
                    command: cmd,
                },
                "every answer after the rob win is WrongPhase"
            );
        }
    }

    /// T4.2.1 part 3b (FR-K4): a concealed kong's rob phase is
    /// orphans-only — when no seat holds a thirteen-orphans wait on
    /// the kong's tile (the labeled wall has none), the eligibility
    /// is all `false`, so a `Win` is `ClaimUnavailable` for every
    /// seat and the phase resolves on the passes (the kong forms).
    #[test]
    fn a_concealed_kong_with_no_orphans_waiter_is_pass_only() {
        let (mut engine, _events) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        engine
            .apply(Command::Kong {
                by: Seat::East,
                kind: KongKind::Concealed,
                tile: one_d,
            })
            .expect("the concealed kong is legal in turn (FR-K2)");
        let state = engine.state();
        let rob = state
            .rob_kong
            .as_ref()
            .expect("the rob-kong phase carries its record");
        assert!(
            !rob.eligible.iter().any(|&e| e),
            "the orphans-only eligibility: no seat holds a 13-orphans wait on the 1d"
        );
        assert!(matches!(
            state.phase,
            Phase::RobKongClaims {
                tile,
                konger: Seat::East,
                added: false
            } if tile.kind() == one_d
        ));
        for seat in [Seat::South, Seat::West, Seat::North] {
            assert_eq!(
                engine.apply(Command::Win { by: seat }).unwrap_err(),
                CommandError::ClaimUnavailable {
                    by: seat,
                    command: Command::Win { by: seat },
                },
                "no seat is orphans-eligible — the Win is unavailable"
            );
        }
    }

    // ---- T4.2.1 part 3b: robbing a CONCEALED kong (the orphans-only
    // win path) -------------------------------------------------
    //
    // The fixtures drive a concealed-kong declaration on the deal turn
    // (East, the dealer, holds 1d×4 in the labeled wall) and open the
    // `RobKongClaims` phase. The orphans-only eligibility is computed
    // engine-side: a non-konger seat is eligible exactly when its
    // 13-tile hand plus the 1d is the thirteen orphans (a standard
    // winning shape does not qualify, FR-K4).

    /// Fixture: East kongs the 1d (concealed) and West holds a
    /// 13-orphans wait on the 1d (12 orphans, the 9d doubled, the 1d
    /// missing) — West is the only eligible seat. The 13 swaps place
    /// West's orphan tiles in its deal slots (sourcing from the wall
    /// and from East's/South's 9d/1d-adjacent slots, which do not
    /// touch East's 1d×4); South and North keep standard hands.
    const CONCEALED_ROB_ORPHANS_FIXTURE: [(usize, usize); 13] = [
        (8, 32),
        (9, 33),
        (10, 36),
        (11, 68),
        (24, 72),
        (25, 104),
        (26, 108),
        (27, 112),
        (40, 116),
        (41, 120),
        (42, 124),
        (43, 128),
        (50, 132),
    ];

    /// Fixture: East kongs the 1d (concealed) and North holds a
    /// **standard** win on the 1d (four chows + a pair: 1s pair, the
    /// 1-2-3d, 1-2-3m, 4-5-6d, and 7-8-9d chows) but NOT the orphans
    /// shape — pins the orphans-only eligibility (a standard winning
    /// shape does not qualify for a concealed-kong rob, FR-K4).
    const CONCEALED_ROB_STANDARD_FIXTURE: [(usize, usize); 11] = [
        (13, 36),
        (14, 37),
        (15, 4),
        (29, 8),
        (30, 16),
        (31, 20),
        (44, 24),
        (45, 32),
        (46, 72),
        (47, 76),
        (51, 80),
    ];

    /// Drives a concealed-kong declaration to the `RobKongClaims`
    /// phase: East (the dealer, in turn on the deal) declares the
    /// concealed kong of the 1d, opening the rob phase (the orphans
    /// flag is on by default). Returns the engine (in `RobKongClaims`)
    /// and every event so far (the deal and the tile-less
    /// `ConcealedKong`).
    fn drive_to_concealed_rob_claims(
        rules: Ruleset,
        fixture: &[(usize, usize)],
    ) -> (Engine, Vec<Event>) {
        let wall = swapped_wall(fixture);
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = wall;
        let (mut engine, mut events) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        events.extend(
            engine
                .apply(Command::Kong {
                    by: Seat::East,
                    kind: KongKind::Concealed,
                    tile: one_d,
                })
                .expect("the concealed kong is legal in turn (FR-K2)"),
        );
        (engine, events)
    }

    /// T4.2.1 part 3b (FR-K4, FR-K3): the orphans-eligible seat robs
    /// a concealed kong — West's 13-orphans wait completes on East's
    /// concealed 1d, so West is the only eligible seat; West's `Win`
    /// resolves the hand immediately (D7) on the declaration's step,
    /// scored as the 13-orphans limit hand (13 faan, capped) plus
    /// `RobTheKong`, paid in full by the konger (East, the
    /// dealer-in, `DiscarderAll`), zero-sum. The konger's four 1d stay
    /// in its hand (the kind is duplicated at the terminal), the
    /// winner's reveal includes the robbed 1d, and the invariants hold.
    #[test]
    fn an_orphans_wait_robbs_a_concealed_kong() {
        let (mut engine, events) =
            drive_to_concealed_rob_claims(Ruleset::default(), &CONCEALED_ROB_ORPHANS_FIXTURE);
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let state = engine.state();
        // The phase: East's concealed kong of the 1d (added: false),
        // the orphans-only eligibility — West only (East and North are
        // shape wins away; East is the konger).
        assert!(
            matches!(
                state.phase,
                Phase::RobKongClaims {
                    tile,
                    konger: Seat::East,
                    added: false
                } if tile.kind() == one_d
            ),
            "the concealed kong opens the rob phase"
        );
        let rob = state
            .rob_kong
            .as_ref()
            .expect("the rob-kong phase carries its record");
        assert!(!rob.answered.iter().any(|&a| a));
        assert_eq!(
            rob.eligible,
            [false, false, true, false],
            "only West's 13-orphans wait completes on the 1d (seat order E, S, W, N)"
        );
        // Privacy (FR-K4): while the phase is open the kind is private
        // — the other seats see the phase with `tile: None`, no meld
        // (the kong is not formed yet), and the declaration event is
        // tile-less.
        for seat in [Seat::South, Seat::West, Seat::North] {
            let obs = engine.observe(seat);
            assert_eq!(
                obs.phase,
                PhasePublic::RobKongClaims {
                    konger: Seat::East,
                    tile: None
                }
            );
            assert!(
                obs.melds.is_empty(),
                "the kong is not formed while the phase is open"
            );
        }
        assert!(
            events
                .iter()
                .any(|e| matches!(e.kind, EventKind::ConcealedKong { by: Seat::East })),
            "the tile-less declaration event"
        );
        // The observations: West sees the win first (the FR-P2
        // priority order); the non-eligible seats the pass alone; the
        // konger nothing.
        assert_eq!(
            engine.observe(Seat::West).my_claims,
            vec![ClaimOption::Win, ClaimOption::Pass]
        );
        assert_eq!(
            engine.observe(Seat::South).my_claims,
            vec![ClaimOption::Pass]
        );
        assert_eq!(
            engine.observe(Seat::North).my_claims,
            vec![ClaimOption::Pass]
        );
        assert!(engine.observe(Seat::East).my_claims.is_empty());

        // The FR-C9 projection agrees with the observation
        // projection (T5.2.1 part 1): the eligible seat the
        // `Win` first, then the `Pass`; the non-eligible
        // non-konger the `Pass` alone; the konger nothing.
        assert_eq!(
            engine.legal_commands(Seat::West),
            vec![
                Command::Win { by: Seat::West },
                Command::Pass { by: Seat::West }
            ]
        );
        assert_eq!(
            engine.legal_commands(Seat::South),
            vec![Command::Pass { by: Seat::South }]
        );
        assert!(engine.legal_commands(Seat::East).is_empty());

        // West robs. The win resolves within the declaration's step
        // (D7, no seq increment): the `RobKongWin` (who won, on whose
        // kong, the tile) precedes the `Terminal`, both at the
        // declaration's seq. The tile is public here — the win is the
        // moment the concealed kind becomes public (FR-K4's
        // legitimate exception, the terminal reveal).
        let events = engine
            .apply(Command::Win { by: Seat::West })
            .expect("the rob is legal");
        assert_eq!(
            engine.state().seq,
            2,
            "the rob resolves at the declaration's step (D7)"
        );
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0],
            Event {
                seq: 2,
                kind: EventKind::RobKongWin {
                    winner: Seat::West,
                    konger: Seat::East,
                    tile: one_d,
                },
            },
            "the RobKongWin carries the tile (the win reveals the kind)"
        );
        assert_eq!(events[1].seq, 2);
        assert!(matches!(events[1].kind, EventKind::Terminal { .. }));
        let outcome = terminal_win(&engine);
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the rob is a win")
        };
        // A single winner (West). The 13-orphans limit hand: raw 14
        // (13 + 1 RobTheKong) capped at 13; 8192 points = 32768
        // quarter units. The konger (East) pays in full (DiscarderAll),
        // zero-sum — no liability (FR-N2: the robbed kong never
        // triggers it).
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::West);
        assert_eq!(winners[0].total, 13, "the raw 14 (13 + 1) is capped at 13");
        assert_eq!(
            winners[0].points,
            Points::new(32768),
            "13 faan: 8192 points = 32768 quarter units"
        );
        let items = winners[0].items.clone();
        assert_eq!(
            items.len(),
            2,
            "the limit fan plus the win-condition fan: {items:?}"
        );
        assert!(items.contains(&(FanName::ThirteenOrphans, 13)));
        assert!(items.contains(&(FanName::RobTheKong, 1)));
        assert!(
            !items
                .iter()
                .any(|(name, _)| matches!(name, FanName::SelfPick)),
            "a rob is not self-drawn — the SelfPick fan does not score"
        );
        assert_eq!(
            *transfers,
            [
                Points::new(-32768),
                Points::new(0),
                Points::new(32768),
                Points::new(0),
            ],
            "the konger (East) pays in full (DiscarderAll), zero-sum"
        );
        // The konger's four 1d stay in its hand (B1's bookkeeping —
        // the kong never formed, the hand ended first), and the
        // winner's completed hand is its 13 tiles plus the robbed 1d
        // (the kind is duplicated at the terminal: the konger's copy
        // plus the winner's).
        let state = engine.state();
        assert_eq!(
            state.players[Seat::East.index()].hand.get(one_d),
            4,
            "the konger's four kong tiles stay in its hand"
        );
        assert_eq!(
            state.players[Seat::East.index()].hand.len(),
            14,
            "the konger holds its pre-kong 14-tile hand"
        );
        let revealed = hand_to_ids(&state.players[Seat::West.index()].hand);
        assert_eq!(
            revealed.len(),
            14,
            "the winner holds its 14-tile completed hand"
        );
        assert!(
            revealed.iter().any(|id| id.kind() == one_d),
            "the reveal includes the robbed tile"
        );
        // Every seat sees the same reveal (FR-V5/§11).
        for seat in [Seat::East, Seat::South, Seat::West, Seat::North] {
            let obs = engine.observe(seat);
            assert_eq!(obs.winner_hand, Some(revealed.clone()));
        }
        // The invariants hold at the rob terminal (the robbed kind is
        // duplicated in the konger's hand and the winner's; the
        // konger's 14-tile hand is accounted for).
        assert!(
            state.invariant_violations().is_empty(),
            "the concealed-rob terminal is healthy: {:?}",
            state.invariant_violations()
        );
    }

    /// T4.2.1 part 3b (FR-K4): the orphans-only eligibility — a seat
    /// with a **standard** winning shape on the kong's tile (but not
    /// the orphans shape) is NOT eligible: North's 13-tile hand plus
    /// the 1d is a standard win (four chows + a pair), but no seat
    /// holds the thirteen orphans, so the eligibility is all `false`
    /// and North's `Win` is `ClaimUnavailable`.
    #[test]
    fn a_standard_win_is_not_orphans_eligible_for_a_concealed_kong() {
        let (mut engine, _events) =
            drive_to_concealed_rob_claims(Ruleset::default(), &CONCEALED_ROB_STANDARD_FIXTURE);
        let state = engine.state();
        // North holds a standard win on the 1d (four chows + a pair —
        // the 1s pair, the 1-2-3d / 1-2-3m / 4-5-6d / 7-8-9d chows)
        // but not the orphans shape.
        assert_eq!(
            state.players[Seat::North.index()].hand,
            hand_of(&[
                "1m", "1s", "1s", "2d", "2m", "3d", "3m", "4d", "5d", "6d", "7d", "8d", "9d"
            ]),
            "North is a standard win on the 1d (not the orphans)"
        );
        let rob = state
            .rob_kong
            .as_ref()
            .expect("the rob-kong phase carries its record");
        assert_eq!(
            rob.eligible, [false; 4],
            "no seat holds the thirteen orphans — the standard win does not qualify"
        );
        // North (a standard win on the 1d) is not orphans-eligible —
        // its `Win` is `ClaimUnavailable` (FR-K4: orphans only).
        assert_eq!(
            engine.apply(Command::Win { by: Seat::North }).unwrap_err(),
            CommandError::ClaimUnavailable {
                by: Seat::North,
                command: Command::Win { by: Seat::North },
            },
            "a standard winning shape does not qualify for a concealed-kong rob"
        );
    }

    // Small local helpers: the fixed kinds of the double-kong
    // fixtures (the drive discards them in order).
    fn one_d_of() -> TileKind {
        "1d".parse().expect("a tile name")
    }
    fn four_m_of() -> TileKind {
        "4m".parse().expect("a tile name")
    }
    fn five_m_of() -> TileKind {
        "5m".parse().expect("a tile name")
    }
    fn three_d_of() -> TileKind {
        "3d".parse().expect("a tile name")
    }
    fn eight_d_of() -> TileKind {
        "8d".parse().expect("a tile name")
    }
    fn six_d_of() -> TileKind {
        "6d".parse().expect("a tile name")
    }
    fn five_d_of() -> TileKind {
        "5d".parse().expect("a tile name")
    }

    // ----------------------------------------------------------------
    // T4.3.1 (FR-N2, FR-K3): ron-side finish — robbed-kong payments
    // under both payer modes, no liability on a ron, and the hand-
    // boundary reset of the hand-level flags.
    // ----------------------------------------------------------------

    /// T4.3.1 (FR-K3, FR-S5): the double rob under
    /// [`RonPayer::DiscarderHalf`] — each winner's payout is computed
    /// independently (the konger pays half, the other two a quarter
    /// each) and the two are summed into the transfers, zero-sum,
    /// quarter-exact. The single-winner lines are already pinned
    /// under both payer modes by B3a's
    /// `a_rob_win_wins_on_the_added_kong_and_is_paid_by_the_konger`
    /// (DiscarderAll: `[0, −128, 128, 0]`) and
    /// `a_rob_win_splits_the_konger_half` (DiscarderHalf:
    /// `[−32, −64, 128, −32]`).
    #[test]
    fn a_double_rob_splits_the_konger_half() {
        let rules = Ruleset {
            ron_payer: RonPayer::DiscarderHalf,
            ..Default::default()
        };
        let (mut engine, _events) = drive_to_rob_claims(
            rules,
            &ROB_KONG_FIXTURE_C,
            "5d".parse().expect("a tile name"),
            true,
            "4d".parse().expect("a tile name"),
            "5s".parse().expect("a tile name"),
            "5d".parse().expect("a tile name"),
        );
        let events = engine
            .apply(Command::Win { by: Seat::West })
            .expect("the rob is legal");
        let outcome = terminal_win(&engine);
        assert_eq!(
            events.len(),
            3,
            "one `RobKongWin` per winner (D8) before the `Terminal`"
        );
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the rob is a win")
        };
        assert_eq!(winners.len(), 2);
        // Each winner scores its own hand — the points are the full
        // hand value in either payer mode: East 5 faan = 32 points =
        // 128 quarter units; West 4 faan = 16 points = 64.
        assert_eq!(winners[0].winner, Seat::East);
        assert_eq!(winners[0].total, 5, "items: {:?}", winners[0].items);
        assert_eq!(winners[0].points, Points::new(128));
        assert_eq!(winners[1].winner, Seat::West);
        assert_eq!(winners[1].total, 4, "items: {:?}", winners[1].items);
        assert_eq!(winners[1].points, Points::new(64));
        // Each winner is paid independently from the konger (South):
        // East's 128 → South −64 (half), West and North −32 (a
        // quarter) each; West's 64 → South −32, East and North −16
        // each. Summed: East +128 − 16, South −64 − 32, West +64 −
        // 32, North −32 − 16 — quarter units, zero-sum.
        assert_eq!(
            *transfers,
            [
                Points::new(112),
                Points::new(-96),
                Points::new(32),
                Points::new(-48),
            ]
        );
        let sum: i64 = transfers.iter().map(|p| p.quarter_points()).sum();
        assert_eq!(sum, 0, "the summed transfers are zero-sum");
        assert!(
            engine.state().invariant_violations().is_empty(),
            "the DiscarderHalf double-rob terminal is healthy: {:?}",
            engine.state().invariant_violations()
        );
    }

    /// T4.3.1 (FR-N2): the great-dragons fixture — East pungs all
    /// three dragons from discards (the Red and the Green from South,
    /// the White from North) and keeps the 1-2-3m chow and the 5s
    /// pair concealed, so its last-completed dragon pung is the
    /// claimed White: the great-dragons liability trigger exists in
    /// the hand shape. The hands:
    /// - East (dealer, 14) = Red×2, Green×2, White×2, 1m, 2m, 3m,
    ///   5s×2, E, S, W — discards the E (step 2), the S (4), and the
    ///   W (6), then the 5s (10, the ron line) or the 3m (10, the
    ///   tsumo line).
    /// - South (13) = Red×2, 5s, N×4, Green, White, S, E, W, 9m —
    ///   discards the Red (3), the Green (5), and the 3d it drew
    ///   (7); on the ron line the 5s (11), on the tsumo line the 9d
    ///   it drew (11).
    /// - West (13) = Green, 5s, 8s, 9s, 1m, 2m, 3m, 4m, 5m, 6m, 7m,
    ///   8m, 9m — discards the 6s it drew (8); on the tsumo line
    ///   another drawn 6s (12).
    /// - North (13) = White, 1m, 2m, 3m, 4m, 5m, 6m, 7m, 8m, 9m×2,
    ///   8s, 9s — discards the White (9); on the tsumo line the 6s
    ///   it drew (13).
    ///
    /// Every discard is unclaimable except the intended claims: no
    /// seat holds a second copy of a discarded kind, a chow is left-
    /// seat-only (no left seat can chow an honor or a 3m/3d/5s/6s/
    /// 9d discard), and no seat's 13 plus a discard is a winning
    /// shape (South and North are two pungs plus loose tiles, West
    /// and North three chows without a pair; East is the intended
    /// winner). The 53 deal slots are the E/S/W/N packets (E 0-3/
    /// 16-19/32-35/48/52, S 4-7/20-23/36-39/49, W 8-11/24-27/40-43/
    /// 50, N 12-15/28-31/44-47/51); position 52 keeps its canonical
    /// 5s (East's pair), and the swaps that hand a 5s to each of the
    /// three other hands leave 9d (53), 2d (54), and 3d (55) in the
    /// wall for South's draws. Positions 56-60 hold the canonical
    /// 6s; the tsumo line additionally swaps the 3m into position 61
    /// (East's step-14 draw).
    const GREAT_DRAGONS_FIXTURE: [(usize, usize); 52] = [
        // East's deal slots (1d×4, 5d×4, 9d×4, 4s, 5s).
        (0, 124),  // 1d → Red
        (1, 125),  // 1d → Red
        (2, 128),  // 1d → Green
        (3, 129),  // 1d → Green
        (16, 132), // 5d → White
        (17, 133), // 5d → White
        (18, 72),  // 5d → 1m
        (19, 76),  // 5d → 2m
        (32, 80),  // 9d → 3m
        (33, 53),  // 9d → 5s (53's 5s → East; the 9d stays at 53)
        (34, 108), // 9d → E
        (35, 112), // 9d → S
        (48, 116), // 4s → W
        // South's deal slots (2d×4, 6d×4, 1s×4, 4s).
        (4, 126),  // 2d → Red
        (5, 127),  // 2d → Red
        (6, 54),   // 2d → 5s (54's 5s → South; the 2d stays at 54)
        (7, 120),  // 2d → N
        (20, 121), // 6d → N
        (21, 122), // 6d → N
        (22, 123), // 6d → N
        (23, 130), // 6d → Green
        (36, 134), // 1s → White
        (37, 113), // 1s → S
        (38, 109), // 1s → E
        (39, 117), // 1s → W
        (49, 104), // 4s → 9m
        // West's deal slots (3d×4, 7d×4, 2s×4, 4s).
        (8, 131),  // 3d → Green
        (9, 55),   // 3d → 5s (55's 5s → West; the 3d stays at 55)
        (10, 64),  // 3d → 8s
        (11, 68),  // 3d → 9s
        (24, 73),  // 7d → 1m
        (25, 77),  // 7d → 2m
        (26, 81),  // 7d → 3m
        (27, 84),  // 7d → 4m
        (40, 88),  // 2s → 5m
        (41, 92),  // 2s → 6m
        (42, 96),  // 2s → 7m
        (43, 100), // 2s → 8m
        (50, 105), // 4s → 9m
        // North's deal slots (4d×4, 8d×4, 3s×4, 4s).
        (12, 135), // 4d → White
        (13, 74),  // 4d → 1m
        (14, 78),  // 4d → 2m
        (15, 82),  // 4d → 3m
        (28, 85),  // 8d → 4m
        (29, 89),  // 8d → 5m
        (30, 93),  // 8d → 6m
        (31, 97),  // 8d → 7m
        (44, 101), // 3s → 8m
        (45, 106), // 3s → 9m
        (46, 107), // 3s → 9m
        (47, 65),  // 3s → 8s
        (51, 69),  // 4s → 9s
    ];

    /// Drives the great-dragons line to East's third claim turn:
    /// East discards the E (step 2); South draws (53: the 9d) and
    /// discards the Red (3) and East pungs; East discards the S (4);
    /// South draws (54: the 2d) and discards the Green (5) and East
    /// pungs; East discards the W (6); South draws (55: the 3d) and
    /// discards it (7); West draws (56: a 6s) and discards it (8);
    /// North draws (57: a 6s) and discards the White (9) and East
    /// pungs — its last-completed dragon pung (the liability trigger
    /// for a self-drawn win; never read on a ron, FR-N2). East is
    /// also ron-eligible on the White (the hand would already be
    /// complete) — the pung is the chosen claim. East (the three
    /// claimed pungs plus 1m, 2m, 3m, 5s, 5s — 14 tiles) is in turn
    /// on the claim and must discard (step 10).
    fn drive_to_great_dragons_third_claim(
        rules: Ruleset,
        wall: [TileId; 144],
    ) -> (Engine, Vec<Event>) {
        let mut setup = labeled_setup();
        setup.rules = rules;
        setup.wall = wall;
        let (mut engine, mut events) = Engine::begin_hand(setup).expect("a valid setup");
        let red: TileKind = "Red".parse().expect("a tile name");
        let green: TileKind = "Green".parse().expect("a tile name");
        let white: TileKind = "White".parse().expect("a tile name");
        let three_d: TileKind = "3d".parse().expect("a tile name");

        // Step 2: East (the dealer) discards the E; unclaimable.
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: "E".parse().expect("a tile name"),
                })
                .expect("the discard is legal in turn"),
        );
        // Step 3: South draws (53) and discards the Red; East pungs
        // (its only claim — no seat is ron-eligible on the Red).
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::South,
                    tile: red,
                })
                .expect("the discard is legal in turn"),
        );
        events.extend(
            engine
                .apply(Command::Pung { by: Seat::East })
                .expect("the pung is eligible"),
        );
        // Step 4: East's claim turn — discards the S; unclaimable.
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: "S".parse().expect("a tile name"),
                })
                .expect("the claim-turn discard is legal"),
        );
        // Step 5: South draws (54) and discards the Green; East
        // pungs.
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::South,
                    tile: green,
                })
                .expect("the discard is legal in turn"),
        );
        events.extend(
            engine
                .apply(Command::Pung { by: Seat::East })
                .expect("the pung is eligible"),
        );
        // Step 6: East's claim turn — discards the W; unclaimable.
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::East,
                    tile: "W".parse().expect("a tile name"),
                })
                .expect("the claim-turn discard is legal"),
        );
        // Step 7: South draws (55) and discards the 3d;
        // unclaimable.
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::South,
                    tile: three_d,
                })
                .expect("the discard is legal in turn"),
        );
        // Step 8: West draws (56: a 6s) and discards it;
        // unclaimable.
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::West,
                    tile: "6s".parse().expect("a tile name"),
                })
                .expect("the discard is legal in turn"),
        );
        // Step 9: North draws (57: a 6s) and discards the White;
        // East pungs.
        events.extend(
            engine
                .apply(Command::Discard {
                    by: Seat::North,
                    tile: white,
                })
                .expect("the discard is legal in turn"),
        );
        events.extend(
            engine
                .apply(Command::Pung { by: Seat::East })
                .expect("the pung is eligible"),
        );

        let state = engine.state();
        assert_eq!(
            state.players[Seat::East.index()].hand,
            hand_of(&["1m", "2m", "3m", "5s", "5s"]),
            "East: the concealed part (the claimed tiles sit in the pungs)"
        );
        assert_eq!(state.players[Seat::East.index()].melds.len(), 3);
        (engine, events)
    }

    /// T4.3.1 (FR-N2, FR-K3): liability never applies to a ron — the
    /// great-dragons line under [`RonPayer::DiscarderAll`]. East
    /// pungs all three dragons from discards (the Red and the Green
    /// from South, the White from North), so the great-dragons
    /// liability trigger exists in the hand shape: a self-drawn win
    /// of this hand would redirect the payout to North, the discarder
    /// of the last-completed (claimed) dragon pung — the sibling test
    /// pins exactly that. On a ron the trigger is never read (FR-N2:
    /// "on a ron the discarder still pays"): South, the discarder,
    /// pays the full amount and North pays nothing.
    #[test]
    fn a_great_dragons_ron_pays_the_discarder_and_never_the_liable_seat() {
        let (mut engine, mut _events) = drive_to_great_dragons_third_claim(
            Ruleset::default(),
            swapped_wall(&GREAT_DRAGONS_FIXTURE),
        );
        let five_s: TileKind = "5s".parse().expect("a tile name");
        // Step 10: East's claim turn — discards the 5s; unclaimable
        // (no seat holds a second 5s; no left seat can chow it; no
        // seat wins on it).
        events_extend(&mut engine, &mut _events, Seat::East, five_s);
        // Step 11: South draws (58: a 6s) and discards the 5s; East
        // is the only ron-eligible seat.
        events_extend(&mut engine, &mut _events, Seat::South, five_s);
        let events = engine
            .apply(Command::Win { by: Seat::East })
            .expect("the ron is legal");
        assert_eq!(
            events.len(),
            1,
            "the ron resolves at the discard's step (D7): one `Terminal`"
        );
        assert_eq!(events[0].seq, 11, "the ron is step 11");
        let outcome = terminal_win(&engine);
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the ron is a win")
        };
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::East);
        // Great dragons (8) + no flowers (1) = 9 faan: 512 points =
        // 2048 quarter units.
        assert_eq!(winners[0].total, 9, "items: {:?}", winners[0].items);
        assert_eq!(winners[0].points, Points::new(2048));
        assert_eq!(
            winners[0].items.len(),
            2,
            "exactly the great dragons and the no-flowers fan: {:?}",
            winners[0].items
        );
        assert!(winners[0].items.contains(&(FanName::GreatDragons, 8)));
        assert!(winners[0].items.contains(&(FanName::NoFlowers, 1)));
        // FR-N2: the discarder (South) pays in full (DiscarderAll) —
        // North, the would-be liable seat, pays nothing.
        assert_eq!(
            *transfers,
            [
                Points::new(2048),
                Points::new(-2048),
                Points::new(0),
                Points::new(0),
            ],
            "the discarder pays the full ron; the liability seat pays nothing"
        );
        // The provenance the liability would read on a tsumo: the
        // three claimed dragon pungs in completion order — the White
        // (from North) last.
        let state = engine.state();
        assert_eq!(
            state.players[Seat::East.index()].melds,
            vec![
                Meld {
                    kind: MeldKind::Pung,
                    tile: "Red".parse().expect("a tile name"),
                    source: Some(Seat::South),
                },
                Meld {
                    kind: MeldKind::Pung,
                    tile: "Green".parse().expect("a tile name"),
                    source: Some(Seat::South),
                },
                Meld {
                    kind: MeldKind::Pung,
                    tile: "White".parse().expect("a tile name"),
                    source: Some(Seat::North),
                },
            ],
            "the three claimed dragon pungs, in completion order"
        );
        let revealed = hand_to_ids(&state.players[Seat::East.index()].hand);
        assert_eq!(
            revealed,
            hand_to_ids(&hand_of(&["1m", "2m", "3m", "5s", "5s"])),
            "the concealed part plus the ron tile (the pungs sit in the melds)"
        );
        assert!(
            state.invariant_violations().is_empty(),
            "the great-dragons ron terminal is healthy: {:?}",
            state.invariant_violations()
        );
    }

    /// T4.3.1 (FR-K3, FR-S5): the same great-dragons ron line under
    /// [`RonPayer::DiscarderHalf`] — the discarder (South) pays
    /// half, the other two (West and North) a quarter each, and the
    /// winner receives the full amount. North's quarter is the
    /// normal split, not a liability payment (FR-N2): the liability
    /// pattern is enabled in the default ruleset and the trigger
    /// exists (the claimed White pung), but on a ron the liability
    /// is never read.
    #[test]
    fn a_great_dragons_ron_under_discarder_half_splits_half_and_quarters() {
        let rules = Ruleset {
            ron_payer: RonPayer::DiscarderHalf,
            ..Default::default()
        };
        let (mut engine, mut _events) =
            drive_to_great_dragons_third_claim(rules, swapped_wall(&GREAT_DRAGONS_FIXTURE));
        let five_s: TileKind = "5s".parse().expect("a tile name");
        // Steps 10 and 11: the same unclaimed 5s line as the
        // DiscarderAll sibling.
        events_extend(&mut engine, &mut _events, Seat::East, five_s);
        events_extend(&mut engine, &mut _events, Seat::South, five_s);
        let events = engine
            .apply(Command::Win { by: Seat::East })
            .expect("the ron is legal");
        assert_eq!(
            events.len(),
            1,
            "the ron resolves at the discard's step (D7)"
        );
        assert_eq!(events[0].seq, 11, "the ron is step 11");
        let outcome = terminal_win(&engine);
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the ron is a win")
        };
        // 9 faan = 512 points = 2048 quarter units — the points are
        // the full hand value in either payer mode; South −1024
        // (half), West and North −512 (a quarter) each, zero-sum.
        assert_eq!(winners[0].points, Points::new(2048));
        assert_eq!(
            *transfers,
            [
                Points::new(2048),
                Points::new(-1024),
                Points::new(-512),
                Points::new(-512),
            ],
            "the discarder pays half, the other two a quarter each"
        );
        assert!(
            engine.state().invariant_violations().is_empty(),
            "the DiscarderHalf great-dragons ron terminal is healthy: {:?}",
            engine.state().invariant_violations()
        );
    }

    /// T4.3.1 (FR-N2): the complement pin — the liability path fires
    /// when it should. The same great-dragons line taken to a
    /// self-drawn win: East discards the 3m (step 10), South, West,
    /// and North discard the 9d/6s/6s they drew (steps 11-13), and
    /// East draws the 3m (step 14, position 61 — the fixture's extra
    /// swap) and tsumos. All three dragon pungs were claimed, and
    /// the last-completed (the White, from North) was claimed from a
    /// discard, so the great-dragons liability redirects the whole
    /// tsumo payout to North: East +6144, South and West released to
    /// 0, North −6144 (a plain tsumo split would be
    /// `[3072, −1024, −1024, −1024]`).
    #[test]
    fn a_great_dragons_tsumo_redirects_the_payout_to_the_dragon_claimant() {
        let mut swaps = GREAT_DRAGONS_FIXTURE.to_vec();
        swaps.push((61, 83)); // 61's 7s → 3m (83's 3m leaves a 7s)
        let (mut engine, mut _events) =
            drive_to_great_dragons_third_claim(Ruleset::default(), swapped_wall(&swaps));
        // Step 10: East's claim turn — discards the 3m; unclaimable.
        events_extend(
            &mut engine,
            &mut _events,
            Seat::East,
            "3m".parse().expect("a tile name"),
        );
        // Step 11: South draws (58) and discards the 9d it drew at
        // step 3; unclaimable.
        events_extend(
            &mut engine,
            &mut _events,
            Seat::South,
            "9d".parse().expect("a tile name"),
        );
        // Step 12: West draws (59) and discards the 6s; unclaimable.
        events_extend(
            &mut engine,
            &mut _events,
            Seat::West,
            "6s".parse().expect("a tile name"),
        );
        // Step 13: North draws (60) and discards the 6s;
        // unclaimable.
        events_extend(
            &mut engine,
            &mut _events,
            Seat::North,
            "6s".parse().expect("a tile name"),
        );
        // Step 14: East draws (61: the 3m) and tsumos.
        let events = engine
            .apply(Command::Tsumo { by: Seat::East })
            .expect("the tsumo is legal");
        assert_eq!(events.len(), 1, "the tsumo is one `Terminal` at step 14");
        assert_eq!(events[0].seq, 14, "the tsumo is step 14");
        let outcome = terminal_win(&engine);
        let Outcome::Win { winners, transfers } = outcome else {
            panic!("the tsumo is a win")
        };
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].winner, Seat::East);
        // Great dragons (8) + no flowers (1) + self-drawn (1) = 10
        // faan: 1024 points = 4096 quarter units.
        assert_eq!(winners[0].total, 10, "items: {:?}", winners[0].items);
        assert_eq!(winners[0].points, Points::new(4096));
        assert_eq!(
            winners[0].items.len(),
            3,
            "exactly the great dragons, no flowers, and the self-pick: {:?}",
            winners[0].items
        );
        assert!(winners[0].items.contains(&(FanName::GreatDragons, 8)));
        assert!(winners[0].items.contains(&(FanName::NoFlowers, 1)));
        assert!(winners[0].items.contains(&(FanName::SelfPick, 1)));
        // The tsumo split (half from each loser: 2048 each) is
        // redirected to the liable seat — North, the discarder of
        // the White (the last-completed dragon pung): East +3×2048 =
        // +6144, South and West 0, North −6144.
        assert_eq!(
            *transfers,
            [
                Points::new(6144),
                Points::new(0),
                Points::new(0),
                Points::new(-6144),
            ],
            "the liability redirects the whole tsumo payout to North"
        );
        assert!(
            engine.state().invariant_violations().is_empty(),
            "the great-dragons tsumo terminal is healthy: {:?}",
            engine.state().invariant_violations()
        );
    }

    /// Discard `tile` for `by` and fold the events into `events`
    /// (the great-dragons lines' single-tile steps).
    fn events_extend(engine: &mut Engine, events: &mut Vec<Event>, by: Seat, tile: TileKind) {
        events.extend(
            engine
                .apply(Command::Discard { by, tile })
                .expect("the discard is legal"),
        );
    }

    /// T4.3.1 (FR-B1): the hand-level flags reset at the next-hand
    /// boundary. The raw engine has no in-place second hand —
    /// [`Engine::begin_hand`] is the boundary (the caller owns the
    /// wall and the scores; the match layer, E5, sequences the hands)
    /// — so this is a two-hand scripted session: hand 1 is the rob
    /// line (fixture A) driven to its rob terminal, where the
    /// hand-level state is observably set (the dealer discarded, the
    /// lap incremented, the step counter ran); the remaining hand-
    /// level fields are constructed the way the engine's own setters
    /// leave them (B3a's double-kong fixture reaches
    /// `double_kong_pending` naturally, the B3b orphans-rob
    /// `concealed_rob_konger`, an exhaustion hand `pending_last_
    /// discard`) so the boundary covers every field. Hand 2 is a
    /// fresh `begin_hand`: every hand-level field is fresh.
    #[test]
    fn hand_level_flags_are_fresh_at_the_begin_hand_boundary() {
        // Hand 1: the rob line to its terminal (step 7).
        let (mut engine, _events) = drive_to_rob_claims(
            Ruleset::default(),
            &ROB_KONG_FIXTURE_A,
            "5d".parse().expect("a tile name"),
            true,
            "3d".parse().expect("a tile name"),
            "8d".parse().expect("a tile name"),
            "5d".parse().expect("a tile name"),
        );
        let _ = engine
            .apply(Command::Win { by: Seat::West })
            .expect("the rob is legal");
        // The flags the line set naturally: the dealer (East)
        // discarded at steps 2 and 6 (its river holds the 8d), the
        // lap incremented when the turn lapsed back to East at step
        // 6, and South's step-7 head draw is the last draw.
        let state = engine.state();
        assert!(matches!(state.phase, Phase::Terminal(_)));
        assert_eq!(
            state.seq, 7,
            "the rob resolves at the declaration's step (D7)"
        );
        assert!(
            state.first_dealer_discard_seen,
            "the dealer discarded (steps 2 and 6)"
        );
        assert_eq!(state.dealer_discards, 2, "claimed discards count (T4.1.1)");
        assert_eq!(state.lap, 1, "the turn lapsed back to the dealer at step 6");
        assert_eq!(state.last_draw, Some((Seat::South, TurnSource::Head)));
        assert!(
            state.passed_wins.iter().all(|set| set.is_empty()),
            "West's step-2 boat pass was cleared by the step-6 lap increment"
        );
        assert!(!state.pending_last_discard, "the live wall is not empty");
        assert!(!state.double_kong_pending);
        assert!(!state.last_tail_draw_was_kong);
        assert!(
            state.concealed_rob_konger.is_none(),
            "an added-kong rob is not a concealed-kong rob"
        );
        assert!(state.claims.is_none());
        assert!(state.rob_kong.is_none());
        // The remaining hand-level fields: constructed the way the
        // setters leave them (their natural fixtures are expensive
        // to drive here — see the test doc) so the boundary covers
        // every field.
        let five_d: TileKind = "5d".parse().expect("a tile name");
        engine.state.passed_wins[Seat::West.index()].insert(five_d);
        engine.state.double_kong_pending = true;
        engine.state.last_tail_draw_was_kong = true;
        engine.state.pending_last_discard = true;
        engine.state.concealed_rob_konger = Some(Seat::South);
        engine.state.last_kong_replacement[Seat::South.index()] = Some(five_d);
        // Hand 2 (the scripted session's next hand): a fresh
        // `begin_hand` leaves every hand-level field fresh.
        let (engine2, _events) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let state = engine2.state();
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Deal,
            },
            "the fresh hand is the dealer's deal turn"
        );
        assert_eq!(state.lap, 0);
        assert_eq!(state.seq, 1, "the deal is step 1");
        assert!(state.passed_wins.iter().all(|set| set.is_empty()));
        assert!(!state.pending_last_discard);
        assert!(!state.first_dealer_discard_seen);
        assert_eq!(state.dealer_discards, 0);
        assert!(state.last_draw.is_none(), "the deal is not a draw");
        assert!(!state.last_tail_draw_was_kong);
        assert!(state.claims.is_none());
        assert!(state.rob_kong.is_none());
        assert!(!state.double_kong_pending);
        assert!(state.concealed_rob_konger.is_none());
        assert_eq!(
            state.last_kong_replacement,
            [None, None, None, None],
            "no provenance survives the boundary"
        );
        assert!(
            state.invariant_violations().is_empty(),
            "the fresh hand is healthy: {:?}",
            state.invariant_violations()
        );
    }

    // ------------------------------------------------------------------
    // T5.2.1 part 1 (FR-C9): legal_commands — the read-only, per-
    // phase projection of the command space (the UI enablement
    // query).
    // ------------------------------------------------------------------

    /// FR-C9: the in-turn (deal) seat sees every discard (one per
    /// copy, canonical kind order), a concealed kong per
    /// four-of-a-kind (kind order), no tsumo for a non-winning
    /// hand; the other seats see nothing. The query is a pure read:
    /// repeated calls agree and leave the state untouched.
    #[test]
    fn legal_commands_in_turn_lists_discards_and_kongs_in_order() {
        let (engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        // The labeled-wall deal: East 1d×4, 5d×4, 9d×4, 4s, 5s —
        // three four-of-a-kinds, a non-winning 14-tile hand.
        assert!(matches!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Deal
            }
        ));

        let one_d: TileKind = "1d".parse().expect("a tile name");
        let five_d: TileKind = "5d".parse().expect("a tile name");
        let nine_d: TileKind = "9d".parse().expect("a tile name");
        let four_s: TileKind = "4s".parse().expect("a tile name");
        let five_s: TileKind = "5s".parse().expect("a tile name");

        let before = engine.state().clone();
        for _ in 0..2 {
            // Discards in canonical kind order (one per copy), then
            // the concealed kongs (kind order); no tsumo (the hand
            // is not a winning shape) and no kongs of other kinds.
            assert_eq!(
                engine.legal_commands(Seat::East),
                vec![
                    Command::Discard {
                        by: Seat::East,
                        tile: one_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: one_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: one_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: one_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: five_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: five_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: five_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: five_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: nine_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: nine_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: nine_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: nine_d
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: four_s
                    },
                    Command::Discard {
                        by: Seat::East,
                        tile: five_s
                    },
                    Command::Kong {
                        by: Seat::East,
                        kind: KongKind::Concealed,
                        tile: one_d,
                    },
                    Command::Kong {
                        by: Seat::East,
                        kind: KongKind::Concealed,
                        tile: five_d,
                    },
                    Command::Kong {
                        by: Seat::East,
                        kind: KongKind::Concealed,
                        tile: nine_d,
                    },
                ]
            );
        }
        // A pure read: the state is untouched.
        assert_eq!(
            *engine.state(),
            before,
            "the query must not mutate the state"
        );
        // The non-in-turn seats see nothing in turn.
        for seat in [Seat::South, Seat::West, Seat::North] {
            assert!(engine.legal_commands(seat).is_empty());
        }
    }

    /// FR-C9: a tsumo-eligible in-turn seat (the canonical T3.2.3
    /// fixture after one go-round) sees its 14 discards (canonical
    /// kind order) plus the `Tsumo`, last.
    #[test]
    fn legal_commands_in_turn_on_a_winning_hand_includes_tsumo_last() {
        let wall = swapped_wall(&[
            (1, 108),
            (2, 109),
            (3, 110),
            (16, 40),
            (17, 44),
            (18, 72),
            (19, 76),
            (32, 80),
            (33, 57),
            (34, 124),
            (35, 125),
            (48, 143),
            (52, 126),
        ]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        setup.round_wind = Honor::South;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        // One full go-round of no-claim discards: East's 14th tile
        // (the 6s at head position 56) completes the pair — a
        // 4-fan tsumo.
        drive_discards(&mut engine, 4);
        assert!(matches!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Head
            }
        ));

        let two_s: TileKind = "2s".parse().expect("a tile name");
        let three_s: TileKind = "3s".parse().expect("a tile name");
        let four_s: TileKind = "4s".parse().expect("a tile name");
        let six_s: TileKind = "6s".parse().expect("a tile name");
        let one_m: TileKind = "1m".parse().expect("a tile name");
        let two_m: TileKind = "2m".parse().expect("a tile name");
        let three_m: TileKind = "3m".parse().expect("a tile name");
        let east_h: TileKind = "E".parse().expect("a tile name");
        let red: TileKind = "Red".parse().expect("a tile name");

        assert_eq!(
            engine.legal_commands(Seat::East),
            vec![
                Command::Discard {
                    by: Seat::East,
                    tile: two_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: three_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: four_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: six_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: six_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: one_m
                },
                Command::Discard {
                    by: Seat::East,
                    tile: two_m
                },
                Command::Discard {
                    by: Seat::East,
                    tile: three_m
                },
                Command::Discard {
                    by: Seat::East,
                    tile: east_h
                },
                Command::Discard {
                    by: Seat::East,
                    tile: east_h
                },
                Command::Discard {
                    by: Seat::East,
                    tile: east_h
                },
                Command::Discard {
                    by: Seat::East,
                    tile: red
                },
                Command::Discard {
                    by: Seat::East,
                    tile: red
                },
                Command::Discard {
                    by: Seat::East,
                    tile: red
                },
                Command::Tsumo { by: Seat::East },
            ]
        );
        for seat in [Seat::South, Seat::West, Seat::North] {
            assert!(engine.legal_commands(seat).is_empty());
        }
    }

    /// FR-C9: a claimed turn (FR-C8, D5) — exactly the concealed-
    /// hand discards, no kongs, no tsumo; the other seats see
    /// nothing.
    #[test]
    fn legal_commands_on_a_claimed_turn_lists_discards_only() {
        let wall = swapped_wall(&[(2, 4), (3, 5)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        // East's first discard is the 1d; South pungs it (the pair).
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("a legal discard");
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));
        // The claimant's claims: the pung and the pass (the FR-P2
        // order — no win, kong, or chow is eligible for South).
        assert_eq!(
            engine.legal_commands(Seat::South),
            vec![
                Command::Pung { by: Seat::South },
                Command::Pass { by: Seat::South },
            ]
        );
        engine
            .apply(Command::Pung { by: Seat::South })
            .expect("the pung is eligible");
        assert!(matches!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Claim
            }
        ));

        let two_d: TileKind = "2d".parse().expect("a tile name");
        let six_d: TileKind = "6d".parse().expect("a tile name");
        let one_s: TileKind = "1s".parse().expect("a tile name");
        let four_s: TileKind = "4s".parse().expect("a tile name");
        // South's 11: 2d×2, 6d×4, 1s×4, 4s — discards only (the
        // claimed turn may not kong or tsumo).
        assert_eq!(
            engine.legal_commands(Seat::South),
            vec![
                Command::Discard {
                    by: Seat::South,
                    tile: two_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: two_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: six_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: six_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: six_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: six_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: one_s
                },
                Command::Discard {
                    by: Seat::South,
                    tile: one_s
                },
                Command::Discard {
                    by: Seat::South,
                    tile: one_s
                },
                Command::Discard {
                    by: Seat::South,
                    tile: one_s
                },
                Command::Discard {
                    by: Seat::South,
                    tile: four_s
                },
            ]
        );
        assert!(engine.legal_commands(Seat::East).is_empty());
    }

    /// FR-C9: the claims-open projection — the stored per-seat
    /// records in the FR-P2 order (win, kong, pung, chow runs,
    /// pass), the boat-blocked winner and the ineligible seats
    /// empty, and the answered seat empty once it has passed.
    #[test]
    fn legal_commands_in_claims_projects_the_stored_records() {
        // The ron fixture + a 1d for West: South wins on the 1d and
        // passes the first one (recording the kind for the boat
        // rule); West then discards the same 1d in the lap.
        let mut wall = swapped_wall(&RON_FIXTURE);
        wall.swap(3, 9);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");
        let two_d: TileKind = "2d".parse().expect("a tile name");
        let three_d: TileKind = "3d".parse().expect("a tile name");
        let four_d: TileKind = "4d".parse().expect("a tile name");
        let five_d: TileKind = "5d".parse().expect("a tile name");
        let six_d: TileKind = "6d".parse().expect("a tile name");
        let nine_d: TileKind = "9d".parse().expect("a tile name");
        let five_s: TileKind = "5s".parse().expect("a tile name");
        let south_h: TileKind = "S".parse().expect("a tile name");
        let red: TileKind = "Red".parse().expect("a tile name");

        // East's first discard: the 1d — South would win (3 faan,
        // the minimum) and may chow (the 2d and 3d in hand).
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("a legal discard");
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));
        let before = engine.state().clone();
        assert_eq!(
            engine.legal_commands(Seat::South),
            vec![
                Command::Win { by: Seat::South },
                Command::Chow {
                    by: Seat::South,
                    run: [one_d, two_d, three_d],
                },
                Command::Pass { by: Seat::South },
            ]
        );
        for seat in [Seat::East, Seat::West, Seat::North] {
            assert!(
                engine.legal_commands(seat).is_empty(),
                "{seat:?} is not eligible for the 1d"
            );
        }
        // A pure read, even mid-claims: the state is untouched.
        assert_eq!(
            *engine.state(),
            before,
            "the query must not mutate the state"
        );
        // South passes (the boat rule records the 1d). South was the
        // only eligible seat, so the phase resolves: the discard
        // stands and the turn (with the draw) goes to South — the
        // seat after the discarder. (The answered-seat-holds-
        // nothing projection is asserted in the rob-kong test, where
        // the phase stays open for the other seats.)
        engine
            .apply(Command::Pass { by: Seat::South })
            .expect("a legal pass");
        assert!(matches!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Head
            }
        ));
        // The draw is the 5s at head position 53: South's 14 — the
        // 1d wait is intact, so the 5s discard is legal (and keeps
        // the wait for the boat rule below). Discards only (no
        // winning shape, no four-of-a-kind, no exposed melds).
        assert_eq!(
            engine.legal_commands(Seat::South),
            vec![
                Command::Discard {
                    by: Seat::South,
                    tile: two_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: three_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: four_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: six_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: nine_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: nine_d
                },
                Command::Discard {
                    by: Seat::South,
                    tile: five_s
                },
                Command::Discard {
                    by: Seat::South,
                    tile: south_h
                },
                Command::Discard {
                    by: Seat::South,
                    tile: south_h
                },
                Command::Discard {
                    by: Seat::South,
                    tile: south_h
                },
                Command::Discard {
                    by: Seat::South,
                    tile: red
                },
                Command::Discard {
                    by: Seat::South,
                    tile: red
                },
                Command::Discard {
                    by: Seat::South,
                    tile: red
                },
            ]
        );
        // The game continues: South discards its drawn 5s (keeping
        // the 1d wait); North's chow claim on it is passed.
        let mut events = engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: five_s,
            })
            .expect("a legal discard");
        pass_through_claims(&mut engine, &mut events);
        assert_eq!(in_turn(&engine), Seat::West);
        // West's repeat 1d (same lap): East may pung (the pair —
        // one of its 1d went to West, so no kong); South's would-be
        // ron is boat-blocked (the kind was passed on earlier in the
        // lap); the discarder and the ineligible seats hold nothing.
        engine
            .apply(Command::Discard {
                by: Seat::West,
                tile: one_d,
            })
            .expect("a legal discard");
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));
        assert_eq!(
            engine.legal_commands(Seat::East),
            vec![
                Command::Pung { by: Seat::East },
                Command::Pass { by: Seat::East },
            ]
        );
        assert!(
            engine.legal_commands(Seat::South).is_empty(),
            "the boat-blocked winner projects to nothing"
        );
        for seat in [Seat::West, Seat::North] {
            assert!(
                engine.legal_commands(seat).is_empty(),
                "{seat:?} is not eligible for the repeat 1d"
            );
        }
        // East passes: the answered seat is empty, and the phase
        // resolves (the discard stands — North draws).
        engine
            .apply(Command::Pass { by: Seat::East })
            .expect("a legal pass");
        assert!(engine.legal_commands(Seat::East).is_empty());
        assert!(matches!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::North,
                source: TurnSource::Head
            }
        ));
    }

    /// FR-C9: the in-turn kongs — a concealed four-of-a-kind and an
    /// added kong (an exposed pung with the fourth copy in hand) are
    /// offered in the documented order (concealed kongs first, then
    /// added kongs, each in kind order); the rob-kong phase offers
    /// the non-konger seats the pass alone (no rob eligibility here)
    /// and the konger nothing; the pass-all forms the kong and
    /// returns the turn to the konger on a tail turn.
    #[test]
    fn legal_commands_offers_kongs_and_projects_the_rob_phase() {
        // East: 1d×4, 4s×3, 5d×4, 6s, 9d, 5s (the 4s swapped out of
        // the other seats' deals; the 6s from the wall — the 9d it
        // displaces settles at head position 56). North keeps the
        // fourth 4s.
        let wall = swapped_wall(&[(33, 49), (34, 50), (35, 56)]);
        let mut setup = labeled_setup();
        setup.wall = wall;
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let state = engine.state();
        assert_eq!(
            state.players[0].hand,
            hand_of(&[
                "1d", "1d", "1d", "1d", "4s", "4s", "4s", "5d", "5d", "5d", "5d", "6s", "9d", "5s",
            ])
        );
        assert_eq!(
            state.players[3].hand,
            hand_of(&[
                "4d", "4d", "4d", "4d", "8d", "8d", "8d", "8d", "3s", "3s", "3s", "3s", "4s",
            ])
        );

        let one_d: TileKind = "1d".parse().expect("a tile name");
        let four_s: TileKind = "4s".parse().expect("a tile name");
        let five_d: TileKind = "5d".parse().expect("a tile name");
        let nine_d: TileKind = "9d".parse().expect("a tile name");
        let five_s: TileKind = "5s".parse().expect("a tile name");
        let six_s: TileKind = "6s".parse().expect("a tile name");

        // The deal turn: every discard (kind order), the concealed
        // kongs (1d, 5d), no tsumo (not a winning shape).
        assert_eq!(
            engine.legal_commands(Seat::East),
            vec![
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: nine_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: four_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: four_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: four_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: six_s
                },
                Command::Kong {
                    by: Seat::East,
                    kind: KongKind::Concealed,
                    tile: one_d,
                },
                Command::Kong {
                    by: Seat::East,
                    kind: KongKind::Concealed,
                    tile: five_d,
                },
            ]
        );

        // East discards the 1d (unclaimable); the go-round: South
        // the 2d, West the 3d (both unclaimable); North discards
        // the 4s — East may kong (the triplet), pung (the pair), or
        // chow the 4s-5s-6s run (the 5s and 6s in hand), in the
        // FR-P2 order.
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("a legal discard");
        drive_discards(&mut engine, 2);
        engine
            .apply(Command::Discard {
                by: Seat::North,
                tile: four_s,
            })
            .expect("a legal discard");
        assert!(matches!(engine.state().phase, Phase::ClaimsOpen { .. }));
        assert_eq!(
            engine.legal_commands(Seat::East),
            vec![
                Command::Kong {
                    by: Seat::East,
                    kind: KongKind::Open,
                    tile: four_s,
                },
                Command::Pung { by: Seat::East },
                Command::Chow {
                    by: Seat::East,
                    run: [four_s, five_s, six_s],
                },
                Command::Pass { by: Seat::East },
            ]
        );
        for seat in [Seat::South, Seat::West, Seat::North] {
            assert!(
                engine.legal_commands(seat).is_empty(),
                "{seat:?} is not eligible for the 4s"
            );
        }

        // East pungs the 4s (keeping the fourth copy): the claimed
        // turn — discards only.
        engine
            .apply(Command::Pung { by: Seat::East })
            .expect("the pung is eligible");
        assert_eq!(
            engine.legal_commands(Seat::East),
            vec![
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: nine_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: four_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: six_s
                },
            ]
        );
        // East discards the 1d (keeping the fourth 4s); the go-round
        // is unclaimable (South 2d, West 3d, North 4d) and East
        // draws the 6s — now in turn with an exposed 4s pung and
        // the fourth copy in hand.
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: one_d,
            })
            .expect("a legal discard");
        drive_discards(&mut engine, 3);
        assert!(matches!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Head
            }
        ));
        assert_eq!(
            engine.state().players[0].hand,
            hand_of(&[
                "1d", "1d", "4s", "5d", "5d", "5d", "5d", "6s", "6s", "9d", "5s",
            ])
        );
        // The in-turn kongs: the concealed 5d four first, then the
        // added 4s kong (the exposed pung + the fourth copy); no
        // tsumo (not a winning shape).
        assert_eq!(
            engine.legal_commands(Seat::East),
            vec![
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: nine_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: four_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: six_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: six_s
                },
                Command::Kong {
                    by: Seat::East,
                    kind: KongKind::Concealed,
                    tile: five_d,
                },
                Command::Kong {
                    by: Seat::East,
                    kind: KongKind::Added,
                    tile: four_s,
                },
            ]
        );

        // East declares the added kong: the rob-kong phase opens.
        engine
            .apply(Command::Kong {
                by: Seat::East,
                kind: KongKind::Added,
                tile: four_s,
            })
            .expect("the added kong is legal in turn");
        assert!(matches!(
            engine.state().phase,
            Phase::RobKongClaims {
                konger: Seat::East,
                ..
            }
        ));
        // The konger holds nothing (it declared the kong); the
        // other three seats hold the pass alone (no seat is eligible
        // to rob — no orphans shape).
        assert!(engine.legal_commands(Seat::East).is_empty());
        for seat in [Seat::South, Seat::West, Seat::North] {
            assert_eq!(
                engine.legal_commands(seat),
                vec![Command::Pass { by: seat }]
            );
        }
        // The passes: an answered seat holds nothing; the pass-all
        // forms the kong (the pung upgrades) and returns the turn to
        // the konger on a tail turn (the tail chain exposes the
        // dead wall's 8 flowers, then the White settles the
        // replacement).
        for seat in [Seat::South, Seat::West, Seat::North] {
            engine
                .apply(Command::Pass { by: seat })
                .expect("a legal pass in the rob-kong phase");
            assert!(
                engine.legal_commands(seat).is_empty(),
                "the answered seat holds nothing"
            );
        }
        let state = engine.state();
        assert!(matches!(
            state.phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Tail
            }
        ));
        assert_eq!(state.players[0].flowers.len(), 8);
        let white: TileKind = "White".parse().expect("a tile name");
        assert_eq!(
            state.players[0].hand,
            hand_of(&[
                "1d", "1d", "5d", "5d", "5d", "5d", "6s", "6s", "9d", "5s", "White",
            ])
        );
        // The tail turn: discards plus the concealed 5d kong (the
        // 4s is now a kong, not a pung — no added kong); no tsumo.
        assert_eq!(
            engine.legal_commands(Seat::East),
            vec![
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: one_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: nine_d
                },
                Command::Discard {
                    by: Seat::East,
                    tile: five_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: six_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: six_s
                },
                Command::Discard {
                    by: Seat::East,
                    tile: white
                },
                Command::Kong {
                    by: Seat::East,
                    kind: KongKind::Concealed,
                    tile: five_d,
                },
            ]
        );
    }

    /// FR-C9: the terminal phase — nothing is legal for any seat.
    #[test]
    fn legal_commands_is_empty_in_the_terminal_phase() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        drive_until_terminal(&mut engine);
        assert!(matches!(
            engine.state().phase,
            Phase::Terminal(Outcome::Draw)
        ));
        for seat in [Seat::East, Seat::South, Seat::West, Seat::North] {
            assert!(
                engine.legal_commands(seat).is_empty(),
                "{seat:?}: nothing is legal after the hand ends"
            );
        }
    }

    // ------------------------------------------------------------------
    // T5.2.1 part 2 — `tenpai` (FR-C9)
    // ------------------------------------------------------------------

    /// The head-draw slots that deal into `seat` under the FR-D1
    /// layout (dealer East — the `labeled_setup` dealer): three
    /// four-tile packet rounds in seat order, then the five-tile jump
    /// block (the dealer's 14th tile is its final jump tile).
    fn deal_slots(seat: Seat) -> Vec<usize> {
        let offset = seat.index();
        let mut slots: Vec<usize> = (0..3)
            .flat_map(|round| {
                let base = (offset + 4 * round) * 4;
                base..base + 4
            })
            .collect();
        slots.push(48 + offset);
        if seat == Seat::East {
            slots.push(52);
        }
        slots
    }

    /// A valid 144-tile wall dealing the four given hands (East — the
    /// 14-tile dealer — then South, West, North in seat order) into
    /// their FR-D1 deal slots: each tile takes the next unused
    /// canonical ID of its kind, and the remaining 91 tiles fill
    /// positions 53–143 in ascending ID order. The result is an exact
    /// permutation (`Wall::new` accepts it), the deal zone (0–52)
    /// holds no flowers (the flower IDs are 136–143 and sort to the
    /// end of the dead zone), and the live stream (53–129) is
    /// flower-free.
    fn wall_dealing_hands(
        east: &[&str],
        south: &[&str],
        west: &[&str],
        north: &[&str],
    ) -> [TileId; 144] {
        let mut wall = [TileId(0); 144];
        let mut used = [false; 144];
        for (seat, names) in [
            (Seat::East, east),
            (Seat::South, south),
            (Seat::West, west),
            (Seat::North, north),
        ] {
            let slots = deal_slots(seat);
            assert_eq!(slots.len(), names.len(), "one tile per deal slot");
            for (slot, name) in slots.iter().zip(names) {
                let kind: TileKind = name
                    .parse()
                    .unwrap_or_else(|e| panic!("test tile name {name:?}: {e}"));
                let base = kind_index(kind) * 4;
                let id = (0..4)
                    .find(|i| !used[base + i])
                    .unwrap_or_else(|| panic!("the test hands need a fifth {name}"));
                used[base + id] = true;
                wall[*slot] = TileId(base as u16 + id as u16);
            }
        }
        let mut rest: Vec<TileId> = (0..144u16)
            .filter(|id| !used[*id as usize])
            .map(TileId)
            .collect();
        assert_eq!(rest.len(), 91, "the 53 deal tiles leave 91 for the wall");
        rest.sort();
        wall[53..].copy_from_slice(&rest);
        wall
    }

    /// `begin_hand` on the dealing setup, pinning the fixture: the
    /// four dealt hands match the crafted ones exactly (in seat
    /// order), no flower is in the deal, and East is in turn on the
    /// deal (FR-D3) — the non-dealer seats sit at 13 tiles, off turn,
    /// which is exactly `tenpai`'s domain.
    fn begin_dealing(east: &[&str], south: &[&str], west: &[&str], north: &[&str]) -> Engine {
        let mut setup = labeled_setup();
        setup.wall = wall_dealing_hands(east, south, west, north);
        let (engine, _) = Engine::begin_hand(setup).expect("the crafted wall is a valid setup");
        let hands = [hand_of(east), hand_of(south), hand_of(west), hand_of(north)];
        for (player, hand) in engine.state().players.iter().zip(&hands) {
            assert_eq!(&player.hand, hand, "the deal places the crafted hand");
        }
        assert!(
            engine.state().players.iter().all(|p| p.flowers.is_empty()),
            "no flower in the deal"
        );
        assert_eq!(
            engine.state().phase,
            Phase::InTurn {
                seat: Seat::East,
                source: TurnSource::Deal
            }
        );
        engine
    }

    /// Parsed tile kinds (test expected-value shorthand).
    fn kinds(names: &[&str]) -> Vec<TileKind> {
        names
            .iter()
            .map(|name| name.parse().expect("a tile name"))
            .collect()
    }

    /// T5.2.1 part 2 (1): a plain two-sided wait — South's 13-tile
    /// hand 123456d 789m 45s 99m waits exactly on the 3s and the 6s
    /// (completing 345s / 456s). Each completion is [AllChows,
    /// SelfPick, ConcealedHand, NoFlowers] = 4 faan ≥ the default
    /// min_fan 3, and no other kind completes the shape — the exact
    /// wait set, in canonical kind order.
    #[test]
    fn tenpai_lists_the_exact_plain_wait_set() {
        let engine = begin_dealing(
            &[
                "1d", "1d", "2d", "2d", "3d", "3d", "4d", "4d", "5d", "5d", "6s", "7s", "8s", "9s",
            ],
            &[
                "1d", "2d", "3d", "4d", "5d", "6d", "7m", "8m", "9m", "4s", "5s", "9m", "9m",
            ],
            &[
                "6d", "7d", "8d", "9d", "1s", "2s", "3s", "4s", "5s", "6s", "7s", "8s", "9s",
            ],
            &[
                "1d", "2d", "3d", "4d", "5d", "6d", "1m", "2m", "3m", "4m", "5m", "6m", "7m",
            ],
        );
        assert_eq!(
            engine.tenpai(Seat::South),
            kinds(&["3s", "6s"]),
            "the exact two-sided wait set"
        );
    }

    /// T5.2.1 part 2: `tenpai` is a pure read and deterministic — on
    /// the plain-wait scenario, two calls are byte-identical, the
    /// engine state is unchanged, and the result is in canonical kind
    /// order (NFR-1: no hash iteration reaches the result).
    #[test]
    fn tenpai_is_read_only_and_in_canonical_order() {
        let engine = begin_dealing(
            &[
                "1d", "1d", "2d", "2d", "3d", "3d", "4d", "4d", "5d", "5d", "6s", "7s", "8s", "9s",
            ],
            &[
                "1d", "2d", "3d", "4d", "5d", "6d", "7m", "8m", "9m", "4s", "5s", "9m", "9m",
            ],
            &[
                "6d", "7d", "8d", "9d", "1s", "2s", "3s", "4s", "5s", "6s", "7s", "8s", "9s",
            ],
            &[
                "1d", "2d", "3d", "4d", "5d", "6d", "1m", "2m", "3m", "4m", "5m", "6m", "7m",
            ],
        );
        let before = engine.state().clone();
        let first = engine.tenpai(Seat::South);
        let second = engine.tenpai(Seat::South);
        assert_eq!(first, second, "byte-identical on every call");
        assert_eq!(engine.state(), &before, "no state change");
        let mut sorted = first.clone();
        sorted.sort();
        assert_eq!(first, sorted, "canonical kind order");
    }

    /// T5.2.1 part 2 (2): the min-fan exclusion (spec-mandated). East
    /// (holding only West winds and above — first held kind W) is
    /// driven to discard its W; South pungs it (an off-suit wind —
    /// neither the seat wind South nor the prevailing wind East) and
    /// discards its 1m, leaving the open WWW pung + the 10-tile
    /// concealed part 123456d 78s 99m on a two-sided 6s/9s wait. The
    /// shape completes, but under the default min_fan = 3 each
    /// completion is worth exactly 2 faan — [SelfPick, NoFlowers]:
    /// the open pung kills ConcealedHand, the mixed suits kill
    /// AllChows and MixedOneSuit, and the WWW pung is neither wind
    /// nor dragon — below the minimum, so neither kind is listed.
    #[test]
    fn tenpai_excludes_shape_complete_waits_below_the_minimum_fan() {
        let mut engine = begin_dealing(
            &[
                "W", "W", "N", "N", "N", "N", "Red", "Red", "Red", "Red", "Green", "Green",
                "Green", "Green",
            ],
            &[
                "1d", "2d", "3d", "4d", "5d", "6d", "7s", "8s", "9m", "9m", "W", "W", "1m",
            ],
            &[
                "1d", "2d", "4d", "5d", "7d", "8d", "1s", "3s", "5s", "1m", "3m", "5m", "7m",
            ],
            &[
                "2d", "4d", "6d", "8d", "1s", "3s", "5s", "7s", "9s", "2m", "4m", "6m", "8m",
            ],
        );
        let west_w = kinds(&["W"])[0];
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: west_w,
            })
            .expect("East discards its first held kind, the W");
        engine
            .apply(Command::Pung { by: Seat::South })
            .expect("South pungs the W");
        let one_m = kinds(&["1m"])[0];
        engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: one_m,
            })
            .expect("the claim turn may only discard");
        assert_eq!(
            engine.state().players[1].hand,
            hand_of(&["1d", "2d", "3d", "4d", "5d", "6d", "7s", "8s", "9m", "9m"]),
            "the open WWW pung + the 10-tile concealed part"
        );
        assert!(
            matches!(
                engine.state().phase,
                Phase::InTurn {
                    seat: Seat::West,
                    ..
                }
            ),
            "West drew after South's discard"
        );
        assert!(
            engine.tenpai(Seat::South).is_empty(),
            "the 6s/9s waits are shape-complete but worth 2 faan < min_fan 3 — not listed"
        );
    }

    /// T5.2.1 part 2 (3): the Thirteen Orphans wait (spec-mandated).
    /// South holds 11 orphan singles + a pair of Green dragons (12
    /// distinct orphans, 13 tiles). Exactly one kind completes the
    /// shape: the missing orphan, the White dragon (Thirteen Orphans,
    /// 13 faan, listed). The pair kind (Green) does **not** wait: a
    /// third Green leaves two pairs and no standard shape, and the
    /// orphans shape needs exactly one pair.
    #[test]
    fn tenpai_lists_the_single_missing_orphan_wait() {
        let engine = begin_dealing(
            &[
                "2d", "2d", "3d", "3d", "4d", "4d", "5d", "5d", "6d", "6d", "7d", "7d", "8d", "8d",
            ],
            &[
                "1d", "9d", "1s", "9s", "1m", "9m", "E", "S", "W", "N", "Red", "Green", "Green",
            ],
            &[
                "2d", "3d", "4d", "5d", "6d", "7d", "8d", "1s", "2s", "3s", "4s", "5s", "6s",
            ],
            &[
                "2m", "3m", "4m", "5m", "6m", "7m", "8m", "1s", "2s", "3s", "4s", "5s", "6s",
            ],
        );
        assert_eq!(
            engine.tenpai(Seat::South),
            kinds(&["White"]),
            "only the missing orphan completes Thirteen Orphans (13 faan)"
        );
    }

    /// T5.2.1 part 2 (3, the full wait): the 13-tile hand holding all
    /// 13 orphan kinds once each waits on **every** orphan — each
    /// completion pairs up its kind for Thirteen Orphans (13 faan).
    /// The exact set, in canonical kind order.
    #[test]
    fn tenpai_lists_every_orphan_for_the_full_orphans_hand() {
        let engine = begin_dealing(
            &[
                "2d", "2d", "3d", "3d", "4d", "4d", "5d", "5d", "6d", "6d", "7d", "7d", "8d", "8d",
            ],
            &[
                "1d", "9d", "1s", "9s", "1m", "9m", "E", "S", "W", "N", "Red", "Green", "White",
            ],
            &[
                "2d", "3d", "4d", "5d", "6d", "7d", "8d", "1s", "2s", "3s", "4s", "5s", "6s",
            ],
            &[
                "2m", "3m", "4m", "5m", "6m", "7m", "8m", "1s", "2s", "3s", "4s", "5s", "6s",
            ],
        );
        assert_eq!(
            engine.tenpai(Seat::South),
            kinds(&[
                "1d", "9d", "1s", "9s", "1m", "9m", "E", "S", "W", "N", "Red", "Green", "White"
            ]),
            "all 13 orphans complete the shape"
        );
    }

    /// T5.2.1 part 2 (4): a hand with melds — East (holding only East
    /// winds and above — first held kind E) discards its E; South
    /// pungs it (the prevailing wind) and discards its 1s, leaving
    /// the open EEE pung + the 10-tile concealed part 12345678d 99d
    /// on a 3d/6d/9d wait (completing 123 345 678 / 123 456 678 /
    /// 123 456 789 + the 99 pair). Each completion is [MixedOneSuit,
    /// PrevailingWind, SelfPick, NoFlowers] = 6 faan (the open pung
    /// kills ConcealedHand and AllChows; one suit + the EEE honor
    /// scores MixedOneSuit; the EEE pung is the prevailing wind) —
    /// all three waits listed, the exact set of the concealed part.
    #[test]
    fn tenpai_lists_the_wait_set_of_the_concealed_part_with_melds() {
        let mut engine = begin_dealing(
            &[
                "E", "E", "S", "S", "S", "S", "W", "W", "W", "W", "N", "N", "N", "N",
            ],
            &[
                "1d", "2d", "3d", "4d", "5d", "6d", "7d", "8d", "9d", "9d", "E", "E", "1s",
            ],
            &[
                "1d", "2d", "4d", "5d", "7d", "8d", "1s", "3s", "5s", "1m", "3m", "5m", "7m",
            ],
            &[
                "2d", "4d", "6d", "8d", "1s", "3s", "5s", "7s", "9s", "2m", "4m", "6m", "8m",
            ],
        );
        let east_w = kinds(&["E"])[0];
        engine
            .apply(Command::Discard {
                by: Seat::East,
                tile: east_w,
            })
            .expect("East discards its first held kind, the E");
        engine
            .apply(Command::Pung { by: Seat::South })
            .expect("South pungs the E");
        let one_s = kinds(&["1s"])[0];
        engine
            .apply(Command::Discard {
                by: Seat::South,
                tile: one_s,
            })
            .expect("the claim turn may only discard");
        assert_eq!(
            engine.state().players[1].hand,
            hand_of(&["1d", "2d", "3d", "4d", "5d", "6d", "7d", "8d", "9d", "9d"]),
            "the open EEE pung + the 10-tile concealed part"
        );
        assert_eq!(
            engine.tenpai(Seat::South),
            kinds(&["3d", "6d", "9d"]),
            "the concealed part's 3d/6d/9d wait"
        );
    }

    /// T5.2.1 part 2 (5): a seven-pairs wait (the default ruleset has
    /// `seven_pairs` on). The only 13-tile seven-pairs tenpai shape
    /// is 6 pairs + 1 single (5 pairs + 3 singles plus a single only
    /// makes 6 pairs + 2 singles — not a win), so the wait set is
    /// exactly the single's kind. South holds 11d 33d 55d 11s 55s
    /// 99m + 7m: the 7m completes Seven Pairs (4 faan, inherently
    /// concealed — no ConcealedHand fan; + SelfPick + NoFlowers =
    /// 6 ≥ 3), and no other kind completes any shape (the pairs
    /// admit no standard 4-sets + pair: no three-of-a-kind, and the
    /// 7m has no chow partner among the pair ranks).
    #[test]
    fn tenpai_lists_the_seven_pairs_single_kinds() {
        let engine = begin_dealing(
            &[
                "2d", "2d", "4d", "4d", "6d", "6d", "8d", "8d", "2s", "2s", "4s", "4s", "6s", "6s",
            ],
            &[
                "1d", "1d", "3d", "3d", "5d", "5d", "1s", "1s", "5s", "5s", "9m", "9m", "7m",
            ],
            &[
                "1d", "2d", "4d", "5d", "6d", "7d", "8d", "9d", "1s", "2s", "3s", "4s", "6s",
            ],
            &[
                "3d", "7d", "1s", "7s", "8s", "2m", "3m", "5m", "6m", "8m", "9m", "E", "W",
            ],
        );
        assert_eq!(
            engine.tenpai(Seat::South),
            kinds(&["7m"]),
            "the single's kind completes Seven Pairs — the exact wait set"
        );
    }

    /// T5.2.1 part 2 (6): the 14-tile precondition — the dealer's
    /// opening hand is in turn on the deal (14 tiles), not one tile
    /// short of a completed hand: `tenpai(East)` is empty (a 14-tile
    /// seat's waits are "what I would be waiting on after discarding
    /// each tile" — clients loop the discards). The same scenario's
    /// off-turn 13-tile South is in the query's domain.
    #[test]
    fn tenpai_is_empty_for_an_in_turn_14_tile_seat() {
        let engine = begin_dealing(
            &[
                "1d", "1d", "2d", "2d", "3d", "3d", "4d", "4d", "5d", "5d", "6s", "7s", "8s", "9s",
            ],
            &[
                "1d", "2d", "3d", "4d", "5d", "6d", "7m", "8m", "9m", "4s", "5s", "9m", "9m",
            ],
            &[
                "6d", "7d", "8d", "9d", "1s", "2s", "3s", "4s", "5s", "6s", "7s", "8s", "9s",
            ],
            &[
                "1d", "2d", "3d", "4d", "5d", "6d", "1m", "2m", "3m", "4m", "5m", "6m", "7m",
            ],
        );
        assert!(
            engine.tenpai(Seat::East).is_empty(),
            "the in-turn 14-tile seat is not one tile short"
        );
        assert!(
            !engine.tenpai(Seat::South).is_empty(),
            "the off-turn 13-tile seat is in the domain"
        );
    }

    /// T5.2.1 part 2 (7): the 4-copy guard. South holds a
    /// four-of-a-kind (2d×4 — legal: an undeclared concealed kong) +
    /// the full 123456789m run. The 2d is skipped by the guard (no
    /// fifth copy exists to be drawn), and no **other** kind
    /// completes the shape — the 2d quad can at most form a pung, and
    /// its fourth copy is a dead tile in any 14-tile decomposition —
    /// so the wait set is empty. The guard is load-bearing, pinned
    /// here through the shared pipeline core: the hypothetical 2d×5
    /// completion (222 pung + 22 pair + 123 456 789) is a standard
    /// win worth exactly the 3-fan minimum ([SelfPick, ConcealedHand,
    /// NoFlowers]), so without the guard the 2d would be listed.
    #[test]
    fn tenpai_skips_a_kind_the_seat_holds_four_of() {
        let engine = begin_dealing(
            &[
                "1d", "1d", "3d", "3d", "4d", "4d", "5d", "5d", "6d", "6d", "7d", "7d", "8d", "8d",
            ],
            &[
                "2d", "2d", "2d", "2d", "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m",
            ],
            &[
                "1d", "3d", "4d", "5d", "6d", "7d", "8d", "9d", "1s", "2s", "3s", "4s", "5s",
            ],
            &[
                "2s", "3s", "4s", "5s", "6s", "7s", "8s", "9s", "1m", "2m", "3m", "4m", "5m",
            ],
        );
        assert!(
            engine.tenpai(Seat::South).is_empty(),
            "the 2d quad is guarded; no other kind completes the shape"
        );
        // The guard is load-bearing: the hypothetical 2d×5 hand is a
        // standard win at exactly the 3-fan minimum — the pipeline
        // core would list it if the guard did not skip it first.
        let mut five = hand_of(&["1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m"]);
        let two_d = kinds(&["2d"])[0];
        for _ in 0..5 {
            five.add(two_d)
                .expect("a non-flower kind is always accepted");
        }
        let completed = CompletedHand::new(five, Vec::new()).expect("14 concealed tiles, no melds");
        assert!(
            engine
                .tsumo_win_validation(&completed, Honor::South, &[], WinFlags::default(), false,)
                .is_some(),
            "the 2d×5 completion wins at min_fan — only the guard keeps it off the wait list"
        );
    }

    /// T5.2.1 part 2 (N5): the four-meld edge — a seat with four kong
    /// melds and one concealed tile (the FourKongs tenpai domain, the
    /// precondition's `expected = 13 − 3×4 = 1`) waits exactly on the
    /// pair completion: the single's kind, completing the 13-fan
    /// Four Kongs special shape. Pins the precondition arithmetic at
    /// four melds and the `FourKongs` path through the shared core.
    #[test]
    fn tenpai_with_four_kong_melds_waits_on_the_pair_completion() {
        // Any valid engine works — West's dealt hand is overwritten
        // below (the wall's validity is the harness's job, not the
        // query's).
        let mut engine = begin_dealing(
            &[
                "1d", "1d", "3d", "3d", "4d", "4d", "5d", "5d", "6d", "6d", "7d", "7d", "8d", "8d",
            ],
            &[
                "2d", "2d", "2d", "2d", "1m", "2m", "3m", "4m", "5m", "6m", "7m", "8m", "9m",
            ],
            &[
                "1d", "3d", "4d", "5d", "6d", "7d", "8d", "9d", "1s", "2s", "3s", "4s", "5s",
            ],
            &[
                "2s", "3s", "4s", "5s", "6s", "7s", "8s", "9s", "1m", "2m", "3m", "4m", "5m",
            ],
        );
        // West: four open kong melds + a single 5m (13 − 3×4 = 1
        // concealed tile — the query's domain at four melds).
        let five_m: TileKind = "5m".parse().expect("a tile name");
        let mut player = Player::new(Points::new(0));
        player.melds = [
            "1d".parse::<TileKind>().unwrap(),
            "9d".parse().unwrap(),
            "E".parse().unwrap(),
            "S".parse().unwrap(),
        ]
        .into_iter()
        .map(|tile| Meld {
            kind: MeldKind::Kong { concealed: false },
            tile,
            source: None,
        })
        .collect();
        player.hand = hand_of(&["5m"]);
        engine.state.players[Seat::West.index()] = player.clone();

        // Exactly the pair completion: two 5m make the Four Kongs
        // (13 faan ≥ min_fan); any other kind leaves a 5m+k two-tile
        // concealed part — no pair, no standard set — no win.
        assert_eq!(engine.tenpai(Seat::West), vec![five_m]);

        // The control: the same seat holding TWO concealed tiles
        // (13 − 3×4 + 1 — outside the query's domain) is not one
        // tile short of anything → empty.
        player.hand = hand_of(&["5m", "6m"]);
        engine.state.players[Seat::West.index()] = player.clone();
        assert!(engine.tenpai(Seat::West).is_empty());
    }
}
