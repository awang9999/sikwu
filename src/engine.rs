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
//! The no-claim fast path of the turn loop and the tsumo win are
//! complete: [`Command::Discard`] runs the full transition — the
//! river append, the `pending_last_discard` flag, and the auto-advance
//! (the next seat's head draw, the flower loop, `TurnSource`/
//! `last_draw` bookkeeping, the lap increment, and exhaustion →
//! `Draw`) — and [`Command::Tsumo`] scores the in-turn hand through
//! E2 (best shape → fan → minimum check) into `Outcome::Win` or
//! `Outcome::FalseWin`. Per-command status:
//!
//! | Command | This pass (T3.2.3) | Lands in |
//! |---|---|---|
//! | `Discard` | **complete**: river append + auto-advance (head draw; flower → expose + tail replacement, repeat; head exhausted → `Terminal::Draw`), with `TurnSource` tracked per FR-C8 | — |
//! | `Tsumo` | **complete** (T3.2.3): the completed hand is scored through E2 — best shape over all decompositions and special shapes (FR-V6), `total_fan`, the `min_fan` check — valid → `Outcome::Win` (tsumo split + the liability hook), no shape or below the minimum → `Outcome::FalseWin` (FR-N1, an `Outcome`, not an error). Terminal observations reveal the winner's full concealed hand to every seat | — |
//! | `Kong` (all kinds) | rejected — `WrongPhase`: kong bookkeeping does not exist yet; no claims phase for `Open` | T4.2.1 / T4.1.1 |
//! | `Chow` / `Pung` / `Win` / `Pass` | rejected — `WrongPhase`: the claims phase does not exist yet (claims are structurally absent until M4, not disabled by a flag) | T4.1.1 |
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
use crate::observation::{Observation, WallCounts, hand_to_ids, meld_views_for};
use crate::phase::{Outcome, Phase, PhasePublic, TurnSource};
use crate::rules::{InvalidRuleset, Ruleset};
use crate::scoring::CompletedHand;
use crate::scoring::fans::{FaanContext, WinFlags, WinSource, best_scoring_shape, total_fan};
use crate::scoring::payout::{Points, apply_liability, payout};
use crate::scoring::penalties::{false_win_penalty, liability};
use crate::state::{GameState, Player};
use crate::tile::{Honor, TileId, TileKind};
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
/// The variants are the full FR-E1 list; the later passes construct
/// the ones this pass does not yet emit (`ClaimUnavailable` and
/// `BelowMinimumFaan`/`BoatRuleBlocked` with the claims and tsumo
/// paths, T4.1.1/T3.2.3). Serde for the server echo lands at T6.1.1.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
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
    /// it — as a *claim* rejection. (A `Tsumo` below the minimum is a
    /// false win — an `Outcome`, not an error, FR-N1.) Constructed
    /// with the tsumo/claims paths (T3.2.3/T4.1.1).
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
            last_draw: None,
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
                // `TurnSource::Claim` is unreachable today — no claims
                // phase exists until M4 (T4.1.1 adds `ClaimsOpen`).
                // The handler scores the hand through E2 (T3.2.3):
                // a declaration that does not validate is a false win
                // — an `Outcome`, not a `CommandError` (FR-N1).
                Command::Tsumo { by } => {
                    debug_assert!(
                        !matches!(source, TurnSource::Claim),
                        "TurnSource::Claim is unreachable until the claims phase lands (M4)"
                    );
                    if by != *seat {
                        return Err(CommandError::NotYourTurn { by, in_turn: *seat });
                    }
                    self.tsumo(by)?
                }
                // FR-C8: the in-turn kong commands are legal only when
                // the turn was entered by a draw (`source` in {Deal,
                // Head, Tail}); `TurnSource::Claim` is unreachable
                // today (no claims phase until M4). The handler does
                // not exist yet (T4.2.1), so in-turn kongs are still
                // rejected `WrongPhase` in this pass.
                Command::Kong {
                    kind: KongKind::Concealed | KongKind::Added,
                    ..
                } => {
                    debug_assert!(
                        !matches!(source, TurnSource::Claim),
                        "TurnSource::Claim is unreachable until the claims phase lands (M4)"
                    );
                    return Err(CommandError::WrongPhase {
                        by: cmd.by(),
                        command: cmd,
                    });
                }
                // Claims (Chow, Pung, Win, Pass, and the kong claim
                // `Open`): the claims phase does not exist yet —
                // structurally absent until M4, not disabled by a flag
                // (Conventions, staging note).
                Command::Chow { .. }
                | Command::Pung { .. }
                | Command::Win { .. }
                | Command::Pass { .. }
                | Command::Kong {
                    kind: KongKind::Open,
                    ..
                } => {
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
    /// `current_discard` and `my_claims` are always `None`/empty in
    /// Epic 3 — no claims phase exists until M4.
    pub fn observe(&self, seat: Seat) -> Observation {
        let state = &self.state;
        // The terminal reveal: after a win or a false win, the
        // winner's (or the false-winner's — the hand that declared
        // the win) full concealed hand is revealed to all seats
        // (FR-V5/§11). In every live phase and on a draw it is
        // `None`.
        let winner_hand = match &state.phase {
            Phase::Terminal(outcome) => match outcome {
                Outcome::Win { winner, .. } => {
                    Some(hand_to_ids(&state.players[winner.index()].hand))
                }
                Outcome::FalseWin { by, .. } => Some(hand_to_ids(&state.players[by.index()].hand)),
                Outcome::Draw => None,
            },
            Phase::InTurn { .. } => None,
        };
        Observation {
            seat,
            dealer: state.dealer,
            round_wind: state.round_wind,
            phase: PhasePublic::from_phase(&state.phase),
            hand: hand_to_ids(&state.players[seat.index()].hand),
            winner_hand,
            melds: meld_views_for(seat, &state.players),
            rivers: state.discards.clone(),
            flowers: [0usize, 1, 2, 3].map(|i| state.players[i].flowers.clone()),
            wall: WallCounts {
                live_remaining: state.wall.live_remaining(),
                dead_remaining: state.wall.dead_remaining(),
            },
            current_discard: None,
            my_claims: Vec::new(),
            scores: [0usize, 1, 2, 3].map(|i| state.players[i].score),
            seq: state.seq,
        }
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

        // FR-V4: the dealer has now discarded at least once (read by
        // the earthly-hand detection, T4.1.1).
        if by == self.state.dealer {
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
        // The auto-advance: the next seat draws (or the hand ends).
        events.extend(self.advance_after_discard(by, step));
        Ok(events)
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
        // exist, and every replacement consumes one.
        let mut kind = drawn.kind();
        let mut source = TurnSource::Head;
        while let TileKind::Flower(flower) = kind {
            self.state.players[next.index()].flowers.push(flower);
            events.push(Event {
                seq: step,
                kind: EventKind::FlowerExposed { by: next, flower },
            });
            let replacement = self.state.wall.draw_tail().expect(
                "the tail stream holds every flower replacement: at most 8 tail draws in the whole hand",
            );
            source = TurnSource::Tail;
            kind = replacement.kind();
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
        let choice = best_scoring_shape(
            &completed,
            seat_wind_of(by),
            self.state.round_wind,
            &player.flowers,
            WinSource::Tsumo,
            flags,
            // No concealed kong can exist in Epic 3: the
            // menzen-break fact is false (E4 sets it from the kong
            // bookkeeping + `Ruleset::concealed_kong_breaks_concealed_hand`).
            false,
        );

        let outcome = match choice {
            // No winning shape at all (FR-V2): a false win (FR-N1).
            None => Outcome::FalseWin {
                by,
                penalty: false_win_transfers(&self.state, by),
            },
            Some(choice) => {
                let ctx = FaanContext {
                    hand: &completed,
                    best: choice.as_borrowed(),
                    seat_wind: seat_wind_of(by),
                    round_wind: self.state.round_wind,
                    flowers: &player.flowers,
                    source: WinSource::Tsumo,
                    flags,
                    concealed_kong_broke_menzen: false,
                };
                let total = total_fan(&ctx, rules.fan_cap);
                if total.total < rules.min_fan {
                    // Below the minimum faan (FR-V2): a false win
                    // (FR-N1) — an `Outcome`, not a `CommandError`
                    // (the `BelowMinimumFaan` error is the claim-side
                    // rejection, T4.1.1). The comparison reuses the
                    // already-computed post-cap total — the same
                    // check `fans::meets_minimum` performs for its
                    // other callers.
                    Outcome::FalseWin {
                        by,
                        penalty: false_win_transfers(&self.state, by),
                    }
                } else {
                    // A valid win (FR-V5): the tsumo split, with the
                    // liability hook wired in (FR-N2, T2.3.2).
                    let mut pay = payout(by, total.total, rules, &WinSource::Tsumo).expect(
                        "a validated ruleset makes every tsumo split exact (base % 4 == 0)",
                    );
                    apply_liability(&mut pay, liability(&ctx, rules));
                    Outcome::Win {
                        winner: by,
                        items: total.items,
                        total: total.total,
                        points: pay.points,
                        transfers: pay.transfers,
                    }
                }
            }
        };

        self.state.phase = Phase::Terminal(outcome.clone());
        Ok(vec![Event {
            seq: step,
            kind: EventKind::Terminal { outcome },
        }])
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
            // Win on kong via a flower replacement (FR-K2): the
            // winning tile was a tail flower replacement. In Epic 3
            // every tail draw is a flower replacement (kong
            // replacements land in Epic 4, T4.2.1), so the tail
            // source of the seat's last draw is the fact.
            on_flower_replacement: self.state.last_draw == Some((seat, TurnSource::Tail)),
            // Unreachable in Epic 3 (documented): kong replacements
            // and double kongs (T4.2.1), earthly hands (ron on the
            // dealer's first discard, T4.1.1), and robbed kongs
            // (T4.2.1) all need the claim/kong paths that do not
            // exist until Epic 4.
            on_kong_replacement: false,
            on_kong_replacement_of_kong: false,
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
        for seat in 1..4 {
            assert_eq!(state.players[seat].hand.len(), 13);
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
        for seat in 1..4 {
            assert_eq!(state.players[seat].hand.len(), 13);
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
                // Kong claim (Open): no claims phase (staging).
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
                // Concealed kong: no kong bookkeeping yet (staging) —
                // rejected even though East is in turn.
                Command::Kong {
                    by: Seat::East,
                    kind: KongKind::Concealed,
                    tile: kind("1d"),
                },
                CommandError::WrongPhase {
                    by: Seat::East,
                    command: Command::Kong {
                        by: Seat::East,
                        kind: KongKind::Concealed,
                        tile: kind("1d"),
                    },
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
        for seat in 1..4 {
            assert!(state.discards[seat].is_empty());
        }
        // East's hand is down to 13; South auto-drew the next head
        // tile (wall index 53 = 5s) and holds 14; the others wait on
        // 13.
        assert_eq!(state.players[0].hand.len(), 13);
        assert_eq!(state.players[1].hand.len(), 14);
        assert_eq!(state.players[1].hand.get(five_s), 1);
        for seat in 2..4 {
            assert_eq!(state.players[seat].hand.len(), 13);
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

    /// Drive `count` no-claim discards (each seat discarding its
    /// first held kind), collecting all their events.
    fn drive_discards(engine: &mut Engine, count: usize) -> Vec<Event> {
        let mut all = Vec::new();
        for _ in 0..count {
            let seat = in_turn(engine);
            let tile = first_kind_of(engine, seat);
            all.extend(
                engine
                    .apply(Command::Discard { by: seat, tile })
                    .expect("a no-claim discard is legal in turn"),
            );
        }
        all
    }

    /// Drive the no-claim game to its terminal, collecting the
    /// discards' events (the deal's events are the caller's).
    fn drive_until_terminal(engine: &mut Engine) -> Vec<Event> {
        let mut all = Vec::new();
        while matches!(engine.state().phase, Phase::InTurn { .. }) {
            let seat = in_turn(engine);
            let tile = first_kind_of(engine, seat);
            all.extend(
                engine
                    .apply(Command::Discard { by: seat, tile })
                    .expect("a no-claim discard is legal in turn"),
            );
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

        let outcome = Outcome::Win {
            winner: Seat::East,
            items: vec![
                (FanName::SeatWind, 1),
                (FanName::RedDragon, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ],
            total: 4,
            points: Points::new(64),
            transfers: [
                Points::new(96),
                Points::new(-32),
                Points::new(-32),
                Points::new(-32),
            ],
        };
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
        let outcome = Outcome::Win {
            winner: Seat::East,
            items: vec![
                (FanName::Heavenly, 13),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ],
            total: 13,
            points: Points::new(32768),
            transfers: [
                Points::new(49152),
                Points::new(-16384),
                Points::new(-16384),
                Points::new(-16384),
            ],
        };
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
        let outcome = Outcome::Win {
            winner: Seat::East,
            items: vec![
                (FanName::Heavenly, 13),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
            ],
            total: 13,
            points: Points::new(1536),
            transfers: [
                Points::new(2304),
                Points::new(-768),
                Points::new(-768),
                Points::new(-768),
            ],
        };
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

        let outcome = Outcome::Win {
            winner: Seat::South,
            items: vec![
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
                (FanName::WinOnKong, 1),
            ],
            total: 3,
            points: Points::new(32),
            transfers: [
                Points::new(-16),
                Points::new(48),
                Points::new(-16),
                Points::new(-16),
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
        let outcome = Outcome::Win {
            winner: Seat::South,
            items: vec![
                (FanName::NoFlowers, 1),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
                (FanName::LastCatch, 1),
            ],
            total: 4,
            points: Points::new(64),
            transfers: [
                Points::new(-32),
                Points::new(96),
                Points::new(-32),
                Points::new(-32),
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
                seq: 79,
                kind: EventKind::Terminal {
                    outcome: outcome.clone(),
                },
            }]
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
        let outcome = Outcome::Win {
            winner: Seat::South,
            items: vec![
                (FanName::AllFourFlowers, 2),
                (FanName::AllFourSeasons, 2),
                (FanName::SelfPick, 1),
                (FanName::ConcealedHand, 1),
                (FanName::WinOnKong, 1),
            ],
            total: 7,
            points: Points::new(512),
            transfers: [
                Points::new(-256),
                Points::new(768),
                Points::new(-256),
                Points::new(-256),
            ],
        };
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
                Phase::Terminal(Outcome::Win { items, .. })
                    if items.iter().any(|(name, _)| *name == FanName::WinOnKong)
                        && !items
                            .iter()
                            .any(|(name, _)| *name == FanName::LastCatch)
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
        let tile = first_kind_of(&engine, seat);
        let events = engine
            .apply(Command::Discard { by: seat, tile })
            .expect("the discard is legal in turn");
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

    /// The in-turn kongs are `WrongPhase` in this pass even though
    /// FR-C8 admits them (`source` ∈ {Deal, Head, Tail}) — the kong
    /// handler lands in T4.2.1; the state stays untouched. (Tsumo is
    /// handled — T3.2.3: the acceptance tests below pin the win and
    /// false-win paths.)
    #[test]
    fn in_turn_kong_is_rejected_until_its_pass() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let one_d: TileKind = "1d".parse().expect("a tile name");

        // On the deal turn (source Deal — FR-C8-legal), both kongs
        // are still rejected: the kong path does not exist yet.
        let cases = [
            Command::Kong {
                by: Seat::East,
                kind: KongKind::Concealed,
                tile: one_d,
            },
            Command::Kong {
                by: Seat::East,
                kind: KongKind::Added,
                tile: one_d,
            },
        ];
        for cmd in cases {
            let before = format!("{:?}", engine.state());
            let err = engine
                .apply(cmd)
                .expect_err("the handler does not exist yet");
            assert_eq!(
                err,
                CommandError::WrongPhase {
                    by: cmd.by(),
                    command: cmd,
                },
                "{cmd:?} must be WrongPhase until its handler lands"
            );
            assert_eq!(
                format!("{:?}", engine.state()),
                before,
                "a rejected command must not change the state"
            );
        }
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
}
