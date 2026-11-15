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
//! ## Staging (Epic 3, T3.2.1)
//!
//! This pass is the skeleton of the turn loop. Per-command status:
//!
//! | Command | This pass (T3.2.1) | Lands in |
//! |---|---|---|
//! | `Discard` | **partial**: river append + phase to the next seat's `InTurn { Head }` — no auto-draw yet (the next seat acts on 13 tiles) | T3.2.2 (draw, flower replacement, exhaustion → `Draw`) |
//! | `Tsumo` | rejected — `WrongPhase`: no draw has happened and the win path (validation, scoring, `Outcome`) does not exist yet | T3.2.3 |
//! | `Kong` (all kinds) | rejected — `WrongPhase`: kong bookkeeping does not exist yet; no claims phase for `Open` | T4.2.1 / T4.1.1 |
//! | `Chow` / `Pung` / `Win` / `Pass` | rejected — `WrongPhase`: the claims phase does not exist yet (claims are structurally absent until M4, not disabled by a flag) | T4.1.1 |
//!
//! Because the discard is partial, a hand driven through more than a
//! few discards in this pass degrades (hands shrink instead of
//! redrawing); the invariants are written for the completed
//! transition and the tests drive at most one legal discard. T3.2.2
//! completes the transition — no API change.
//!
//! `begin_hand` is an associated function returning
//! `(Engine, Vec<Event>)`: an engine is **per-hand** — it is created
//! by the deal and discarded with the hand. The match layer (T5.1.1)
//! owns what survives a hand (scores, dealer, wind) and calls
//! `begin_hand` again with the next [`HandSetup`]. (The architecture
//! sketch shows `&mut self`; the per-hand shape is the cleaner reading
//! of "Match calls `Engine::begin_hand` with the next `HandSetup`.")

use crate::command::Command;
use crate::deal::{DealResult, deal};
use crate::event::{Event, EventKind};
use crate::hand::Seat;
use crate::observation::{Observation, WallCounts, hand_to_ids, meld_views_for};
use crate::phase::{Phase, PhasePublic, TurnSource};
use crate::rules::{InvalidRuleset, Ruleset};
use crate::scoring::payout::Points;
use crate::state::{GameState, Player};
use crate::tile::{Honor, TileId, TileKind};
use crate::wall::{InvalidWall, Wall};

/// Head draws consumed by the deal (FR-D1): three four-tile rounds
/// (48) plus the five-tile jump block.
const DEAL_HEAD_DRAWS: usize = 53;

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
            Phase::InTurn { seat, .. } => match cmd {
                Command::Discard { by, tile } => {
                    if by != *seat {
                        return Err(CommandError::NotYourTurn { by, in_turn: *seat });
                    }
                    self.discard(by, tile)?
                }
                // Staging (T3.2.1): no win path, no kong bookkeeping,
                // no claims phase — see the module docs.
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
    /// in the result (see the `observation` module docs).
    ///
    /// `current_discard` and `my_claims` are always `None`/empty in
    /// Epic 3 — no claims phase exists until M4.
    pub fn observe(&self, seat: Seat) -> Observation {
        let state = &self.state;
        Observation {
            seat,
            dealer: state.dealer,
            round_wind: state.round_wind,
            phase: PhasePublic::from_phase(&state.phase),
            hand: hand_to_ids(&state.players[seat.index()].hand),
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

    /// The partial discard transition (T3.2.1 staging — see the
    /// module docs): remove the tile from the in-turn seat's hand,
    /// append it to the river, and hand the turn to the next seat
    /// (`InTurn { Head }`, no draw yet — T3.2.2 performs the
    /// auto-draw, the flower replacement, and the exhaustion check).
    fn discard(&mut self, by: Seat, tile: TileKind) -> Result<Vec<Event>, CommandError> {
        let index = by.index();
        if self.state.players[index].hand.get(tile) == 0 {
            return Err(CommandError::InvalidTile { by, tile });
        }

        self.state.seq += 1;
        let id = GameState::river_tile_id(&self.state.discards[index], tile);
        self.state.players[index]
            .hand
            .remove(tile)
            .expect("the tile was just checked to be in the hand");
        self.state.discards[index].push(id);
        // T3.2.2 will: draw from the head for the next seat (flower
        // → expose + tail replacement, repeat), set `last_draw`,
        // `pending_last_discard` (live wall empty), `first_dealer_discard_seen`,
        // and the lap/`passed_wins` bookkeeping.
        self.state.phase = Phase::InTurn {
            seat: seat_after(by, 1),
            source: TurnSource::Head,
        };
        let events = vec![Event {
            seq: self.state.seq,
            kind: EventKind::Discard { by, tile },
        }];
        Ok(events)
    }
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
    use crate::tile::Honor;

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
                // Tsumo: no win path exists yet (staging).
                Command::Tsumo { by: Seat::East },
                CommandError::WrongPhase {
                    by: Seat::East,
                    command: Command::Tsumo { by: Seat::East },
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

    /// The partial discard transition (T3.2.1 staging): river append
    /// with the canonical ID, hand 14 → 13, phase to the next seat's
    /// `InTurn { Head }`, one seq-2 Discard event, invariants hold.
    #[test]
    fn a_legal_discard_is_partial_in_this_pass() {
        let (mut engine, _) = Engine::begin_hand(labeled_setup()).expect("a valid setup");
        let five_d: TileKind = "5d".parse().expect("a tile name");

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
        // East's hand is down to 13; the others are untouched at 13.
        assert_eq!(state.players[0].hand.len(), 13);
        for seat in 1..4 {
            assert_eq!(state.players[seat].hand.len(), 13);
        }
        // Phase: the next seat (South) in turn, source Head — with no
        // draw yet (T3.2.2 performs it), so South acts on 13.
        assert_eq!(
            state.phase,
            Phase::InTurn {
                seat: Seat::South,
                source: TurnSource::Head
            }
        );
        assert_eq!(state.seq, 2);
        assert_eq!(state.last_draw, None, "no draw has happened");

        // The event stream: the seq-2 discard with the tile (public).
        assert_eq!(
            events,
            vec![Event {
                seq: 2,
                kind: EventKind::Discard {
                    by: Seat::East,
                    tile: five_d
                }
            }]
        );

        // South's observation now shows the public river and its own
        // hand; East's river tile is public to everyone.
        let south = engine.observe(Seat::South);
        assert_eq!(south.rivers[0], vec![TileId(16)]);
        assert_eq!(south.hand.len(), 13);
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

    /// Commands after a terminal outcome are `WrongPhase` — pin the
    /// phase boundary on a crafted terminal state (the win path
    /// itself lands in T3.2.3).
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
