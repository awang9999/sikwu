//! The REPL body: the match drive, the legal-command AIs, the shared
//! step application, and the `--auto` line-based full match.
//!
//! The interactive experience is the alternate-screen TUI in
//! [`crate::tui`] (stage 2): the fixed board frame, the hand row as
//! the selector with an underbracket, ←/→ + ⏎. Everything the TUI
//! reuses (the AIs, `apply_step`, the free-form parser, the glyph
//! helpers) is `pub(crate)`.
//!
//! Tile glyphs and colors live in [`crate::tiles`]: `box` (the
//! default) is box-drawn tiles — a 3×4-cell tile for the hand
//! (`┌──┐/│5m│/└──┘`) and compact codes (`5m`, `E`, `Rd`) for rivers,
//! melds, and the feed; its widths are exact on every terminal.
//! `english` is bracketed labels such as `[5 char]`, `[2 bamboo]`,
//! `[3 dots]`. Selectable with `--tiles <box|english>` — the starting
//! style only; `T` in the TUI switches between the two at runtime.
//! Either way the stable wire names (`1d`…`9m`, `E`, `R`, `Spring`, …)
//! never change; the engine and its wire format are untouched.

use std::time::Duration;

use crate::tiles::{self, Scheme};
use sikwu::Match;
use sikwu::command::{Command, KongKind};
use sikwu::engine::{CommandError, Engine};
use sikwu::event::EventKind;
use sikwu::hand::Seat;
use sikwu::meld::MeldKind;
use sikwu::observation::MeldView;
use sikwu::phase::{Outcome, Phase};
use sikwu::rules::Ruleset;
use sikwu::scoring::payout::Points;
use sikwu::tile::{Flower, Honor, Suit, TileId, TileKind};

/// The default seed (the "table dice" when no `--seed` is given —
/// the sim's default).
const DEFAULT_SEED: u64 = 0xC0FFEE;

// -------------------------------------------------------------------
// The PRNG (Vigna's SplitMix64) — copied from examples/sim.rs; the
// REPL's only source of randomness (the engine never shuffles or
// calls an RNG — NFR-1).
// -------------------------------------------------------------------

pub(crate) struct SplitMix64(u64);

impl SplitMix64 {
    /// A fresh stream from `seed` (the test module's constructor —
    /// the seed field is private to this module).
    #[cfg(test)]
    pub(crate) const fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next `u64` (the SplitMix64 finalizer).
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A uniform `u64` in `0..n` (modulo bias — fine for a demo).
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A random element of a non-empty `Copy` slice.
    pub(crate) fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }

    /// Fisher–Yates shuffle in place — the REPL's wall randomizer.
    pub(crate) fn shuffle(&mut self, tiles: &mut [TileId]) {
        for i in (1..tiles.len()).rev() {
            let j = self.below((i + 1) as u64) as usize;
            tiles.swap(i, j);
        }
    }
}

// -------------------------------------------------------------------
// Display helpers (all pure formatting — no game logic; the Debug
// forms of `Seat`/`Honor`/`Flower`/`FanName` are exactly the pinned
// names)
// -------------------------------------------------------------------

/// The seat's short name (the fixture convention: `E`/`S`/`W`/`N`).
pub(crate) fn seat_short(seat: Seat) -> &'static str {
    match seat {
        Seat::East => "E",
        Seat::South => "S",
        Seat::West => "W",
        Seat::North => "N",
    }
}

/// A run of tile IDs as their presentation under the scheme.
pub(crate) fn tiles_str(ids: &[TileId], scheme: Scheme) -> String {
    tiles::tiles(ids, scheme)
}

/// One exposed meld, as seen by the observer (the concealed-kong
/// opacity is already applied in the `MeldView` — a hidden kong
/// prints as `kong ?`).
pub(crate) fn meld_str(view: &MeldView, scheme: Scheme) -> String {
    let tile = view
        .tile
        .map(|k| tiles::tile(k, scheme))
        .unwrap_or_else(|| "?".to_string());
    let kind = match &view.kind {
        MeldKind::Chow(chow) => {
            let [a, b, c] = chow.tiles();
            format!(
                "chow {} {} {}",
                tiles::tile(a, scheme),
                tiles::tile(b, scheme),
                tiles::tile(c, scheme)
            )
        }
        MeldKind::Pung => format!("pung {tile}"),
        MeldKind::Kong { concealed } => {
            if *concealed {
                "kong (concealed)".to_string()
            } else {
                format!("kong {tile}")
            }
        }
    };
    match view.source {
        Some(seat) => format!("{kind} (from {seat:?})"),
        None => kind,
    }
}

