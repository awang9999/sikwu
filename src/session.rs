//! The match layer: the state that survives a hand (architecture §12,
//! FR-M1–FR-M4).
//!
//! An [`Engine`](crate::engine::Engine) is **per-hand** — it is created
//! by the deal and discarded with the hand. A [`Match`] owns what
//! survives *across* hands: the cumulative [`scores`](Match::scores),
//! the current [`dealer`](Match::dealer), the prevailing
//! [`round_wind`](Match::round_wind), and the hand count. A caller
//! drives a game by repeating:
//!
//! 1. `let setup = match.next_setup(wall);` — build the next
//!    [`HandSetup`] from the current
//!    dealer/wind/scores, using a **caller-owned** wall (determinism,
//!    NFR-1 — the match never shuffles or stores walls).
//! 2. Drive [`Engine::begin_hand`](crate::engine::Engine::begin_hand)
//!    over a command stream to a terminal
//!    [`Outcome`].
//! 3. `match.record(&outcome);` — apply the outcome's score transfers
//!    and advance the dealer/wind bookkeeping.
//!
//! [`Match`] is a small **pure** state machine over `Outcome`s: it
//! never touches the wall, never calls the engine, and never holds an
//! engine instance — it only owns the cross-hand state and computes the
//! next `HandSetup`. (A test can drive a single hand with an
//! `Engine` alone; the match is the optional convenience layer,
//! architecture §12.)
//!
//! ## Dealer and prevailing wind (FR-M2, FR-M3)
//!
//! - **Dealer** (FR-M2): a dealer win keeps the deal (連莊, no extra
//!   faan in Cantonese); a non-dealer win passes the deal to the next
//!   seat counter-clockwise; a draw keeps the deal iff
//!   `rules.dealer_stays_on_draw` (default `true`).
//! - **Wind** (FR-M3): once all four seats have each dealt once in the
//!   current wind, the prevailing wind advances (East → South → West →
//!   North, wrapping at the end of a game) at the **first hand after**
//!   the wind's fourth distinct dealer, and the per-wind count resets.
//!   A dealer stay (連莊 or a draw-stay) extends the wind **without**
//!   growing or resetting the count — the same seat simply deals again.
//!
//! The per-wind distinct-dealer count is [`hands_in_wind`](Match::hands_in_wind);
//! the (private) `dealt_in_wind` mask records which seats have
//! completed a hand in the current wind, so a stay does not
//! double-count its seat.
//!
//! ## False-win replay (FR-M4, decision D9)
//!
//! A [`Outcome::FalseWin`] applies its
//! `penalty` to the scores **at `record`** and leaves the dealer and
//! wind unchanged; it sets `replay_pending`. The next
//! [`next_setup`](Match::next_setup) then issues a setup that is
//! structurally identical to the false hand's — same dealer and wind,
//! and the **post-penalty** scores (D9: the penalty is applied, not
//! rolled back, so it is never double-applied). The caller must
//! **re-supply the same wall** it used for the false hand: `Match`
//! never stores walls (determinism, FR-M4 / NFR-1). After the replay
//! setup is issued, `replay_pending` is cleared and the hand after the
//! replay proceeds normally.
//!
//! ## Termination (FR-M3)
//!
//! A full game is one "one East" (一東): all four winds (East,
//! South, West, North) **completed** —
//! [`game_over`](Match::game_over) flips exactly when the fourth wind
//! completes. A game is *at least* 16 hands (four distinct dealers
//! per wind); dealer stays (連莊, a draw-stay) and false-hand
//! replays only add hands, so the hand count is a lower bound, never
//! the trigger. After `game_over()` the match keeps working — the
//! wind wraps (North → East) and the bookkeeping continues
//! unchanged. Configurable termination is out of scope: the caller
//! decides when to stop.

use crate::engine::HandSetup;
use crate::hand::Seat;
use crate::phase::Outcome;
use crate::rules::Ruleset;
use crate::scoring::payout::Points;
use crate::tile::{Honor, TileId};

/// The cross-hand state of a match (architecture §12, FR-M1–FR-M4).
///
/// The public state fields are the authoritative match state; mutate
/// them only through [`new`](Match::new), [`record`](Match::record),
/// and [`next_setup`](Match::next_setup) — the internal invariants
/// (`hands_in_wind < 4`, `round_wind` is a wind, the count equals the
/// dealt-mask popcount) are debug-asserted on every transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// The table's house rules (FR-R1); carried into every
    /// [`HandSetup`] this match issues.
    pub rules: Ruleset,
    /// The cumulative scores in quarter points, seat-indexed (FR-M1).
    /// Updated by each recorded [`Outcome`]'s
    /// transfers; zero-sum is preserved exactly (no rounding).
    pub scores: [Points; 4],
    /// The dealer for the next hand (FR-M2).
    pub dealer: Seat,
    /// The prevailing wind for the next hand (FR-M3): one of the four
    /// winds — never a dragon.
    pub round_wind: Honor,
    /// The number of **distinct** dealers that have completed a hand in
    /// the current wind (FR-M3). Rises to 4 only transiently: when it
    /// reaches 4 the wind advances and this resets to 0, so between
    /// hands it is always 0–3.
    pub hands_in_wind: u8,
    /// Whether a [`FalseWin`](crate::phase::Outcome::FalseWin) has been
    /// recorded and its replay setup has not yet been issued (FR-M4,
    /// D9). Set by `record`, cleared by the next `next_setup`.
    pub replay_pending: bool,
    /// Which seats have completed a hand in the current wind (FR-M3).
    /// A seat stays in the set across its dealer stays (連莊 /
    /// draw-stay), so the stay does not grow `hands_in_wind`; cleared
    /// when the wind advances. Private — an implementation detail of
    /// the distinct-dealer count.
    dealt_in_wind: [bool; 4],
    /// The total number of recorded outcomes (FR-M1 bookkeeping). Each
    /// `record` counts one hand — a false hand **and** its replay each
    /// count (see [`hands_played`](Match::hands_played)).
    hands_played: u64,
    /// The number of winds that have completed (FR-M3 termination):
    /// incremented on every wind advance in `record`, the North →
    /// East wrap included. A full game is one "one East" — four
    /// completed winds — which is what [`game_over`](Match::game_over)
    /// is keyed on, never a hand count. Private — an implementation
    /// detail of `game_over`; the match keeps counting if the caller
    /// keeps playing after the game is over. `u16` so a long-running
    /// table that never rebuilds the object cannot wrap the counter
    /// (65,535 completed winds — 16,383 full games — before any
    /// wrap concern, far outside a reachable session).
    winds_completed: u16,
}

impl Match {
    /// Start a match with the given rules, first dealer, first
    /// prevailing wind, and entering scores (FR-M1–FR-M3).
    ///
    /// `initial_wind` must be one of the four winds (`Honor::East`,
    /// `South`, `West`, or `North`) — a dragon is never a prevailing
    /// wind and is rejected by a debug assertion.
    pub fn new(
        rules: Ruleset,
        initial_dealer: Seat,
        initial_wind: Honor,
        scores: [Points; 4],
    ) -> Self {
        debug_assert!(
            is_wind(initial_wind),
            "initial_wind must be a wind (got {initial_wind:?})"
        );
        Self {
            rules,
            scores,
            dealer: initial_dealer,
            round_wind: initial_wind,
            hands_in_wind: 0,
            dealt_in_wind: [false; 4],
            replay_pending: false,
            hands_played: 0,
            winds_completed: 0,
        }
    }

