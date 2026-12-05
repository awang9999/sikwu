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
//! melds, and the feed; its widths are exact on every terminal. `emoji`
//! is the Unicode Mahjong Tiles block 🀀–🀩 (the actual tile pictures);
//! `english` is bracketed labels such as `[5 char]`, `[2 bamboo]`,
//! `[3 dots]`. Selectable with `--tiles <box|emoji|english>`. Either
//! way the stable wire names (`1d`…`9m`, `E`, `R`, `Spring`, …) never
//! change; the engine and its wire format are untouched.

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
use sikwu::tile::{Honor, TileId, TileKind};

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
    /// The TUI's event feed: recent actions, newest last (the frame
    /// shows the most recent four).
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

    /// Append a line to the TUI's event feed (the feed keeps the last
    /// few; the frame shows the most recent four).
    pub(crate) fn feed_push(&mut self, line: String) {
        self.feed.push(line);
        if self.feed.len() > 8 {
            let drop = self.feed.len() - 8;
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

/// A typed line to one of the seat's legal commands (the list is the
/// contract — a parsed command not in it is "not legal for you").
pub(crate) fn parse_free_form(line: &str, commands: &[Command]) -> Option<Command> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let [verb, rest @ ..] = tokens.as_slice() else {
        return None;
    };
    let verb = verb.to_lowercase();
    match verb.as_str() {
        "tsumo" | "t" => commands
            .iter()
            .find(|c| matches!(c, Command::Tsumo { .. }))
            .copied(),
        "win" | "w" => commands
            .iter()
            .find(|c| matches!(c, Command::Win { .. }))
            .copied(),
        "pung" => commands
            .iter()
            .find(|c| matches!(c, Command::Pung { .. }))
            .copied(),
        "pass" => commands
            .iter()
            .find(|c| matches!(c, Command::Pass { .. }))
            .copied(),
        "discard" | "d" => {
            let [tile] = *rest else {
                return None;
            };
            let tile = tile.parse::<TileKind>().ok()?;
            commands
                .iter()
                .find(|c| matches!(c, Command::Discard { tile: t, .. } if *t == tile))
                .copied()
        }
        "chow" => {
            if rest.is_empty() {
                // Exactly one chow on the table? Take it; several or
                // none? The numbered list disambiguates.
                let chows: Vec<&Command> = commands
                    .iter()
                    .filter(|c| matches!(c, Command::Chow { .. }))
                    .collect();
                if chows.len() == 1 {
                    Some(*chows[0])
                } else {
                    None
                }
            } else {
                let [a, b, c] = *rest else {
                    return None;
                };
                let a = a.parse::<TileKind>().ok()?;
                let b = b.parse::<TileKind>().ok()?;
                let c = c.parse::<TileKind>().ok()?;
                commands
                    .iter()
                    .find(|cmd| {
                        matches!(cmd, Command::Chow { run, .. }
                            if *run == [a, b, c] || *run == [c, b, a])
                    })
                    .copied()
            }
        }
        "kong" => {
            let [flag, tile] = *rest else {
                return None;
            };
            let kind = match flag {
                "c" | "concealed" => KongKind::Concealed,
                "a" | "added" => KongKind::Added,
                "o" | "open" => KongKind::Open,
                _ => return None,
            };
            let tile = tile.parse::<TileKind>().ok()?;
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
        }
        _ => None,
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

fn usage() -> ! {
    println!(
        "usage: sikwu-repl [--auto] [--seat <E|S|W|N>] [--seed <u64>] [--stay] [--tiles <box|emoji|english>]"
    );
    println!("  (no flags: interactive — you + three legal-command AIs)");
    println!("  --stay: dealer_stays_on_draw = true (the FR-R1 default);");
    println!("          without it the dealer rotates on draws, so matches finish fast");
    println!("  --tiles: how tiles render (client-side only):");
    println!(
        "          box     box-drawn tiles: a 3×4 tile per hand tile, compact codes (5m, E) — the default"
    );
    println!("          emoji   the Unicode mahjong tiles 🀀–🀩 (the real tile pictures);");
    println!("          english bracketed labels: [5 char], [2 bamboo], [3 dots]");
    std::process::exit(2);
}

/// Parse the `--tiles` value.
fn parse_tiles(text: &str) -> Option<Scheme> {
    match text {
        "box" => Some(Scheme::Box),
        "emoji" => Some(Scheme::Emoji),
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
    let mut scheme = Scheme::Box;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--auto" => auto = true,
            "--stay" => stay_on_draw = true,
            "--seat" => {
                i += 1;
                match args.get(i) {
                    Some(value) => match parse_seat(value) {
                        Some(seat) => cli_seat = Some(seat),
                        None => usage(),
                    },
                    None => usage(),
                }
            }
            "--seed" => {
                i += 1;
                seed = match args.get(i) {
                    Some(value) => match parse_seed(value) {
                        Some(parsed) => parsed,
                        None => usage(),
                    },
                    None => usage(),
                };
            }
            "--tiles" => {
                i += 1;
                scheme = match args.get(i) {
                    Some(value) => match parse_tiles(value) {
                        Some(parsed) => parsed,
                        None => usage(),
                    },
                    None => usage(),
                };
            }
            _ => usage(),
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