/// A `Command` as a one-line feed entry (past tense, with the tile
/// from context where the command doesn't carry one).
pub(crate) fn cmd_feed(cmd: &Command, engine: &Engine, seat: Seat, scheme: Scheme) -> String {
    let current = engine.observe(seat).current_discard;
    match cmd {
        Command::Discard { tile, .. } => format!("discards {}", tiles::feed_tile(*tile, scheme)),
        Command::Tsumo { .. } => "declares a tsumo".to_string(),
        Command::Win { .. } => {
            let kind = if current.is_some() {
                "a ron on the discard"
            } else {
                "a rob of the kong"
            };
            format!("WINS — {kind}")
        }
        Command::Pung { .. } => {
            let tile = current
                .map(|(_, id)| tiles::feed_tile(id.kind(), scheme))
                .unwrap_or_default();
            format!("pungs {tile}")
        }
        Command::Chow { run, .. } => format!(
            "chows {} {} {}",
            tiles::feed_tile(run[0], scheme),
            tiles::feed_tile(run[1], scheme),
            tiles::feed_tile(run[2], scheme)
        ),
        Command::Kong { kind, tile, .. } => match kind {
            KongKind::Concealed => "declares a concealed kong".to_string(),
            KongKind::Added => format!(
                "adds a kong to the {} pung",
                tiles::feed_tile(*tile, scheme)
            ),
            KongKind::Open => format!("kongs the discarded {}", tiles::feed_tile(*tile, scheme)),
        },
        Command::Pass { .. } => "passes".to_string(),
    }
}

// -------------------------------------------------------------------
// The REPL
// -------------------------------------------------------------------

pub(crate) struct Repl {
    /// The AI dice + wall shuffler.
    pub(crate) rng: SplitMix64,
    /// The human's seat (`None` in `--auto` mode — then every
    /// observation is rendered from East's, which is identical in
    /// the public information it carries except for the concealed
    /// hand, which no one else's may show).
    pub(crate) human: Option<Seat>,
    /// The match layer (FR-M1..M4 bookkeeping).
    pub(crate) match_: Match,
    /// The wall just played (re-supplied verbatim for a false-win
    /// replay — FR-M4/D9: the caller re-supplies the same wall).
    pub(crate) last_wall: [TileId; 144],
    /// The hand number being played (1-based).
    pub(crate) hand_no: u64,
    /// The human's concealed hand (tile IDs) before the last applied
    /// step — the baseline the drawn-tile diff is computed against.
    /// (The public `Drew` event is tile-less by design, §11 privacy;
    /// the drawer learns the tile from its own observation.)
    pub(crate) prev_hand: Vec<TileId>,
    /// The tile the last applied step added to the human's hand — a
    /// head/tail draw, a flower replacement, or a kong replacement.
    /// Shown set apart from the sorted hand while the human holds the
    /// turn; `None` until the first such step of a hand.
    pub(crate) last_drawn: Option<TileKind>,
    /// The seat and tile of the last applied discard of this hand —
    /// the table's middle shows it as a full tile (the public
    /// observation carries it only while a claims phase is open, so
    /// the ordinary discard is tracked here, client-side).
    pub(crate) last_discard: Option<(Seat, TileKind)>,

    /// The tile presentation scheme (`--tiles`, client-side only).
    pub(crate) glyphs: Scheme,
    /// The CLI seed (the TUI's welcome frame).
    pub(crate) seed: u64,
    /// The TUI's event feed: the match's actions, newest last (the
    /// board frame shows the most recent three; `f` opens the whole
    /// log).
    pub(crate) feed: Vec<String>,
    /// Set when the user quits (mid-hand or at a pause).
    pub(crate) quit: bool,
    /// Set when the quit happened mid-hand (the closing frame's note).
    pub(crate) quit_mid_hand: bool,
    /// The engine's last rejection of a free-form slip — flashed in
    /// the TUI's action area at the next prompt.
    pub(crate) last_error: Option<String>,
    /// The terminal's current size in cells (columns × rows),
    /// queried at startup and updated on every resize event. The TUI
    /// sizes every frame to it; `--auto` line mode never reads it.
    pub(crate) term_w: usize,
    pub(crate) term_h: usize,
    /// The card-table pass that rendered the previous board frame —
    /// the sticky tier. It leads the pass order so the board's visual
    /// style stays stable across hands and while the rivers grow (a
    /// window that fits the card tier at the deal but not after the
    /// first meld would otherwise flip tiers every hand). Cleared on
    /// every window resize so the next frame re-picks the richest
    /// tier that fits the new size. TUI-only; `--auto` never reads
    /// it.
    pub(crate) sticky_pass: Option<usize>,
    /// The beat between the AIs' moves (the default 200 ms keeps the
    /// table readable — the AIs otherwise play back-to-back and the
    /// human misses the hand); zero with `--instant`. TUI-only; the
    /// `--auto` line mode never paces.
    pub(crate) ai_pace: Duration,
    /// The TUI's pulses are off by default (the `--flash` flag brings
    /// them back): the claim prompt and the short-wall count keep
    /// their marks but pulse bold ↔ dim only when asked. TUI-only;
    /// the `--auto` line mode never pulses.
    pub(crate) flash: bool,
}

impl Repl {
    /// The seat whose observation renders the board (the human — or
    /// East in `--auto` mode).
    pub(crate) fn viewer(&self) -> Seat {
        self.human.unwrap_or(Seat::East)
    }