    /// Build the [`HandSetup`] for the next
    /// hand from the current dealer/wind/scores, using the caller's
    /// `wall` (determinism, NFR-1 — the match never shuffles).
    ///
    /// If `replay_pending` is set (a [`FalseWin`](crate::phase::Outcome::FalseWin)
    /// was just recorded), the returned setup is structurally identical
    /// to the false hand's: the same dealer and wind, and the
    /// post-penalty scores (D9 — the penalty was applied at `record`, so
    /// the replay starts from the scores *after* it, never double). The
    /// caller must **re-supply the same wall** it used for the false
    /// hand; the match does not store walls. The `replay_pending` flag
    /// is cleared once this setup is issued, so the hand after the
    /// replay is a normal one.
    pub fn next_setup(&mut self, wall: [TileId; 144]) -> HandSetup {
        let setup = HandSetup {
            rules: self.rules.clone(),
            round_wind: self.round_wind,
            dealer: self.dealer,
            wall,
            scores: self.scores,
        };
        self.replay_pending = false;
        self.assert_invariants();
        setup
    }

    /// Record a terminal [`Outcome`]: apply its
    /// score transfers (FR-M1) and advance the dealer/wind bookkeeping
    /// (FR-M2, FR-M3).
    ///
    /// - **Win**: apply `transfers` to the scores (exact, zero-sum).
    ///   The dealer keeps the deal iff the dealer is among the winners
    ///   (連莊 — for a 一炮多響 multiple-winner ron, a win in which the
    ///   dealer is one of the winners keeps the deal); otherwise the
    ///   deal passes counter-clockwise.
    /// - **Draw**: no score change; the dealer keeps the deal iff
    ///   `rules.dealer_stays_on_draw`.
    /// - **FalseWin** (FR-M4, D9): apply `penalty` to the scores; the
    ///   dealer and wind are **unchanged**; `replay_pending` is set so
    ///   the next [`next_setup`](Match::next_setup) re-issues the same
    ///   hand. A false hand does **not** advance the dealer/wind
    ///   bookkeeping — the hand is replayed, so the replayed hand (not
    ///   the false one) is what counts for FR-M2/FR-M3.
    ///
    /// The prevailing wind advances (and the per-wind count resets) at
    /// the first hand after the current wind's fourth distinct dealer
    /// has completed a hand (FR-M3); see the module docs for the
    /// dealer-stay subtlety.
    pub fn record(&mut self, outcome: &Outcome) {
        // (1) Score (FR-M1): apply the transfer exactly. The transfers
        //     are zero-sum by construction (the engine's payout/penalty
        //     builders), so the score sum is preserved with no
        //     rounding.
        let transfers = match outcome {
            Outcome::Win { transfers, .. } => Some(transfers),
            Outcome::FalseWin { penalty, .. } => Some(penalty),
            Outcome::Draw => None,
        };
        if let Some(transfers) = transfers {
            // The input contract, guarded (the crate's FR-E2 standard
            // for corruption-prone invariants — a hand-constructed
            // non-zero-sum outcome must not silently shift the score
            // sum in release): every outcome's transfers are
            // zero-sum, so the score sum is preserved exactly.
            assert_eq!(
                transfers.iter().map(|p| p.quarter_points()).sum::<i64>(),
                0,
                "outcome transfers must be zero-sum"
            );
            for (score, delta) in self.scores.iter_mut().zip(transfers.iter()) {
                *score += *delta;
            }
        }

        // (2) Dealer/wind bookkeeping (FR-M2, FR-M3). A false hand is
        //     replayed, so it does not advance the bookkeeping — only
        //     its `replay_pending` flag is set.
        if let Outcome::FalseWin { .. } = outcome {
            self.replay_pending = true;
        } else {
            // The seat that just dealt this (completed) hand. Mark it as
            // a distinct dealer of the current wind if not already — a
            // dealer stay re-enters here with the seat already marked,
            // so the count does not grow (FR-M3).
            let dealt = self.dealer;
            if !self.dealt_in_wind[dealt.index()] {
                self.dealt_in_wind[dealt.index()] = true;
                self.hands_in_wind += 1;
            }

            // Dealer stay/rotate (FR-M2).
            let stays = match outcome {
                Outcome::Win { winners, .. } => {
                    // The dealer keeps the deal if it is among the
                    // winners (連莊).
                    winners.iter().any(|w| w.winner == self.dealer)
                }
                Outcome::Draw => self.rules.dealer_stays_on_draw,
                // Excluded by the guard above: a false hand never moves
                // the dealer. Kept safe (stays) rather than panicking.
                Outcome::FalseWin { .. } => true,
            };
            if !stays {
                self.dealer = self.dealer.next();
            }

            // Wind advance (FR-M3): once the wind has had four distinct
            // dealers, the wind advances at the next hand and the count
            // resets. Reaching 4 only happens by incrementing 3 → 4
            // above, so this fires exactly on the 4th distinct
            // dealer's completed hand.
            if self.hands_in_wind >= 4 {
                self.round_wind = next_wind(self.round_wind);
                self.hands_in_wind = 0;
                self.dealt_in_wind = [false; 4];
                // A wind just completed (FR-M3). `game_over` is keyed
                // on this count — four winds, one "one East" — never
                // on a hand count.
                self.winds_completed += 1;
            }
        }

        // (3) Hand count: every recorded outcome counts, including a
        //     false hand (its replay is a separate, additional hand).
        self.hands_played += 1;

        self.assert_invariants();
    }

    /// The total number of hands recorded so far (FR-M1 bookkeeping).
    ///
    /// Each [`record`](Match::record) counts one hand. A false hand and
    /// its replay are two recorded outcomes, so both count — a match
    /// that dealt one false hand and then the replay reports 2.
    pub fn hands_played(&self) -> u64 {
        self.hands_played
    }

    /// Whether the game is over: a full game is one "one East" — all
    /// four winds (East, South, West, North) completed (FR-M3).
    ///
    /// Keyed on the completed-wind count, never on a hand count: a
    /// game is *at least* 16 hands (four distinct dealers per wind),
    /// and dealer stays (連莊, a draw-stay) and false-hand replays
    /// only add hands.
    ///
    /// After this returns true the match keeps working: the wind
    /// wraps (North → East) and the bookkeeping continues unchanged.
    /// Configurable termination is out of scope — the caller decides
    /// when to stop.
    pub fn game_over(&self) -> bool {
        self.winds_completed >= 4
    }

    /// The internal invariants, debug-checked on every transition so a
    /// corrupted public field fails loudly in debug builds (the
    /// crate's FR-E2 standard for internal invariants).
    fn assert_invariants(&self) {
        debug_assert!(
            is_wind(self.round_wind),
            "round_wind must be a wind (got {:?})",
            self.round_wind
        );
        debug_assert!(
            self.hands_in_wind < 4,
            "hands_in_wind must be < 4 between hands (got {})",
            self.hands_in_wind
        );
        debug_assert!(
            self.hands_in_wind as usize == self.dealt_in_wind.iter().filter(|&&d| d).count(),
            "hands_in_wind ({}) must equal the dealt-mask popcount ({})",
            self.hands_in_wind,
            self.dealt_in_wind.iter().filter(|&&d| d).count()
        );
    }
}

/// Whether `h` is one of the four prevailing winds (not a dragon).
fn is_wind(h: Honor) -> bool {
    matches!(h, Honor::East | Honor::South | Honor::West | Honor::North)
}