    /// The phase header for the prompt (what is being decided, and
    /// the tile under claim when one is on the table).
    fn render_phase(&self, engine: &Engine) {
        let viewer = self.viewer();
        let obs = engine.observe(viewer);
        match obs.phase {
            sikwu::phase::PhasePublic::InTurn { seat, source } => {
                let label = match source {
                    sikwu::phase::TurnSource::Deal => "the deal (14 tiles)",
                    sikwu::phase::TurnSource::Head => "a head draw",
                    sikwu::phase::TurnSource::Tail => "a replacement draw",
                    sikwu::phase::TurnSource::Claim => "a claimed discard (discard only)",
                };
                if seat == viewer {
                    println!("  it's your turn — {label}");
                }
            }
            sikwu::phase::PhasePublic::ClaimsOpen { discard, from } => {
                println!(
                    "  {:?} just discarded {} — claims are open",
                    from,
                    tiles::feed_tile(discard.kind(), self.glyphs)
                );
            }
            sikwu::phase::PhasePublic::RobKongClaims { konger, tile } => {
                let kind = match tile {
                    Some(tile) => format!("a face-up kong of {tile}"),
                    None => "a concealed kong (the tile stays hidden)".to_string(),
                };
                println!("  {:?} declares {kind} — rob claims are open", konger);
            }
            sikwu::phase::PhasePublic::Terminal(_) | _ => {}
        }
    }

    /// The human's concealed hand before a step is applied (the
    /// baseline for the drawn-tile annotation). A no-op in `--auto`
    /// mode (no human seat).
    pub(crate) fn snapshot_human(&mut self, engine: &Engine) {
        if let Some(seat) = self.human {
            self.prev_hand = engine.observe(seat).hand.clone();
        }
    }

    /// After a step: if it added exactly one tile kind to the human's
    /// hand, that is the tile the next render shows set apart. A step
    /// adds at most one kind to a single seat's hand (a head/tail
    /// draw, a flower replacement, a kong replacement — or nothing on
    /// a claim turn, where the claimed tile goes to the face-up meld
    /// instead), so a multi-kind remainder means the baseline is stale
    /// and no annotation is recorded.
    pub(crate) fn note_drawn(&mut self, engine: &Engine) {
        let Some(seat) = self.human else {
            return;
        };
        let hand = engine.observe(seat).hand;
        let mut rest = self.prev_hand.clone();
        let mut added = Vec::new();
        for id in &hand {
            match rest.iter().position(|p| p.kind() == id.kind()) {
                Some(pos) => {
                    rest.remove(pos);
                }
                None => added.push(*id),
            }
        }
        self.last_drawn = (added.len() == 1).then(|| added[0].kind());
    }

    /// The tile to show set apart on the next render — only while the
    /// human holds the turn (a stale draw from an earlier turn must
    /// not be re-announced).
    pub(crate) fn drawn_tile(&self, engine: &Engine) -> Option<TileKind> {
        let human = self.human?;
        let in_turn = matches!(&engine.state().phase, Phase::InTurn { seat, .. } if *seat == human);
        self.last_drawn.filter(|_| in_turn)
    }

    /// Append a line to the TUI's event feed (the feed keeps the
    /// whole match — 200 lines — for the `f` log; the board frame
    /// shows the most recent three).
    pub(crate) fn feed_push(&mut self, line: String) {
        self.feed.push(line);
        if self.feed.len() > 200 {
            let drop = self.feed.len() - 200;
            self.feed.drain(..drop);
        }
    }

    /// Apply `cmd` as `seat` with the drawn-tile bookkeeping shared
    /// by both interfaces: the feed line is computed BEFORE the apply
    /// (a claim's context tile is gone once the phase advances), the
    /// human's baseline is snapshotted before, the drawn tile noted
    /// after, and the terminal-event/phase consistency is checked.
    ///
    /// `Ok`: the one-line feed entry, and whether it was a pass.
    /// `Err`: the engine's rejection — a command from
    /// `legal_commands` is never rejected (F1), so an `Err` here is a
    /// free-form slip in the TUI; the `--auto` path treats it as an
    /// F1 violation and panics.
    pub(crate) fn apply_step(
        &mut self,
        engine: &mut Engine,
        cmd: Command,
        seat: Seat,
    ) -> Result<(String, bool), CommandError> {
        let feed = cmd_feed(&cmd, engine, seat, self.glyphs);
        self.snapshot_human(engine);
        let is_pass = matches!(cmd, Command::Pass { .. });
        let step = engine.apply(cmd)?;
        if let Command::Discard { tile, .. } = &cmd {
            self.last_discard = Some((seat, *tile));
        }
        self.note_drawn(engine);
        // A step that emits the terminal event must leave the phase
        // terminal (the same public check the sim makes).
        if step
            .iter()
            .any(|event| matches!(event.kind, EventKind::Terminal { .. }))
        {
            assert!(
                matches!(engine.state().phase, Phase::Terminal(_)),
                "a terminal event was emitted, but the phase is not Terminal"
            );
        }
        Ok((feed, is_pass))
    }

    /// An AI seat answered: apply (an `Err` on a legal command is an
    /// F1 violation — a panic with context) and print a one-line feed
    /// entry (AI passes in claim phases stay silent — the feed keeps
    /// its signal-to-noise ratio over a 110-command exhaustion hand).
    fn apply_ai(&mut self, engine: &mut Engine, cmd: Command, seat: Seat) {
        let (feed, is_pass) = self.apply_step(engine, cmd, seat).unwrap_or_else(|e| {
            panic!("F1 violation — {seat:?}'s legal command {cmd:?} was rejected: {e}")
        });
        if !is_pass {
            println!("  {seat:?}: {feed}");
        }
    }

    /// One hand to its terminal outcome: the phase loop. The AIs
    /// pick uniformly at random from `legal_commands` (the `--auto`
    /// line mode — the interactive experience is the TUI in
    /// [`crate::tui`]).
    fn play_hand(&mut self, engine: &mut Engine) -> Outcome {
        loop {
            match &engine.state().phase {
                Phase::InTurn { seat, .. } => {
                    let commands = engine.legal_commands(*seat);
                    assert!(
                        !commands.is_empty(),
                        "the in-turn seat's legal_commands is never empty (a discard is always legal)"
                    );
                    let cmd = self.rng.pick(&commands);
                    self.apply_ai(engine, cmd, *seat);
                }
                Phase::ClaimsOpen { .. } | Phase::RobKongClaims { .. } => {
                    // The claim context is narrated up front (the AIs
                    // are the only seats answering).
                    self.render_phase(engine);
                    // Each seat, in seat order, answers if it can
                    // (the engine resolves the priorities itself —
                    // FR-P2). An empty projection means ineligible,
                    // already answered, or the discarder/konger.
                    for index in 0..4 {
                        let seat = Seat::from_index(index).expect("a seat index is in 0..4");
                        if matches!(engine.state().phase, Phase::Terminal(_)) {
                            break;
                        }
                        let commands = engine.legal_commands(seat);
                        if commands.is_empty() {
                            continue;
                        }
                        let cmd = self.rng.pick(&commands);
                        self.apply_ai(engine, cmd, seat);
                    }
                }
                Phase::Terminal(outcome) => return outcome.clone(),
                _ => unreachable!("the engine's phase has exactly four forms"),
            }
        }
    }

    /// The terminal reveal: the winners' (or the false winner's)
    /// hands, the faan breakdown, the transfers/penalty.
    fn render_terminal(&self, engine: &Engine, outcome: &Outcome) {
        let obs = engine.observe(self.viewer());
        match outcome {
            Outcome::Win { winners, transfers } => {
                for winner in winners {
                    println!(
                        "  ★ {:?} WINS — {} faan ({}) — {} points",
                        winner.winner,
                        winner.total,
                        winner
                            .items
                            .iter()
                            .map(|(name, faan)| {
                                if *faan == 1 {
                                    format!("{name:?}")
                                } else {
                                    format!("{name:?} ×{faan}")
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(", "),
                        winner.points.to_json()
                    );
                }
                if let Some(revealed) = &obs.winner_hands {
                    for hand in revealed {
                        let melds = hand
                            .melds
                            .iter()
                            .map(|m| meld_str(m, self.glyphs))
                            .collect::<Vec<_>>()
                            .join("  |  ");
                        if melds.is_empty() {
                            println!(
                                "    {}'s hand: {}",
                                seat_short(hand.winner),
                                tiles_str(&hand.hand, self.glyphs)
                            );
                        } else {
                            println!(
                                "    {}'s hand: {}  +  {}",
                                seat_short(hand.winner),
                                tiles_str(&hand.hand, self.glyphs),
                                melds
                            );
                        }
                    }
                }
                println!(
                    "    transfers: E {:+}  S {:+}  W {:+}  N {:+}",
                    transfers[0].to_json(),
                    transfers[1].to_json(),
                    transfers[2].to_json(),
                    transfers[3].to_json()
                );
            }
            Outcome::FalseWin { by, penalty } => {
                println!(
                    "  ✗ {:?} declared a FALSE WIN (no winning shape, or below the 3-fan minimum)",
                    by
                );
                if let Some(revealed) = &obs.winner_hands {
                    for hand in revealed {
                        println!(
                            "    {}'s hand: {}",
                            seat_short(hand.winner),
                            tiles_str(&hand.hand, self.glyphs)
                        );
                    }
                }
                println!(
                    "    penalty: E {:+}  S {:+}  W {:+}  N {:+}",
                    penalty[0].to_json(),
                    penalty[1].to_json(),
                    penalty[2].to_json(),
                    penalty[3].to_json()
                );
            }
            Outcome::Draw => println!("  — drawn hand: the wall was exhausted, no score change."),
        }
    }

    /// The running match scores (the match layer's own bookkeeping).
    fn render_scores(&self) {
        let scores = &self.match_.scores;
        println!(
            "  ── match: wind {:?}, dealer {:?} — E {}  S {}  W {}  N {} ──",
            self.match_.round_wind,
            self.match_.dealer,
            scores[0].to_json(),
            scores[1].to_json(),
            scores[2].to_json(),
            scores[3].to_json()
        );
    }

    /// A full one-East match (FR-M3), line by line on stdout — the
    /// `--auto` mode (the interactive experience is the TUI in
    /// [`crate::tui`]).
    fn play_match(&mut self) {
        let mut replaying = false;
        loop {
            if self.match_.game_over() {
                println!("\nthe one-East match is over (FR-M3).");
                break;
            }
            if !replaying {
                self.hand_no += 1;
            }
            // FR-M4/D9: a false hand is replayed on the same wall —
            // the caller re-supplies it verbatim.
            let wall = if replaying {
                self.last_wall
            } else {
                let mut wall = TileId::all();
                self.rng.shuffle(&mut wall);
                wall
            };
            self.last_wall = wall;

            let setup = self.match_.next_setup(wall);
            let dealer = setup.dealer;
            let wind = setup.round_wind;
            let (mut engine, deal) = Engine::begin_hand(setup)
                .unwrap_or_else(|e| panic!("the match's setup must always be valid: {e}"));
            // A fresh hand: no tile has been drawn and nothing has
            // been discarded yet, and the previous hand's baseline is
            // gone.
            self.prev_hand.clear();
            self.last_drawn = None;
            self.last_discard = None;
            println!(
                "\n══ hand {} — dealer {dealer:?}, round wind {wind:?} ══",
                self.hand_no
            );
            for event in &deal {
                if let EventKind::FlowerExposed { by, flower } = &event.kind {
                    println!(
                        "  deal: {by:?} exposes {}",
                        tiles::feed_tile(TileKind::Flower(*flower), self.glyphs)
                    );
                }
            }

            let outcome = self.play_hand(&mut engine);
            self.render_terminal(&engine, &outcome);
            self.match_.record(&outcome);
            replaying = matches!(outcome, Outcome::FalseWin { .. });
            if replaying {
                println!("  (the false hand is replayed on the same wall — FR-M4)");
            }
            self.render_scores();
        }
        self.render_scores();
        println!(
            "hands played: {} — thanks for playing.",
            self.match_.hands_played()
        );
    }
}

// -------------------------------------------------------------------
// Free-form command parsing (maps a typed line onto one of the seat's
// legal commands — the engine remains the arbiter)
// -------------------------------------------------------------------

/// Why a typed line could not be mapped to one of the seat's legal
/// commands. The message is user-facing — flashed in red at the
/// prompt — so it names the slip and, where useful, the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParseError {
    /// A verb the parser does not know.
    UnknownVerb(String),
    /// A known verb with the wrong shape; `want` is the expected form.
    Malformed {
        /// The line as typed.
        got: String,
        /// The expected form (`discard <tile>`, …).
        want: &'static str,
    },
    /// A token that is not a tile code.
    BadTile(String),
    /// A well-formed command the engine does not offer for the seat
    /// right now. For a discard the legal-set miss means the tile is
    /// not in the hand (discards are always legal), so the message is
    /// "you don't hold X"; otherwise "you can't `phrase` right now".
    NotLegal {
        /// What was tried, as a phrase ("a tsumo", "that chow").
        phrase: String,
        /// A discard: the tile the seat does not hold.
        discard: Option<TileKind>,
    },
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::UnknownVerb(verb) => write!(
                f,
                "no such command '{verb}' — d, tsumo, win, pung, chow, kong, pass (h for help)"
            ),
            ParseError::Malformed { got, want } => {
                write!(f, "'{got}' — the form is {want}")
            }
            ParseError::BadTile(token) => {
                write!(
                    f,
                    "'{token}' is not a tile — codes look like 5m, 3s, 8p, E, Rd"
                )
            }
            ParseError::NotLegal { phrase, discard } => match discard {
                Some(tile) => write!(f, "you don't hold {}", tiles::code(*tile)),
                None => write!(f, "you can't {phrase} right now"),
            },
        }
    }
}