/// The prevailing wind that follows `wind` (FR-M3): East → South →
/// West → North, wrapping North → East at the end of a game. (Game
/// termination is the caller's decision, not the match's.) A dragon is
/// never a prevailing wind; the arm is unreachable for a well-formed
/// match and returns it unchanged so the match never panics.
fn next_wind(wind: Honor) -> Honor {
    match wind {
        Honor::East => Honor::South,
        Honor::South => Honor::West,
        Honor::West => Honor::North,
        Honor::North => Honor::East,
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use crate::event::EventKind;
    use crate::phase::Winner;

    /// A canonical 144-tile wall (the caller owns it, NFR-1).
    fn wall() -> [TileId; 144] {
        TileId::all()
    }

    /// A win for `by` with the given per-seat transfers.
    fn win(by: Seat, transfers: [Points; 4]) -> Outcome {
        Outcome::Win {
            winners: vec![Winner {
                winner: by,
                items: Vec::new(),
                total: 3,
                points: Points::new(8),
            }],
            transfers,
        }
    }

    /// A false win declared by `by` with the given penalty transfers.
    fn false_win(by: Seat, penalty: [Points; 4]) -> Outcome {
        Outcome::FalseWin { by, penalty }
    }

    /// A zero-sum transfer set with `by` credited `+3` and each other
    /// seat charged `-1` (quarter units). The values are arbitrary —
    /// only the zero-sum property is exercised.
    fn zero_sum(by: Seat) -> [Points; 4] {
        let mut t = [Points::new(0); 4];
        t[by.index()] = Points::new(3);
        t[(by.index() + 1) % 4] = Points::new(-1);
        t[(by.index() + 2) % 4] = Points::new(-1);
        t[(by.index() + 3) % 4] = Points::new(-1);
        t
    }

    fn sum(scores: &[Points; 4]) -> i64 {
        scores.iter().map(|p| p.quarter_points()).sum()
    }

    /// A fresh match: default rules, East dealer, East wind, flat
    /// scores.
    fn fresh() -> Match {
        Match::new(
            Ruleset::default(),
            Seat::East,
            Honor::East,
            [Points::new(0); 4],
        )
    }

    // ---- Score application (FR-M1) ---------------------------------

    #[test]
    fn a_win_applies_transfers_exactly() {
        let mut m = fresh();
        let transfers = [
            Points::new(8),
            Points::new(-4),
            Points::new(-4),
            Points::new(0),
        ];
        assert_eq!(sum(&transfers), 0);
        m.record(&win(Seat::East, transfers));
        assert_eq!(m.scores, transfers);
    }

    #[test]
    fn a_false_win_applies_the_penalty() {
        let mut m = fresh();
        let penalty = [
            Points::new(-12),
            Points::new(4),
            Points::new(4),
            Points::new(4),
        ];
        assert_eq!(sum(&penalty), 0);
        m.record(&false_win(Seat::East, penalty));
        assert_eq!(m.scores, penalty);
    }

    #[test]
    fn a_draw_changes_nothing() {
        let mut m = fresh();
        let starting = [
            Points::new(5),
            Points::new(-3),
            Points::new(2),
            Points::new(-4),
        ];
        m.scores = starting;
        m.record(&Outcome::Draw);
        assert_eq!(m.scores, starting);
    }

    // ---- Dealer rotation (FR-M2) -----------------------------------

    #[test]
    fn a_dealer_win_keeps_the_dealer() {
        let mut m = fresh();
        m.record(&win(Seat::East, zero_sum(Seat::East)));
        assert_eq!(m.dealer, Seat::East, "first dealer win (連莊)");
        m.record(&win(Seat::East, zero_sum(Seat::East)));
        assert_eq!(m.dealer, Seat::East, "second consecutive dealer win");
    }

    #[test]
    fn a_non_dealer_win_rotates_the_dealer() {
        let mut m = fresh();
        // East is dealer; each hand is won by the next seat, so the
        // deal walks counter-clockwise around the table and back.
        m.record(&win(Seat::South, zero_sum(Seat::South)));
        assert_eq!(m.dealer, Seat::South);
        m.record(&win(Seat::West, zero_sum(Seat::West)));
        assert_eq!(m.dealer, Seat::West);
        m.record(&win(Seat::North, zero_sum(Seat::North)));
        assert_eq!(m.dealer, Seat::North);
        m.record(&win(Seat::East, zero_sum(Seat::East)));
        assert_eq!(m.dealer, Seat::East, "wraps back to East");
    }

    /// N1 trip test: a hand-constructed non-zero-sum outcome must
    /// fail loudly (the FR-E2 standard for corruption-prone
    /// invariants — not silently shift the score sum in release).
    #[test]
    #[should_panic(expected = "outcome transfers must be zero-sum")]
    fn record_panics_on_a_non_zero_sum_outcome() {
        let mut m = fresh();
        let mut t = zero_sum(Seat::East);
        t[Seat::East.index()] = Points::new(4); // +1 overall: not zero-sum
        m.record(&win(Seat::East, t));
    }

    #[test]
    fn the_deal_passes_to_the_next_seat_not_the_winner() {
        // FR-M2: the deal walks one seat counter-clockwise from the
        // DEALER on a non-dealer win — it does not jump to the
        // winner. The previous rotation test only pins the weaker
        // reading (winner == next at every step); this one pins the
        // stronger one, where winner != next.
        let mut m = fresh();
        // East is dealer; North (two seats away) wins. A
        // "winner becomes dealer" regression would put North in the
        // deal; the rule puts South.
        m.record(&win(Seat::North, zero_sum(Seat::North)));
        assert_eq!(
            m.dealer,
            Seat::South,
            "the deal walks one seat CCW, not to the winner"
        );
        // South is dealer; West wins. Here winner == next, so both
        // readings agree (kept as the control row).
        m.record(&win(Seat::West, zero_sum(Seat::West)));
        assert_eq!(m.dealer, Seat::West, "winner == next — both readings agree");
        // West is dealer; East (the original dealer, three seats
        // away) wins. "Winner becomes dealer" would put East in the
        // deal; the rule puts North.
        m.record(&win(Seat::East, zero_sum(Seat::East)));
        assert_eq!(m.dealer, Seat::North, "again next, not the winner");
    }

    /// A 一炮多響-style win for `a` and `b` with the given
    /// transfers.
    fn multi_win(a: Seat, b: Seat, transfers: [Points; 4]) -> Outcome {
        Outcome::Win {
            winners: vec![
                Winner {
                    winner: a,
                    items: Vec::new(),
                    total: 3,
                    points: Points::new(8),
                },
                Winner {
                    winner: b,
                    items: Vec::new(),
                    total: 3,
                    points: Points::new(8),
                },
            ],
            transfers,
        }
    }

    #[test]
    fn the_dealer_stays_only_if_the_dealer_is_among_the_winners() {
        let mut m = fresh();
        // East is dealer and among the winners of a two-winner ron
        // (East + North) → the deal stays.
        m.record(&multi_win(Seat::East, Seat::North, zero_sum(Seat::East)));
        assert_eq!(m.dealer, Seat::East, "dealer among the winners → stays");
        // East stays dealer; a two-winner ron for North + West
        // (dealer absent; NEITHER is South, the next seat) → the
        // deal walks one seat to South. A "first-listed winner
        // becomes dealer" regression would put North in the deal.
        m.record(&multi_win(Seat::North, Seat::West, zero_sum(Seat::North)));
        assert_eq!(
            m.dealer,
            Seat::South,
            "dealer absent from the winners → rotates"
        );
    }

    #[test]
    fn draw_keeps_the_dealer_iff_the_flag_is_set() {
        let staying = Ruleset {
            dealer_stays_on_draw: true,
            ..Ruleset::default()
        };
        let rotating = Ruleset {
            dealer_stays_on_draw: false,
            ..Ruleset::default()
        };

        let mut m_stay = Match::new(staying, Seat::East, Honor::East, [Points::new(0); 4]);
        m_stay.record(&Outcome::Draw);
        assert_eq!(
            m_stay.dealer,
            Seat::East,
            "dealer_stays_on_draw = true: the dealer keeps the deal"
        );

        let mut m_rotate = Match::new(rotating, Seat::East, Honor::East, [Points::new(0); 4]);
        m_rotate.record(&Outcome::Draw);
        assert_eq!(
            m_rotate.dealer,
            Seat::South,
            "dealer_stays_on_draw = false: the deal passes counter-clockwise"
        );
    }

    // ---- Prevailing wind (FR-M3) -----------------------------------

    #[test]
    fn wind_advances_after_four_distinct_dealers() {
        let mut m = fresh();
        // No stays: each of the four seats deals exactly once in the
        // East round, then the wind advances.
        m.record(&win(Seat::South, zero_sum(Seat::South)));
        assert_eq!(m.round_wind, Honor::East);
        assert_eq!(m.dealer, Seat::South);
        assert_eq!(m.hands_in_wind, 1);

        m.record(&win(Seat::West, zero_sum(Seat::West)));
        assert_eq!(m.round_wind, Honor::East);
        assert_eq!(m.dealer, Seat::West);
        assert_eq!(m.hands_in_wind, 2);

        m.record(&win(Seat::North, zero_sum(Seat::North)));
        assert_eq!(m.round_wind, Honor::East);
        assert_eq!(m.dealer, Seat::North);
        assert_eq!(m.hands_in_wind, 3);

        // North is the 4th distinct dealer; after its hand the wind
        // advances and the count resets.
        m.record(&win(Seat::East, zero_sum(Seat::East)));
        assert_eq!(
            m.round_wind,
            Honor::South,
            "wind advances after the 4th distinct dealer"
        );
        assert_eq!(
            m.dealer,
            Seat::East,
            "the deal wraps to East for the new wind"
        );
        assert_eq!(m.hands_in_wind, 0, "the per-wind count resets");
    }

    #[test]
    fn dealer_stays_in_the_middle_do_not_reset_or_extend_the_wind() {
        let mut m = fresh();
        // A scripted East round with a dealer stay (連莊) at every seat
        // as it becomes the distinct dealer. The stays must neither
        // reset nor extend the distinct-dealer count past the rule: the
        // wind advances on the first hand *after* the 4th distinct
        // dealer's completed hand, and no earlier.
        //
        // Hand 1: East (1st distinct) wins — 連莊.
        m.record(&win(Seat::East, zero_sum(Seat::East)));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::East, Honor::East, 1)
        );
        // Hand 2: East again; South wins — rotate, South not yet dealt.
        m.record(&win(Seat::South, zero_sum(Seat::South)));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::South, Honor::East, 1)
        );
        // Hand 3: South (2nd distinct) wins — 連莊.
        m.record(&win(Seat::South, zero_sum(Seat::South)));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::South, Honor::East, 2)
        );
        // Hand 4: South again; West wins — rotate.
        m.record(&win(Seat::West, zero_sum(Seat::West)));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::West, Honor::East, 2)
        );
        // Hand 5: West (3rd distinct) wins — 連莊.
        m.record(&win(Seat::West, zero_sum(Seat::West)));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::West, Honor::East, 3)
        );
        // Hand 6: West again; North wins — rotate.
        m.record(&win(Seat::North, zero_sum(Seat::North)));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::North, Honor::East, 3)
        );
        // Hand 7: North (4th distinct) wins — 連莊; the wind is now due.
        m.record(&win(Seat::North, zero_sum(Seat::North)));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::North, Honor::South, 0),
            "wind advances on the next hand; the 4th dealer still deals it"
        );

        // Hand 8: the first hand of the South round, still dealt by
        // North (its 連莊 carried over).
        let setup = m.next_setup(wall());
        assert_eq!(setup.dealer, Seat::North);
        assert_eq!(setup.round_wind, Honor::South);
    }

    #[test]
    fn a_consecutive_win_by_the_fourth_distinct_dealer_advances_on_the_following_hand() {
        let mut m = fresh();
        // East round, no stays until the boundary: East, South, West
        // each deal once (3 distinct dealers).
        m.record(&win(Seat::South, zero_sum(Seat::South)));
        m.record(&win(Seat::West, zero_sum(Seat::West)));
        m.record(&win(Seat::North, zero_sum(Seat::North)));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::North, Honor::East, 3)
        );

        // North (4th distinct) wins (連莊). The wind advances on the
        // following hand, which North still deals.
        m.record(&win(Seat::North, zero_sum(Seat::North)));
        assert_eq!(m.round_wind, Honor::South);
        assert_eq!(m.dealer, Seat::North);
        let setup = m.next_setup(wall());
        assert_eq!(setup.dealer, Seat::North);
        assert_eq!(setup.round_wind, Honor::South);
    }

    #[test]
    fn a_draw_stay_at_the_boundary_keeps_the_dealer_and_advances_the_wind() {
        let staying = Ruleset {
            dealer_stays_on_draw: true,
            ..Ruleset::default()
        };
        let mut m = Match::new(staying, Seat::East, Honor::East, [Points::new(0); 4]);
        // Build up to North as the 4th distinct dealer (3 distinct so
        // far: East, South, West).
        m.record(&Outcome::Draw); // East deals, draw-stay.
        assert_eq!((m.dealer, m.hands_in_wind), (Seat::East, 1));
        m.record(&win(Seat::South, zero_sum(Seat::South))); // rotate to South.
        m.record(&Outcome::Draw); // South deals, draw-stay.
        assert_eq!((m.dealer, m.hands_in_wind), (Seat::South, 2));
        m.record(&win(Seat::West, zero_sum(Seat::West))); // rotate to West.
        m.record(&Outcome::Draw); // West deals, draw-stay.
        assert_eq!((m.dealer, m.hands_in_wind), (Seat::West, 3));
        m.record(&win(Seat::North, zero_sum(Seat::North))); // rotate to North.
        assert_eq!((m.dealer, m.hands_in_wind), (Seat::North, 3));

        // North (4th distinct) draws; the draw-stay keeps North dealer,
        // and the wind advances on the following hand.
        m.record(&Outcome::Draw);
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::North, Honor::South, 0),
            "draw-stay at the boundary: dealer stays, wind advances"
        );
    }

    #[test]
    fn a_draw_at_the_boundary_without_the_flag_rotates_and_advances_the_wind() {
        let rotating = Ruleset {
            dealer_stays_on_draw: false,
            ..Ruleset::default()
        };
        let mut m = Match::new(rotating, Seat::East, Honor::East, [Points::new(0); 4]);
        // North becomes the 4th distinct dealer.
        m.record(&win(Seat::South, zero_sum(Seat::South)));
        m.record(&win(Seat::West, zero_sum(Seat::West)));
        m.record(&win(Seat::North, zero_sum(Seat::North)));
        assert_eq!((m.dealer, m.hands_in_wind), (Seat::North, 3));

        // North draws; with the flag off the deal rotates to East and
        // the wind advances.
        m.record(&Outcome::Draw);
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::East, Honor::South, 0),
            "draw without the flag: deal rotates, wind advances"
        );
    }

    #[test]
    fn the_wind_wraps_north_to_east() {
        let mut m = Match::new(
            Ruleset::default(),
            Seat::East,
            Honor::North,
            [Points::new(0); 4],
        );
        // A full North round: four distinct dealers, then wrap to East.
        m.record(&win(Seat::South, zero_sum(Seat::South)));
        m.record(&win(Seat::West, zero_sum(Seat::West)));
        m.record(&win(Seat::North, zero_sum(Seat::North)));
        m.record(&win(Seat::East, zero_sum(Seat::East)));
        assert_eq!(
            m.round_wind,
            Honor::East,
            "the wind wraps North → East at the end of a game"
        );
    }

    // ---- False-win replay (FR-M4, D9) ------------------------------

    #[test]
    fn a_false_win_applies_the_penalty_and_sets_replay_pending() {
        let mut m = fresh();
        let penalty = [
            Points::new(-12),
            Points::new(4),
            Points::new(4),
            Points::new(4),
        ];
        m.record(&false_win(Seat::East, penalty));
        assert_eq!(m.scores, penalty, "the penalty is applied at record (D9)");
        assert_eq!(m.dealer, Seat::East, "the dealer is unchanged");
        assert_eq!(m.round_wind, Honor::East, "the wind is unchanged");
        assert_eq!(
            m.hands_in_wind, 0,
            "a false hand does not advance the wind count"
        );
        assert!(m.replay_pending, "the replay is pending");
        assert_eq!(
            m.hands_played, 1,
            "the false hand counts as one recorded outcome"
        );
    }

    #[test]
    fn the_replay_setup_is_identical_and_clears_the_flag() {
        let mut m = fresh();
        let penalty = [
            Points::new(-12),
            Points::new(4),
            Points::new(4),
            Points::new(4),
        ];
        m.record(&false_win(Seat::East, penalty));

        // The replay setup is structurally identical to the false
        // hand's: same dealer/wind, post-penalty scores. The caller
        // re-supplies the same wall.
        let setup = m.next_setup(wall());
        assert_eq!(setup.dealer, Seat::East);
        assert_eq!(setup.round_wind, Honor::East);
        assert_eq!(
            setup.scores, penalty,
            "the replay starts from the post-penalty scores (D9)"
        );
        assert!(
            !m.replay_pending,
            "the flag is cleared once the replay setup is issued"
        );
    }

    #[test]
    fn the_hand_after_the_replay_is_normal() {
        let mut m = fresh();
        let penalty = [
            Points::new(-12),
            Points::new(4),
            Points::new(4),
            Points::new(4),
        ];
        // The false hand, then its replay (a dealer win on the
        // re-dealt wall).
        m.record(&false_win(Seat::East, penalty));
        let replay_setup = m.next_setup(wall());
        assert!(replay_setup.scores == penalty);
        m.record(&win(Seat::East, zero_sum(Seat::East)));

        // The hand after the replay is a normal East-round hand: only
        // one distinct dealer (East) has completed a hand in the wind.
        let setup = m.next_setup(wall());
        assert_eq!(
            setup.dealer,
            Seat::East,
            "East's 連莊 on the replay keeps the deal"
        );
        assert_eq!(setup.round_wind, Honor::East, "the wind is still East");
        assert_eq!(m.hands_in_wind, 1);
        assert_eq!(
            m.hands_played, 2,
            "false hand + replay = 2 recorded outcomes"
        );
    }

    #[test]
    fn a_false_hand_does_not_double_count_the_wind() {
        let mut m = fresh();
        // North is about to be the 4th distinct dealer; it declares a
        // false win first. The false hand must not advance the wind —
        // only the replayed hand counts.
        m.record(&win(Seat::South, zero_sum(Seat::South)));
        m.record(&win(Seat::West, zero_sum(Seat::West)));
        m.record(&win(Seat::North, zero_sum(Seat::North)));
        assert_eq!((m.dealer, m.hands_in_wind), (Seat::North, 3));

        // North's false win: penalty applied, no wind advance.
        m.record(&false_win(
            Seat::North,
            [
                Points::new(-12),
                Points::new(4),
                Points::new(4),
                Points::new(4),
            ],
        ));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::North, Honor::East, 3),
            "the false hand leaves dealer/wind/count untouched"
        );

        // The replayed hand completes the East round: North (4th
        // distinct) loses, so the wind advances and the deal rotates.
        m.next_setup(wall()); // issue the replay setup
        m.record(&win(Seat::East, zero_sum(Seat::East)));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::East, Honor::South, 0),
            "the replayed hand — not the false one — counts for FR-M3"
        );
    }

    // ---- Invariants -------------------------------------------------

    #[test]
    fn the_score_sum_is_preserved_across_every_outcome() {
        let mut m = Match::new(
            Ruleset::default(),
            Seat::East,
            Honor::East,
            [
                Points::new(10),
                Points::new(-4),
                Points::new(3),
                Points::new(-9),
            ],
        );
        let initial = sum(&m.scores);
        assert_eq!(initial, 0);

        let outcomes = [
            win(Seat::East, zero_sum(Seat::East)),
            Outcome::Draw,
            false_win(Seat::South, zero_sum(Seat::South)),
            win(Seat::West, zero_sum(Seat::West)),
            Outcome::Draw,
            win(Seat::North, zero_sum(Seat::North)),
        ];
        for outcome in &outcomes {
            m.record(outcome);
            assert_eq!(
                sum(&m.scores),
                initial,
                "every recorded transfer is zero-sum, so the total is preserved"
            );
        }
    }

    #[test]
    fn no_panic_on_any_outcome_sequence() {
        let mut m = Match::new(
            Ruleset::default(),
            Seat::East,
            Honor::East,
            [
                Points::new(100),
                Points::new(-60),
                Points::new(10),
                Points::new(-50),
            ],
        );
        let initial = sum(&m.scores);

        // Cycle every outcome type (wins by each seat, draws, and
        // false wins) over a long run. Any panic — including a
        // debug-asserted invariant violation — fails the test.
        for i in 0..300 {
            let outcome = match i % 7 {
                0 => win(Seat::East, zero_sum(Seat::East)),
                1 => win(Seat::South, zero_sum(Seat::South)),
                2 => win(Seat::West, zero_sum(Seat::West)),
                3 => win(Seat::North, zero_sum(Seat::North)),
                4 => Outcome::Draw,
                5 => false_win(Seat::East, zero_sum(Seat::East)),
                _ => false_win(Seat::North, zero_sum(Seat::North)),
            };
            m.record(&outcome);
            assert_eq!(sum(&m.scores), initial);
            assert!(is_wind(m.round_wind));
            assert!(m.hands_in_wind < 4);
        }
    }

    #[test]
    fn hands_played_counts_each_recorded_outcome() {
        let mut m = fresh();
        assert_eq!(m.hands_played(), 0);
        m.record(&Outcome::Draw);
        assert_eq!(m.hands_played(), 1);
        m.record(&false_win(Seat::East, zero_sum(Seat::East)));
        assert_eq!(m.hands_played(), 2, "the false hand counts");
        m.record(&win(Seat::East, zero_sum(Seat::East)));
        assert_eq!(m.hands_played(), 3, "the replay counts as a separate hand");
    }

    // ---- Game termination (FR-M3) and the AC-8 fixture -------------

    /// Shorthand for the trace tables: `Points::new`.
    fn pts(quarter_points: i64) -> Points {
        Points::new(quarter_points)
    }

    /// The score transfer an outcome applies at `record` (FR-M1):
    /// the win's transfers, the false win's penalty, or nothing for a
    /// draw.
    fn outcome_transfers(outcome: &Outcome) -> Option<[Points; 4]> {
        match outcome {
            Outcome::Win { transfers, .. } => Some(*transfers),
            Outcome::FalseWin { penalty, .. } => Some(*penalty),
            Outcome::Draw => None,
        }
    }

    /// One row of a hand-by-hand trace: the entering wind/dealer
    /// (asserted on the issued setup, with the entering scores)
    /// and the expected post-hand state.
    struct Row {
        wind: Honor,
        dealer: Seat,
        outcome: Outcome,
        wind_after: Honor,
        dealer_after: Seat,
        hands_in_wind_after: u8,
        scores_after: [Points; 4],
        game_over_after: bool,
    }

    #[test]
    fn game_over_flips_exactly_when_the_fourth_wind_completes() {
        let mut m = fresh();

        // The first three winds, no stays: each completes in exactly
        // four hands (four distinct dealers), and the game is not
        // over after any of them.
        for wind in [Honor::East, Honor::South, Honor::West] {
            assert_eq!(m.round_wind, wind);
            for _ in 0..4 {
                let dealer = m.dealer;
                m.record(&win(dealer.next(), zero_sum(dealer.next())));
            }
            assert!(!m.game_over(), "not over after the {wind:?} wind");
        }
        assert_eq!(m.round_wind, Honor::North, "the North round begins");
        assert_eq!(m.hands_played(), 12);

        // The North round, with dealer stays (連莊) at every seat:
        // the 4th distinct dealer (North) wins and stays, so the flip
        // lands on recorded hand 19 — well past the 16-hand lower
        // bound, proving the hand count is not the trigger.
        // Row: (dealer in, outcome, dealer out, wind out,
        // hands_in_wind out, game_over out).
        let north_round: [(Seat, Outcome, Seat, Honor, u8, bool); 7] = [
            (
                Seat::East,
                win(Seat::East, zero_sum(Seat::East)),
                Seat::East,
                Honor::North,
                1,
                false,
            ),
            (
                Seat::East,
                win(Seat::South, zero_sum(Seat::South)),
                Seat::South,
                Honor::North,
                1,
                false,
            ),
            (
                Seat::South,
                win(Seat::South, zero_sum(Seat::South)),
                Seat::South,
                Honor::North,
                2,
                false,
            ),
            (
                Seat::South,
                win(Seat::West, zero_sum(Seat::West)),
                Seat::West,
                Honor::North,
                2,
                false,
            ),
            (
                Seat::West,
                win(Seat::West, zero_sum(Seat::West)),
                Seat::West,
                Honor::North,
                3,
                false,
            ),
            (
                Seat::West,
                win(Seat::North, zero_sum(Seat::North)),
                Seat::North,
                Honor::North,
                3,
                false,
            ),
            (
                Seat::North,
                win(Seat::North, zero_sum(Seat::North)),
                Seat::North,
                Honor::East,
                0,
                true,
            ),
        ];
        for (i, (dealer_in, outcome, dealer_out, wind_out, hiw_out, over_out)) in
            north_round.iter().enumerate()
        {
            let hand_no = 13 + i;
            assert_eq!(m.dealer, *dealer_in, "hand {hand_no} entering dealer");
            m.record(outcome);
            assert_eq!(m.dealer, *dealer_out, "hand {hand_no} dealer");
            assert_eq!(m.round_wind, *wind_out, "hand {hand_no} wind");
            assert_eq!(m.hands_in_wind, *hiw_out, "hand {hand_no} wind count");
            assert_eq!(
                m.game_over(),
                *over_out,
                "hand {hand_no}: the flip is exact"
            );
        }
        assert_eq!(
            m.hands_played(),
            19,
            "the flip lands on recorded hand 19, not on a 16-hand count"
        );

        // The match keeps working past termination: the wind has
        // wrapped to East and North's 連莊 still deals this hand.
        m.record(&win(Seat::East, zero_sum(Seat::East)));
        assert!(m.game_over(), "true stays true");
        assert_eq!(
            m.round_wind,
            Honor::East,
            "the wind wrapped and keeps running"
        );
        assert_eq!(
            m.dealer,
            Seat::East,
            "North's stay carried over; East's win rotates"
        );
        assert_eq!(m.hands_in_wind, 1, "the new wind counts from zero");
        assert_eq!(m.hands_played(), 20, "19 hands to the flip + 1 after");
    }

    /// The AC-8 centerpiece: one scripted "one East" (a full game),
    /// hand by hand. The table pins, for every hand, the entering
    /// wind/dealer (asserted on the issued setup, with the entering
    /// scores) and the post-hand wind/dealer/scores/wind-count/
    /// termination. Woven in: dealer-stay chains — two of them
    /// spanning a wind boundary (the 4th distinct dealer wins and
    /// stays, so the new wind opens on the same dealer) — a draw
    /// under `dealer_stays_on_draw: true`, and a false-win replay
    /// mid-game (penalty applied; the replay setup is identical —
    /// same wind/dealer, post-penalty scores; the wind count advances
    /// once, not twice).
    #[test]
    fn a_full_one_east_game_traces_wind_dealer_and_scores_exactly() {
        // Non-flat entry scores (zero-sum) so the trace cannot pass by
        // coincidence with a zero-start.
        let entry: [Points; 4] = [pts(100), pts(-60), pts(10), pts(-50)];
        let mut m = Match::new(Ruleset::default(), Seat::East, Honor::East, entry);

        // Hand # is the row index + 1. Columns: entering wind,
        // entering dealer, outcome (with its exact transfers), post-hand
        // wind, post-hand dealer, post-hand hands_in_wind, post-hand
        // scores, post-hand game_over.
        let rows: [Row; 23] = [
            // ---- East round --------------------------------------
            // E stays (chain); S wins.
            Row {
                wind: Honor::East,
                dealer: Seat::East,
                outcome: win(Seat::East, [pts(3), pts(-1), pts(-1), pts(-1)]),
                wind_after: Honor::East,
                dealer_after: Seat::East,
                hands_in_wind_after: 1,
                scores_after: [pts(103), pts(-61), pts(9), pts(-51)],
                game_over_after: false,
            },
            Row {
                wind: Honor::East,
                dealer: Seat::East,
                outcome: win(Seat::South, [pts(-2), pts(6), pts(-2), pts(-2)]),
                wind_after: Honor::East,
                dealer_after: Seat::South,
                hands_in_wind_after: 1,
                scores_after: [pts(101), pts(-55), pts(7), pts(-53)],
                game_over_after: false,
            },
            // S stays (chain); then a draw under the default
            // `dealer_stays_on_draw: true` — S keeps the deal.
            Row {
                wind: Honor::East,
                dealer: Seat::South,
                outcome: win(Seat::South, [pts(-3), pts(9), pts(-3), pts(-3)]),
                wind_after: Honor::East,
                dealer_after: Seat::South,
                hands_in_wind_after: 2,
                scores_after: [pts(98), pts(-46), pts(4), pts(-56)],
                game_over_after: false,
            },
            Row {
                wind: Honor::East,
                dealer: Seat::South,
                outcome: Outcome::Draw,
                wind_after: Honor::East,
                dealer_after: Seat::South,
                hands_in_wind_after: 2,
                scores_after: [pts(98), pts(-46), pts(4), pts(-56)],
                game_over_after: false,
            },
            Row {
                wind: Honor::East,
                dealer: Seat::South,
                outcome: win(Seat::West, [pts(-4), pts(-4), pts(12), pts(-4)]),
                wind_after: Honor::East,
                dealer_after: Seat::West,
                hands_in_wind_after: 2,
                scores_after: [pts(94), pts(-50), pts(16), pts(-60)],
                game_over_after: false,
            },
            // W stays (chain).
            Row {
                wind: Honor::East,
                dealer: Seat::West,
                outcome: win(Seat::West, [pts(-5), pts(-5), pts(15), pts(-5)]),
                wind_after: Honor::East,
                dealer_after: Seat::West,
                hands_in_wind_after: 3,
                scores_after: [pts(89), pts(-55), pts(31), pts(-65)],
                game_over_after: false,
            },
            Row {
                wind: Honor::East,
                dealer: Seat::West,
                outcome: win(Seat::North, [pts(-2), pts(-2), pts(-2), pts(6)]),
                wind_after: Honor::East,
                dealer_after: Seat::North,
                hands_in_wind_after: 3,
                scores_after: [pts(87), pts(-57), pts(29), pts(-59)],
                game_over_after: false,
            },
            // Boundary: N (4th distinct dealer) wins and stays — the
            // South round opens on the SAME dealer, N.
            Row {
                wind: Honor::East,
                dealer: Seat::North,
                outcome: win(Seat::North, [pts(-7), pts(-7), pts(-7), pts(21)]),
                wind_after: Honor::South,
                dealer_after: Seat::North,
                hands_in_wind_after: 0,
                scores_after: [pts(80), pts(-64), pts(22), pts(-38)],
                game_over_after: false,
            },
            // ---- South round (opens on N's stay) ------------------
            Row {
                wind: Honor::South,
                dealer: Seat::North,
                outcome: win(Seat::East, [pts(18), pts(-6), pts(-6), pts(-6)]),
                wind_after: Honor::South,
                dealer_after: Seat::East,
                hands_in_wind_after: 1,
                scores_after: [pts(98), pts(-70), pts(16), pts(-44)],
                game_over_after: false,
            },
            // E stays (chain).
            Row {
                wind: Honor::South,
                dealer: Seat::East,
                outcome: win(Seat::East, [pts(24), pts(-8), pts(-8), pts(-8)]),
                wind_after: Honor::South,
                dealer_after: Seat::East,
                hands_in_wind_after: 2,
                scores_after: [pts(122), pts(-78), pts(8), pts(-52)],
                game_over_after: false,
            },
            Row {
                wind: Honor::South,
                dealer: Seat::East,
                outcome: win(Seat::South, [pts(-10), pts(30), pts(-10), pts(-10)]),
                wind_after: Honor::South,
                dealer_after: Seat::South,
                hands_in_wind_after: 2,
                scores_after: [pts(112), pts(-48), pts(-2), pts(-62)],
                game_over_after: false,
            },
            // FALSE WIN by S: the penalty is applied at record (D9);
            // dealer/wind/wind-count are untouched and the replay is
            // pending.
            Row {
                wind: Honor::South,
                dealer: Seat::South,
                outcome: false_win(Seat::South, [pts(4), pts(-12), pts(4), pts(4)]),
                wind_after: Honor::South,
                dealer_after: Seat::South,
                hands_in_wind_after: 2,
                scores_after: [pts(116), pts(-60), pts(2), pts(-58)],
                game_over_after: false,
            },
            // REPLAY: the setup is identical — same wind/dealer, and
            // the entry scores are the post-penalty scores above. The
            // hand completes normally and the wind count advances once
            // (2 → 3), not twice.
            Row {
                wind: Honor::South,
                dealer: Seat::South,
                outcome: win(Seat::West, [pts(-11), pts(-11), pts(33), pts(-11)]),
                wind_after: Honor::South,
                dealer_after: Seat::West,
                hands_in_wind_after: 3,
                scores_after: [pts(105), pts(-71), pts(35), pts(-69)],
                game_over_after: false,
            },
            // Boundary: W (4th distinct dealer of the South round) wins
            // and stays — the West round opens on W.
            Row {
                wind: Honor::South,
                dealer: Seat::West,
                outcome: win(Seat::West, [pts(-12), pts(-12), pts(36), pts(-12)]),
                wind_after: Honor::West,
                dealer_after: Seat::West,
                hands_in_wind_after: 0,
                scores_after: [pts(93), pts(-83), pts(71), pts(-81)],
                game_over_after: false,
            },
            // ---- West round (opens on W's stay) -------------------
            Row {
                wind: Honor::West,
                dealer: Seat::West,
                outcome: win(Seat::North, [pts(-3), pts(-3), pts(-3), pts(9)]),
                wind_after: Honor::West,
                dealer_after: Seat::North,
                hands_in_wind_after: 1,
                scores_after: [pts(90), pts(-86), pts(68), pts(-72)],
                game_over_after: false,
            },
            // N stays (chain).
            Row {
                wind: Honor::West,
                dealer: Seat::North,
                outcome: win(Seat::North, [pts(-4), pts(-4), pts(-4), pts(12)]),
                wind_after: Honor::West,
                dealer_after: Seat::North,
                hands_in_wind_after: 2,
                scores_after: [pts(86), pts(-90), pts(64), pts(-60)],
                game_over_after: false,
            },
            Row {
                wind: Honor::West,
                dealer: Seat::North,
                outcome: win(Seat::East, [pts(15), pts(-5), pts(-5), pts(-5)]),
                wind_after: Honor::West,
                dealer_after: Seat::East,
                hands_in_wind_after: 2,
                scores_after: [pts(101), pts(-95), pts(59), pts(-65)],
                game_over_after: false,
            },
            Row {
                wind: Honor::West,
                dealer: Seat::East,
                outcome: win(Seat::South, [pts(-2), pts(6), pts(-2), pts(-2)]),
                wind_after: Honor::West,
                dealer_after: Seat::South,
                hands_in_wind_after: 3,
                scores_after: [pts(99), pts(-89), pts(57), pts(-67)],
                game_over_after: false,
            },
            // Boundary: S (the West round's 4th distinct dealer) wins
            // and stays — the North round opens on the SAME dealer, S.
            Row {
                wind: Honor::West,
                dealer: Seat::South,
                outcome: win(Seat::South, [pts(-4), pts(12), pts(-4), pts(-4)]),
                wind_after: Honor::North,
                dealer_after: Seat::South,
                hands_in_wind_after: 0,
                scores_after: [pts(95), pts(-77), pts(53), pts(-71)],
                game_over_after: false,
            },
            // ---- North round (opens on S's stay) ------------------
            Row {
                wind: Honor::North,
                dealer: Seat::South,
                outcome: win(Seat::West, [pts(-6), pts(-6), pts(18), pts(-6)]),
                wind_after: Honor::North,
                dealer_after: Seat::West,
                hands_in_wind_after: 1,
                scores_after: [pts(89), pts(-83), pts(71), pts(-77)],
                game_over_after: false,
            },
            Row {
                wind: Honor::North,
                dealer: Seat::West,
                outcome: win(Seat::North, [pts(-7), pts(-7), pts(-7), pts(21)]),
                wind_after: Honor::North,
                dealer_after: Seat::North,
                hands_in_wind_after: 2,
                scores_after: [pts(82), pts(-90), pts(64), pts(-56)],
                game_over_after: false,
            },
            Row {
                wind: Honor::North,
                dealer: Seat::North,
                outcome: win(Seat::East, [pts(24), pts(-8), pts(-8), pts(-8)]),
                wind_after: Honor::North,
                dealer_after: Seat::East,
                hands_in_wind_after: 3,
                scores_after: [pts(106), pts(-98), pts(56), pts(-64)],
                game_over_after: false,
            },
            // The flip: E (the North wind's 4th distinct dealer) wins
            // and stays. Four winds have completed — one "one East" —
            // so `game_over` becomes true HERE, and only here; the
            // wind wraps to East and E still deals the next hand.
            Row {
                wind: Honor::North,
                dealer: Seat::East,
                outcome: win(Seat::East, [pts(30), pts(-10), pts(-10), pts(-10)]),
                wind_after: Honor::East,
                dealer_after: Seat::East,
                hands_in_wind_after: 0,
                scores_after: [pts(136), pts(-108), pts(46), pts(-74)],
                game_over_after: true,
            },
        ];

        let mut entry_scores = entry;
        for (i, row) in rows.iter().enumerate() {
            let hand_no = i + 1;
            if let Some(transfers) = outcome_transfers(&row.outcome) {
                assert_eq!(sum(&transfers), 0, "hand {hand_no} transfers are zero-sum");
            }

            // The setup the match issues: entering wind/dealer/scores.
            // (The replay row's entry scores are the post-penalty
            // scores — D9, asserted by the same check.)
            let setup = m.next_setup(wall());
            assert_eq!(setup.round_wind, row.wind, "hand {hand_no} entering wind");
            assert_eq!(setup.dealer, row.dealer, "hand {hand_no} entering dealer");
            assert_eq!(setup.scores, entry_scores, "hand {hand_no} entering scores");

            m.record(&row.outcome);
            assert_eq!(m.round_wind, row.wind_after, "hand {hand_no} wind");
            assert_eq!(m.dealer, row.dealer_after, "hand {hand_no} dealer");
            assert_eq!(
                m.hands_in_wind, row.hands_in_wind_after,
                "hand {hand_no} wind count"
            );
            assert_eq!(m.scores, row.scores_after, "hand {hand_no} scores");
            assert_eq!(
                m.game_over(),
                row.game_over_after,
                "hand {hand_no} game over — the flip is exact"
            );
            if matches!(row.outcome, Outcome::FalseWin { .. }) {
                assert!(m.replay_pending, "hand {hand_no}: the replay is pending");
            }
            entry_scores = row.scores_after;
        }

        assert!(m.game_over(), "one 'one East' is complete");
        assert_eq!(
            m.hands_played(),
            23,
            "23 recorded hands: 16 distinct-dealer completions + 6 stays + 1 false hand"
        );

        // The match keeps working after termination: the wind wrapped
        // to East and E's 連莊 still deals this hand.
        let setup = m.next_setup(wall());
        assert_eq!(setup.round_wind, Honor::East, "the wind wrapped");
        assert_eq!(setup.dealer, Seat::East, "the boundary stay carried over");
        assert_eq!(setup.scores, entry_scores);
        let extra = win(Seat::South, [pts(-4), pts(12), pts(-4), pts(-4)]);
        m.record(&extra);
        assert_eq!(m.round_wind, Honor::East);
        assert_eq!(m.dealer, Seat::South, "S's win rotates the deal");
        assert_eq!(m.hands_in_wind, 1, "the new wind counts from zero");
        assert!(m.game_over(), "true stays true after termination");

        // Independent zero-sum check: the final scores equal the entry
        // scores plus the sum of every transfer applied — computed
        // here straight from the table, without touching the match's
        // bookkeeping.
        let mut total: [Points; 4] = [Points::new(0); 4];
        for row in &rows {
            if let Some(transfers) = outcome_transfers(&row.outcome) {
                for (acc, delta) in total.iter_mut().zip(transfers.iter()) {
                    *acc += *delta;
                }
            }
        }
        if let Some(transfers) = outcome_transfers(&extra) {
            for (acc, delta) in total.iter_mut().zip(transfers.iter()) {
                *acc += *delta;
            }
        }
        let expected_final: [Points; 4] = [
            entry[0] + total[0],
            entry[1] + total[1],
            entry[2] + total[2],
            entry[3] + total[3],
        ];
        assert_eq!(
            m.scores, expected_final,
            "final scores = entry scores + sum of all transfers applied"
        );
        assert_eq!(
            sum(&m.scores),
            sum(&entry),
            "every transfer is zero-sum, so the table total is preserved"
        );
    }

    /// Companion to the full-game fixture, which runs its draw under
    /// the default `dealer_stays_on_draw: true`: with the flag off, a
    /// draw rotates the deal — and the wind still advances on the
    /// fourth *distinct* dealer, not on the fourth hand.
    #[test]
    fn a_draw_under_the_flag_false_rotates_the_deal() {
        let rotating = Ruleset {
            dealer_stays_on_draw: false,
            ..Ruleset::default()
        };
        let mut m = Match::new(rotating, Seat::East, Honor::East, [Points::new(0); 4]);

        m.record(&Outcome::Draw);
        assert_eq!(
            (m.dealer, m.hands_in_wind),
            (Seat::South, 1),
            "the draw rotates the deal"
        );
        m.record(&Outcome::Draw);
        assert_eq!((m.dealer, m.hands_in_wind), (Seat::West, 2));
        m.record(&Outcome::Draw);
        assert_eq!((m.dealer, m.hands_in_wind), (Seat::North, 3));

        // North's draw is the 4th distinct dealer's hand: the deal
        // rotates and the wind advances.
        m.record(&Outcome::Draw);
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::East, Honor::South, 0),
            "4th distinct dealer: the wind advances on the draw too"
        );
        assert!(!m.game_over(), "only one wind is complete");

        // The South round opens on East; a win there rotates as usual.
        m.record(&win(Seat::South, zero_sum(Seat::South)));
        assert_eq!(
            (m.dealer, m.round_wind, m.hands_in_wind),
            (Seat::South, Honor::South, 1)
        );
    }

    /// Match → Engine smoke (AC-8 plumbing): the [`HandSetup`] the
    /// match builds is engine-legal — `Engine::begin_hand` accepts it.
    /// One hand, one outcome, recorded back into the match. No command
    /// driving.
    #[test]
    fn the_match_setup_is_engine_legal() {
        let mut m = fresh();
        let setup = m.next_setup(wall());
        let (engine, events) =
            Engine::begin_hand(setup).expect("the match-built setup must be engine-legal");

        // The deal (step 1) completed on the match's dealer/wind.
        assert_eq!(engine.state().dealer, Seat::East);
        assert_eq!(engine.state().round_wind, Honor::East);
        assert_eq!(events.first().expect("the deal emits events").seq, 1);
        assert_eq!(
            events[0].kind,
            EventKind::HandStarted {
                dealer: Seat::East,
                round_wind: Honor::East
            }
        );

        // One outcome, recorded back into the match.
        let transfers = [pts(3), pts(-1), pts(-1), pts(-1)];
        m.record(&win(Seat::East, transfers));
        assert_eq!(m.scores, transfers, "the match applied the same transfers");
        assert_eq!(m.dealer, Seat::East, "the dealer win keeps the deal");
        assert_eq!(m.round_wind, Honor::East);
    }
}