/// The expected form of a `kong` line (one string for both the
/// missing-argument and bad-flag slips).
const KONG_FORM: &str = "kong <c|a|o> <tile> (c concealed, a added, o open)";

/// A tile token to a [`TileKind`]: the engine's wire names
/// (`1d`–`9m`, `E`/`S`/`W`/`N`, `Red`/`Green`/`White`, the flower
/// names) and the presentation codes the table prints (dots as
/// `1p`–`9p`, the dragons `Rd`/`Gd`/`Wd`, the two-letter flowers) —
/// the user reads a tile on the table and types what they read.
/// `Err` is the offending token (for the [`ParseError::BadTile`]).
fn parse_tile(token: &str) -> Result<TileKind, String> {
    if let Ok(kind) = token.parse::<TileKind>() {
        return Ok(kind);
    }
    // The presentation codes (`tiles::code`): dots ride the `p`
    // letter, the dragons and the flowers their two-letter codes.
    let bytes = token.as_bytes();
    if bytes.len() == 2 && bytes[0] >= b'1' && bytes[0] <= b'9' && bytes[1] == b'p' {
        return Ok(TileKind::Suited(Suit::Dots, bytes[0] - b'0'));
    }
    Ok(match token {
        "Rd" => TileKind::Honor(Honor::Red),
        "Gd" => TileKind::Honor(Honor::Green),
        "Wd" => TileKind::Honor(Honor::White),
        "Sp" => TileKind::Flower(Flower::Spring),
        "Su" => TileKind::Flower(Flower::Summer),
        "Au" => TileKind::Flower(Flower::Autumn),
        "Wi" => TileKind::Flower(Flower::Winter),
        "Pl" => TileKind::Flower(Flower::Plum),
        "Or" => TileKind::Flower(Flower::Orchid),
        "Ch" => TileKind::Flower(Flower::Chrysanthemum),
        "Ba" => TileKind::Flower(Flower::Bamboo),
        _ => return Err(token.to_string()),
    })
}

/// A typed line to one of the seat's legal commands (the list is the
/// contract — a parsed command not in it is "not legal for you").
/// The error names the specific slip (see [`ParseError`]).
pub(crate) fn parse_free_form(line: &str, commands: &[Command]) -> Result<Command, ParseError> {
    let got = line.to_string();
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let [verb, rest @ ..] = tokens.as_slice() else {
        return Err(ParseError::UnknownVerb(line.trim().to_string()));
    };
    let verb = verb.to_lowercase();
    match verb.as_str() {
        "tsumo" | "t" => commands
            .iter()
            .find(|c| matches!(c, Command::Tsumo { .. }))
            .copied()
            .ok_or(ParseError::NotLegal {
                phrase: "declare a tsumo".into(),
                discard: None,
            }),
        "win" | "w" => commands
            .iter()
            .find(|c| matches!(c, Command::Win { .. }))
            .copied()
            .ok_or(ParseError::NotLegal {
                phrase: "win on that discard".into(),
                discard: None,
            }),
        "pung" => commands
            .iter()
            .find(|c| matches!(c, Command::Pung { .. }))
            .copied()
            .ok_or(ParseError::NotLegal {
                phrase: "pung that tile".into(),
                discard: None,
            }),
        "pass" => commands
            .iter()
            .find(|c| matches!(c, Command::Pass { .. }))
            .copied()
            .ok_or(ParseError::NotLegal {
                phrase: "pass".into(),
                discard: None,
            }),
        "discard" | "d" => {
            let [tile] = *rest else {
                return Err(ParseError::Malformed {
                    got,
                    want: "discard <tile> (e.g. d 5m)",
                });
            };
            let tile = parse_tile(tile).map_err(ParseError::BadTile)?;
            commands
                .iter()
                .find(|c| matches!(c, Command::Discard { tile: t, .. } if *t == tile))
                .copied()
                .ok_or(ParseError::NotLegal {
                    phrase: String::new(),
                    discard: Some(tile),
                })
        }
        "chow" => {
            if rest.is_empty() {
                // Exactly one chow offered? Take it. Several or none?
                // Name the run (the error says so).
                let chows: Vec<&Command> = commands
                    .iter()
                    .filter(|c| matches!(c, Command::Chow { .. }))
                    .collect();
                if chows.len() == 1 {
                    Ok(*chows[0])
                } else {
                    Err(ParseError::NotLegal {
                        phrase: "take that chow (several are offered — name the run)".into(),
                        discard: None,
                    })
                }
            } else {
                let [a, b, c] = *rest else {
                    return Err(ParseError::Malformed {
                        got,
                        want: "chow <a> <b> <c> (e.g. chow 6d 7d 8d)",
                    });
                };
                let a = parse_tile(a).map_err(ParseError::BadTile)?;
                let b = parse_tile(b).map_err(ParseError::BadTile)?;
                let c = parse_tile(c).map_err(ParseError::BadTile)?;
                commands
                    .iter()
                    .find(|cmd| {
                        matches!(cmd, Command::Chow { run, .. }
                            if *run == [a, b, c] || *run == [c, b, a])
                    })
                    .copied()
                    .ok_or(ParseError::NotLegal {
                        phrase: "take that chow".into(),
                        discard: None,
                    })
            }
        }
        "kong" => {
            let [flag, tile] = *rest else {
                return Err(ParseError::Malformed {
                    got,
                    want: KONG_FORM,
                });
            };
            let kind = match flag {
                "c" | "concealed" => KongKind::Concealed,
                "a" | "added" => KongKind::Added,
                "o" | "open" => KongKind::Open,
                _ => {
                    return Err(ParseError::Malformed {
                        got,
                        want: KONG_FORM,
                    });
                }
            };
            let tile = parse_tile(tile).map_err(ParseError::BadTile)?;
            commands
                .iter()
                .find(|c| {
                    matches!(
                        c,
                        Command::Kong {
                            kind: k,
                            tile: t,
                            ..
                        } if *k == kind && *t == tile
                    )
                })
                .copied()
                .ok_or(ParseError::NotLegal {
                    phrase: "declare that kong".into(),
                    discard: None,
                })
        }
        _ => Err(ParseError::UnknownVerb(verb)),
    }
}

// -------------------------------------------------------------------
// Entry point
// -------------------------------------------------------------------

/// A seat from the CLI / the prompt (`E`/`S`/`W`/`N` or full names).
fn parse_seat(text: &str) -> Option<Seat> {
    let text = text.to_lowercase();
    Some(match text.as_str() {
        "e" | "east" | "1" => Seat::East,
        "s" | "south" | "2" => Seat::South,
        "w" | "west" | "3" => Seat::West,
        "n" | "north" | "4" => Seat::North,
        _ => return None,
    })
}

/// A seed from the CLI (decimal, or `0x`-prefixed hex).
fn parse_seed(text: &str) -> Option<u64> {
    if let Some(hex) = text.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).ok()
    } else {
        text.parse::<u64>().ok()
    }
}

/// The full option list, printed by `-h`/`--help` (stdout, exit 0).
/// Every flag the launcher accepts is documented here — the test
/// `help_lists_every_option` pins that contract.
const HELP: &str = "\
sikwu-repl — you play one seat of a four-player Hong Kong mahjong match
against three legal-command AIs, hand after hand (dealer rotation, wind
advance, score tracking, false-win replay). Every move — yours or the
AIs' — is picked from (or validated against) the engine's legal_commands
projection; the engine is authoritative.

usage: sikwu-repl [options]

No options: the interactive terminal UI — you + three AIs. You pick your
seat at the welcome screen unless --seat is given.

options:
  -h, --help
      Show this help and exit.
  --auto
      Line mode: four AIs play a full one-East match on stdout (no
      human, no terminal UI). Deterministic — the same seed replays the
      identical match.
  --seat <E|S|W|N>
      Your seat in interactive mode. Also accepts the full names (east,
      south, west, north) or 1..4. Ignored with --auto.
  --seed <n>
      The table dice: decimal or 0x-hex (default 0xC0FFEE). Drives every
      wall shuffle and the AI dice — the same seed replays the same
      match.
  --stay
      Play with dealer_stays_on_draw = true (the FR-R1 default). Without
      it the dealer rotates on a draw, so a match against random AIs
      (which draw most hands) finishes in a playable number of hands.
  --instant
      No pause between the AIs' moves. Default: a ~200 ms beat so the
      table stays readable; any key hurries. TUI only — line mode never
      paces.
  --flash
      Bring back the pulses: the claim window's prompt and the
      short-wall count pulse bold ↔ dim on the 500 ms timer. Off by
      default — the marks stay either way (the bold red claim, the !
      at ≤ 10 tiles). TUI only.
  --tiles <box|english>
      How tiles render (client-side only — the wire names 1m, 5s, E
      never change). This is the starting style; `T` in the TUI
      switches between the two at runtime:
        box      box-drawn tiles with compact codes (5m, E) — the default
        english  bracketed labels: [5 char], [2 bamboo], [3 dots]

examples:
  cargo run -p sikwu-repl                 # interactive: you + 3 AIs
  cargo run -p sikwu-repl -- --seat W     # take the West seat
  cargo run -p sikwu-repl -- --seed 123   # different walls/AI dice
  cargo run -p sikwu-repl -- --auto       # four AIs, one full match
";

/// `-h`/`--help`: the full option list on stdout, exit 0.
fn print_help() -> ! {
    println!("{HELP}");
    std::process::exit(0);
}

/// A parse slip: the specific reason plus the one-line usage (stderr,
/// exit 2) — the full option list is one `--help` away.
fn usage_error(what: &str) -> ! {
    eprintln!("sikwu-repl: {what}");
    eprintln!("usage: sikwu-repl [options] (run with --help for all options)");
    std::process::exit(2);
}

/// Parse the `--tiles` value.
fn parse_tiles(text: &str) -> Option<Scheme> {
    match text {
        "box" => Some(Scheme::Box),
        "english" => Some(Scheme::English),
        _ => None,
    }
}

pub fn run() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let mut auto = false;
    let mut cli_seat: Option<Seat> = None;
    let mut seed = DEFAULT_SEED;
    let mut stay_on_draw = false;
    let mut instant = false;
    let mut flash = false;
    let mut scheme = Scheme::Box;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => print_help(),
            "--auto" => auto = true,
            "--stay" => stay_on_draw = true,
            "--instant" => instant = true,
            "--flash" => flash = true,
            "--seat" => {
                i += 1;
                match args.get(i) {
                    Some(value) => match parse_seat(value) {
                        Some(seat) => cli_seat = Some(seat),
                        None => usage_error(&format!(
                            "--seat {value:?} is not a seat (E, S, W, N — or the full names east/south/west/north, or 1..4)"
                        )),
                    },
                    None => usage_error("--seat needs a value (E, S, W, or N)"),
                }
            }
            "--seed" => {
                i += 1;
                seed = match args.get(i) {
                    Some(value) => match parse_seed(value) {
                        Some(parsed) => parsed,
                        None => usage_error(&format!(
                            "--seed {value:?} is not a number (decimal or 0x-hex)"
                        )),
                    },
                    None => usage_error("--seed needs a value (decimal or 0x-hex)"),
                };
            }
            "--tiles" => {
                i += 1;
                scheme = match args.get(i) {
                    Some(value) => match parse_tiles(value) {
                        Some(parsed) => parsed,
                        None => usage_error(&format!(
                            "--tiles {value:?} is not a scheme (box or english)"
                        )),
                    },
                    None => usage_error("--tiles needs a value (box or english)"),
                };
            }
            other => usage_error(&format!("unknown option: {other:?}")),
        }
        i += 1;
    }
    let human: Option<Seat> = if auto {
        None
    } else {
        cli_seat // the TUI asks for the seat when the CLI didn't pick one
    };

    let rules = Ruleset {
        dealer_stays_on_draw: stay_on_draw,
        ..Ruleset::default()
    };
    let match_ = Match::new(rules, Seat::East, Honor::East, [Points::new(0); 4]);
    let mut repl = Repl {
        rng: SplitMix64(seed),
        human,
        match_,
        last_wall: TileId::all(),
        hand_no: 0,
        prev_hand: Vec::new(),
        last_drawn: None,
        last_discard: None,
        glyphs: scheme,
        seed,
        feed: Vec::new(),
        quit: false,
        quit_mid_hand: false,
        last_error: None,
        term_w: 0,
        term_h: 0,
        sticky_pass: None,
        ai_pace: if instant {
            Duration::ZERO
        } else {
            Duration::from_millis(200)
        },
        flash,
    };

    if auto {
        // The --auto line mode: four AIs, one full deterministic
        // one-East match on stdout (the TUI needs a human in the loop,
        // so it does not apply here).
        println!();
        println!("sikwu REPL — four legal-command AIs, one full one-East match (seed {seed}).");
        repl.play_match();
    } else {
        // The interactive experience: the alternate-screen TUI
        // (seat choice, welcome, the match, closing).
        crate::tui::run_tui(&mut repl);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sikwu::tile::Suit;

    fn d(kind: TileKind) -> Command {
        Command::Discard {
            by: Seat::East,
            tile: kind,
        }
    }

    fn suited(s: Suit, rank: u8) -> TileKind {
        TileKind::Suited(s, rank)
    }

    #[test]
    fn parses_legal_commands() {
        let cmds = vec![d(suited(Suit::Characters, 5)), d(suited(Suit::Dots, 2))];
        assert_eq!(
            parse_free_form("d 5m", &cmds),
            Ok(d(suited(Suit::Characters, 5)))
        );
        assert_eq!(
            parse_free_form("discard 2p", &cmds),
            Ok(d(suited(Suit::Dots, 2)))
        );
        let tsumo = Command::Tsumo { by: Seat::East };
        let only_tsumo = vec![tsumo];
        assert_eq!(parse_free_form("t", &only_tsumo), Ok(tsumo));
    }

    #[test]
    fn names_the_specific_slip() {
        let cmds = vec![d(suited(Suit::Characters, 5))];
        // An unknown verb names itself.
        assert_eq!(
            parse_free_form("flop", &cmds).unwrap_err().to_string(),
            "no such command 'flop' — d, tsumo, win, pung, chow, kong, pass (h for help)"
        );
        // A well-formed discard the seat does not hold: discards are
        // always legal, so the miss means the tile is not in hand.
        assert_eq!(
            parse_free_form("d 9s", &cmds).unwrap_err().to_string(),
            "you don't hold 9s"
        );
        // A token that is not a tile.
        assert_eq!(
            parse_free_form("d 5x", &cmds).unwrap_err().to_string(),
            "'5x' is not a tile — codes look like 5m, 3s, 8p, E, Rd"
        );
        // A known verb with the wrong shape names the expected form.
        assert!(
            parse_free_form("d", &cmds)
                .unwrap_err()
                .to_string()
                .contains("discard <tile>")
        );
        assert!(
            parse_free_form("chow 6d 7d", &cmds)
                .unwrap_err()
                .to_string()
                .contains("chow <a> <b> <c>")
        );
        assert!(
            parse_free_form("kong c", &cmds)
                .unwrap_err()
                .to_string()
                .contains(KONG_FORM)
        );
        assert!(matches!(
            parse_free_form("kong x 4s", &cmds).unwrap_err(),
            ParseError::Malformed { .. }
        ));
        assert!(matches!(
            parse_free_form("kong c 4z", &cmds).unwrap_err(),
            ParseError::BadTile(_)
        ));
    }

    #[test]
    fn accepts_the_codes_the_table_prints() {
        // The table prints the presentation codes (dots as `p`, the
        // dragons and flowers two-letter); the typed line must accept
        // what the user reads. The engine's wire names keep working.
        let cmds = vec![
            d(TileKind::Honor(Honor::Red)),
            d(TileKind::Flower(Flower::Spring)),
            d(suited(Suit::Dots, 5)),
        ];
        assert_eq!(
            parse_free_form("d Rd", &cmds),
            Ok(d(TileKind::Honor(Honor::Red)))
        );
        assert_eq!(
            parse_free_form("d Sp", &cmds),
            Ok(d(TileKind::Flower(Flower::Spring)))
        );
        assert_eq!(parse_free_form("d 5p", &cmds), Ok(d(suited(Suit::Dots, 5))));
        assert_eq!(parse_free_form("d 5d", &cmds), Ok(d(suited(Suit::Dots, 5))));
        // A token that is neither a wire name nor a display code.
        assert!(matches!(
            parse_free_form("d Qz", &cmds).unwrap_err(),
            ParseError::BadTile(_)
        ));
        // `0p` is not a rank (the display codes have no zero).
        assert!(matches!(
            parse_free_form("d 0p", &cmds).unwrap_err(),
            ParseError::BadTile(_)
        ));
        // A well-formed command not offered for the seat right now.
        assert_eq!(
            parse_free_form("tsumo", &cmds).unwrap_err().to_string(),
            "you can't declare a tsumo right now"
        );
        assert_eq!(
            parse_free_form("pass", &cmds).unwrap_err().to_string(),
            "you can't pass right now"
        );
    }

    /// The launcher's contract: `--help` documents every flag it
    /// accepts (plus the `--tiles` schemes and the default seed), so a
    /// new option added to the parser without the help text fails here.
    #[test]
    fn help_lists_every_option() {
        for token in [
            "-h",
            "--help",
            "--auto",
            "--seat",
            "--seed",
            "--stay",
            "--instant",
            "--flash",
            "--tiles",
            "box",
            "english",
            "0xC0FFEE",
        ] {
            assert!(
                HELP.contains(token),
                "the --help text must document {token:?}"
            );
        }
    }
}
