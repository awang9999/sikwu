//! The line-based REPL body (stage 1 of the TUI effort): tile glyphs
//! and colors over the stable wire names — the Unicode mahjong tiles
//! (`emoji` scheme) or bracketed English labels (`english` scheme),
//! selectable with `--tiles`. Arrow-key navigation and the fixed table
//! layout land in stage 2 (see `main.rs` for usage and the `repl-ui`
//! feature note).

use std::io::{self, BufRead, Write};

use crate::tiles::{self, Scheme};
use sikwu::Match;
use sikwu::command::{Command, KongKind};
use sikwu::engine::Engine;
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

/// The max display width of one rendered hand line (longer hands
/// wrap — the `English` scheme is wide).
const HAND_LINE_WIDTH: usize = 76;

// -------------------------------------------------------------------
// The PRNG (Vigna's SplitMix64) — copied from examples/sim.rs; the
// REPL's only source of randomness (the engine never shuffles or
// calls an RNG — NFR-1).
// -------------------------------------------------------------------

struct SplitMix64(u64);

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
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A random element of a non-empty `Copy` slice.
    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }

    /// Fisher–Yates shuffle in place — the REPL's wall randomizer.
    fn shuffle(&mut self, tiles: &mut [TileId]) {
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
fn seat_short(seat: Seat) -> &'static str {
    match seat {
        Seat::East => "E",
        Seat::South => "S",
        Seat::West => "W",
        Seat::North => "N",
    }
}

/// A run of tile IDs as their presentation under the scheme.
fn tiles_str(ids: &[TileId], scheme: Scheme) -> String {
    tiles::tiles(ids, scheme)
}

/// One exposed meld, as seen by the observer (the concealed-kong
/// opacity is already applied in the `MeldView` — a hidden kong
/// prints as `kong ?`).
fn meld_str(view: &MeldView, scheme: Scheme) -> String {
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

/// A `Command` as a short line (for the numbered move list).
fn cmd_short(cmd: &Command, scheme: Scheme) -> String {
    match cmd {
        Command::Discard { tile, .. } => format!("discard {}", tiles::tile(*tile, scheme)),
        Command::Tsumo { .. } => "tsumo".to_string(),
        Command::Win { .. } => "win".to_string(),
        Command::Pung { .. } => "pung".to_string(),
        Command::Chow { run, .. } => format!(
            "chow {} {} {}",
            tiles::tile(run[0], scheme),
            tiles::tile(run[1], scheme),
            tiles::tile(run[2], scheme)
        ),
        Command::Kong { kind, tile, .. } => match kind {
            KongKind::Concealed => format!("kong concealed {}", tiles::tile(*tile, scheme)),
            KongKind::Added => format!("kong added {}", tiles::tile(*tile, scheme)),
            KongKind::Open => format!("kong open {}", tiles::tile(*tile, scheme)),
        },
        Command::Pass { .. } => "pass".to_string(),
    }
}

/// A `Command` as a one-line feed entry (past tense, with the tile
/// from context where the command doesn't carry one).
fn cmd_feed(cmd: &Command, engine: &Engine, seat: Seat, scheme: Scheme) -> String {
    let current = engine.observe(seat).current_discard;
    match cmd {
        Command::Discard { tile, .. } => format!("discards {}", tiles::tile(*tile, scheme)),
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
                .map(|(_, id)| tiles::tile(id.kind(), scheme))
                .unwrap_or_default();
            format!("pungs {tile}")
        }
        Command::Chow { run, .. } => format!(
            "chows {} {} {}",
            tiles::tile(run[0], scheme),
            tiles::tile(run[1], scheme),
            tiles::tile(run[2], scheme)
        ),
        Command::Kong { kind, tile, .. } => match kind {
            KongKind::Concealed => "declares a concealed kong".to_string(),
            KongKind::Added => format!("adds a kong to the {} pung", tiles::tile(*tile, scheme)),
            KongKind::Open => format!("kongs the discarded {}", tiles::tile(*tile, scheme)),
        },
        Command::Pass { .. } => "passes".to_string(),
    }
}

// -------------------------------------------------------------------
// The REPL
// -------------------------------------------------------------------

struct Repl {
    /// The AI dice + wall shuffler.
    rng: SplitMix64,
    /// The human's seat (`None` in `--auto` mode — then every
    /// observation is rendered from East's, which is identical in
    /// the public information it carries except for the concealed
    /// hand, which no one else's may show).
    human: Option<Seat>,
    /// The match layer (FR-M1..M4 bookkeeping).
    match_: Match,
    /// The wall just played (re-supplied verbatim for a false-win
    /// replay — FR-M4/D9: the caller re-supplies the same wall).
    last_wall: [TileId; 144],
    /// The hand number being played (1-based).
    hand_no: u64,
    /// The human's concealed hand (tile IDs) before the last applied
    /// step — the baseline the drawn-tile diff is computed against.
    /// (The public `Drew` event is tile-less by design, §11 privacy;
    /// the drawer learns the tile from its own observation.)
    prev_hand: Vec<TileId>,
    /// The tile the last applied step added to the human's hand — a
    /// head/tail draw, a flower replacement, or a kong replacement.
    /// Shown set apart from the sorted hand while the human holds the
    /// turn; `None` until the first such step of a hand.
    last_drawn: Option<TileKind>,
    /// The tile presentation scheme (`--tiles`, client-side only).
    glyphs: Scheme,
}

impl Repl {
    /// The seat whose observation renders the board (the human — or
    /// East in `--auto` mode).
    fn viewer(&self) -> Seat {
        self.human.unwrap_or(Seat::East)
    }

    /// Read one line of user input. `None` on EOF (end of input —
    /// the REPL leaves the table gracefully).
    fn read_line(&self, prompt: &str) -> Option<String> {
        print!("{prompt}");
        io::stdout().flush().ok();
        let mut line = String::new();
        match io::stdin().lock().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim().to_string()),
        }
    }

    /// Ask a yes/no question (`y`/`yes`; anything else or EOF = no).
    fn ask_yes(&self, prompt: &str) -> bool {
        match self.read_line(prompt) {
            Some(answer) => matches!(answer.to_lowercase().as_str(), "y" | "yes"),
            None => false,
        }
    }

    /// The board as the viewer sees it: the hand, the melds, the
    /// flowers, the four rivers, the wall counts, the scores.
    fn render_board(&self, engine: &Engine) {
        if self.human.is_none() {
            return;
        }
        let viewer = self.viewer();
        let obs = engine.observe(viewer);
        println!();
        println!(
            "── hand {} · round wind {:?} · dealer {:?} · wall {} live / {} dead ──",
            self.hand_no,
            obs.round_wind,
            obs.dealer,
            obs.wall.live_remaining,
            obs.wall.dead_remaining
        );
        // The drawn tile is shown set apart from the sorted hand —
        // the way a physical table shows it (the fresh tile sits at
        // the end). It is the multiset difference from the step
        // before; while the human holds the turn, a step adds at most
        // one tile to their hand (a draw, a flower replacement, a kong
        // replacement), so the annotation is exact.
        if let Some(drawn) = self.drawn_tile(engine) {
            let mut base = obs.hand.clone();
            if let Some(pos) = base.iter().position(|id| id.kind() == drawn) {
                base.remove(pos);
            }
            let base = tiles::tile_lines(&base, self.glyphs, HAND_LINE_WIDTH);
            for (i, line) in base.iter().enumerate() {
                if i == 0 {
                    println!(
                        "  your hand ({}): {line}  |  {} (just drew)",
                        obs.hand.len(),
                        tiles::tile(drawn, self.glyphs)
                    );
                } else {
                    println!("                  {line}");
                }
            }
        } else {
            let hand = tiles::tile_lines(&obs.hand, self.glyphs, HAND_LINE_WIDTH);
            for (i, line) in hand.iter().enumerate() {
                if i == 0 {
                    println!("  your hand ({}): {line}", obs.hand.len());
                } else {
                    println!("                  {line}");
                }
            }
        }
        let yours: Vec<&MeldView> = obs.melds.iter().filter(|m| m.by == viewer).collect();
        if !yours.is_empty() {
            println!(
                "  your melds: {}",
                yours
                    .iter()
                    .copied()
                    .map(|m| meld_str(m, self.glyphs))
                    .collect::<Vec<_>>()
                    .join("  |  ")
            );
        }
        let flowers = &obs.flowers[viewer.index()];
        if !flowers.is_empty() {
            println!(
                "  your flowers: {}",
                flowers
                    .iter()
                    .map(|f| tiles::tile(TileKind::Flower(*f), self.glyphs))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        println!("  rivers:");
        for index in 0..4 {
            let seat = Seat::from_index(index).expect("a seat index is in 0..4");
            println!(
                "    {:<3} {}",
                seat_short(seat),
                tiles_str(&obs.rivers[index], self.glyphs)
            );
        }
        println!(
            "  scores (pts): E {}  S {}  W {}  N {}",
            obs.scores[0].to_json(),
            obs.scores[1].to_json(),
            obs.scores[2].to_json(),
            obs.scores[3].to_json()
        );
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
                    tiles::tile(discard.kind(), self.glyphs)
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

    /// The numbered legal-move list + one line of input, until the
    /// human produces a command. Free form is accepted alongside the
    /// numbers; anything else re-prompts. `None` on EOF.
    fn prompt_move(&self, engine: &Engine, seat: Seat, phase_note: &str) -> Option<Command> {
        loop {
            let commands = engine.legal_commands(seat);
            println!("  your moves ({}) — {phase_note}", commands.len());
            for (i, cmd) in commands.iter().enumerate() {
                print!("   {:>2}. {}", i + 1, cmd_short(cmd, self.glyphs));
                if (i + 1) % 4 == 0 {
                    println!();
                } else {
                    print!("   ");
                }
            }
            println!();
            let line = self.read_line("  > ")?;
            if line.is_empty() {
                continue;
            }
            match line.to_lowercase().as_str() {
                "q" | "quit" => {
                    println!("(leaving the table mid-hand — the engine's state was authoritative)");
                    std::process::exit(0);
                }
                "h" | "help" => {
                    println!("   type a number, or:");
                    println!("     discard <tile> / d <tile>   e.g. 'd 5m'");
                    println!("     tsumo / t · win / w · pung · chow [a b c]");
                    println!("     kong <c|a|o> <tile>   (c concealed · a added · o open)");
                    println!("     pass · board / b · help / h · quit / q");
                    continue;
                }
                "b" | "board" => {
                    self.render_board(engine);
                    self.render_phase(engine);
                    continue;
                }
                _ => {}
            }
            // A number picks from the list.
            if let Ok(n) = line.parse::<usize>() {
                if let Some(cmd) = commands.get(n - 1) {
                    return Some(*cmd);
                }
                println!("   (moves are numbered 1–{})", commands.len());
                continue;
            }
            // Free form.
            if let Some(cmd) = parse_free_form(&line, &commands) {
                return Some(cmd);
            }
            println!(
                "   (can't read that — a number, 'tsumo', 'discard <tile>', 'pass', … — try 'help')"
            );
        }
    }

    /// The human's seat answered: apply the command (a legal command
    /// is always accepted — F1; a free-form slip surfaces the
    /// engine's own rejection message).
    fn apply_human(&mut self, engine: &mut Engine, cmd: Command, seat: Seat) {
        // The feed line is computed BEFORE the apply (a claim's
        // context tile is gone once the phase advances).
        let feed = cmd_feed(&cmd, engine, seat, self.glyphs);
        self.snapshot_human(engine);
        match engine.apply(cmd) {
            Ok(_) => {
                println!("  you: {feed}");
                self.note_drawn(engine);
            }
            Err(e) => println!("  (the engine declined: {e})"),
        }
    }

    /// The human's concealed hand before a step is applied (the
    /// baseline for the drawn-tile annotation). A no-op in `--auto`
    /// mode (no human seat).
    fn snapshot_human(&mut self, engine: &Engine) {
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
    fn note_drawn(&mut self, engine: &Engine) {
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
    fn drawn_tile(&self, engine: &Engine) -> Option<TileKind> {
        let human = self.human?;
        let in_turn = matches!(&engine.state().phase, Phase::InTurn { seat, .. } if *seat == human);
        self.last_drawn.filter(|_| in_turn)
    }

    /// An AI seat answered: apply (an `Err` on a legal command is an
    /// F1 violation — a panic with context) and print a one-line feed
    /// entry (AI passes in claim phases stay silent — the feed keeps
    /// its signal-to-noise ratio over a 110-command exhaustion hand).
    fn apply_ai(&mut self, engine: &mut Engine, cmd: Command, seat: Seat) {
        let is_pass = matches!(cmd, Command::Pass { .. });
        // The feed line is computed BEFORE the apply: a claim's
        // context tile (the current discard) is gone by the time the
        // phase has advanced.
        let feed = cmd_feed(&cmd, engine, seat, self.glyphs);
        self.snapshot_human(engine);
        let step = engine.apply(cmd).unwrap_or_else(|e| {
            panic!("F1 violation — {seat:?}'s legal command {cmd:?} was rejected: {e}")
        });
        self.note_drawn(engine);
        if !is_pass {
            println!("  {seat:?}: {feed}");
        }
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
    }

    /// One hand to its terminal outcome: the phase loop. The AIs
    /// pick uniformly at random from `legal_commands`; the human is
    /// prompted at their seat.
    fn play_hand(&mut self, engine: &mut Engine) -> Outcome {
        loop {
            match &engine.state().phase {
                Phase::InTurn { seat, source } => {
                    let note = match source {
                        sikwu::phase::TurnSource::Claim => {
                            "a claimed turn is discard-only".to_owned()
                        }
                        _ => format!(
                            "discard one of your {} tiles",
                            engine.observe(*seat).hand.len()
                        ),
                    };
                    if Some(*seat) == self.human {
                        self.render_board(engine);
                        self.render_phase(engine);
                        let Some(cmd) = self.prompt_move(engine, *seat, &note) else {
                            println!("\n(end of input — leaving the table)");
                            std::process::exit(0);
                        };
                        self.apply_human(engine, cmd, *seat);
                    } else {
                        let commands = engine.legal_commands(*seat);
                        assert!(
                            !commands.is_empty(),
                            "the in-turn seat's legal_commands is never empty (a discard is always legal)"
                        );
                        let cmd = self.rng.pick(&commands);
                        self.apply_ai(engine, cmd, *seat);
                    }
                }
                Phase::ClaimsOpen { .. } | Phase::RobKongClaims { .. } => {
                    // In --auto mode the human never prompts, so the
                    // claim context is narrated up front.
                    if self.human.is_none() {
                        self.render_phase(engine);
                    }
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
                        if Some(seat) == self.human {
                            self.render_board(engine);
                            self.render_phase(engine);
                            let Some(cmd) = self.prompt_move(engine, seat, "answer the claim")
                            else {
                                println!("\n(end of input — leaving the table)");
                                std::process::exit(0);
                            };
                            self.apply_human(engine, cmd, seat);
                        } else {
                            let cmd = self.rng.pick(&commands);
                            self.apply_ai(engine, cmd, seat);
                        }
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

    /// A full match: hand after hand until the user quits or the
    /// one-East match is over (FR-M3).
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
            // A fresh hand: no tile has been drawn yet, and the
            // previous hand's baseline is gone.
            self.prev_hand.clear();
            self.last_drawn = None;
            println!(
                "\n══ hand {} — dealer {dealer:?}, round wind {wind:?} ══",
                self.hand_no
            );
            for event in &deal {
                if let EventKind::FlowerExposed { by, flower } = &event.kind {
                    println!(
                        "  deal: {by:?} exposes {}",
                        tiles::tile(TileKind::Flower(*flower), self.glyphs)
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

            // Interactive mode asks after every hand; --auto mode
            // plays the whole one-East match without stopping.
            if self.human.is_some() && !self.ask_yes("\nplay another hand? [y/N]: ") {
                break;
            }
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
fn parse_free_form(line: &str, commands: &[Command]) -> Option<Command> {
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
        "usage: sikwu-repl [--auto] [--seat <E|S|W|N>] [--seed <u64>] [--stay] [--tiles <emoji|english>]"
    );
    println!("  (no flags: interactive — you + three legal-command AIs)");
    println!("  --stay: dealer_stays_on_draw = true (the FR-R1 default);");
    println!("          without it the dealer rotates on draws, so matches finish fast");
    println!("  --tiles: how tiles render (client-side only):");
    println!("          emoji   the Unicode mahjong tiles 🀀–🀩 (the real tile pictures);");
    println!("          english bracketed labels: [5 char], [2 bamboo], [3 dots]");
    std::process::exit(2);
}

/// Parse the `--tiles` value.
fn parse_tiles(text: &str) -> Option<Scheme> {
    match text {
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
    let mut scheme = Scheme::Emoji;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--auto" => auto = true,
            "--stay" => stay_on_draw = true,
            "--seat" => {
                i += 1;
                match parse_seat(args.get(i).expect("--seat takes a value")) {
                    Some(seat) => cli_seat = Some(seat),
                    None => usage(),
                }
            }
            "--seed" => {
                i += 1;
                seed = match parse_seed(args.get(i).expect("--seed takes a value")) {
                    Some(value) => value,
                    None => usage(),
                };
            }
            "--tiles" => {
                i += 1;
                scheme = match parse_tiles(args.get(i).expect("--tiles takes a value")) {
                    Some(value) => value,
                    None => usage(),
                };
            }
            _ => usage(),
        }
        i += 1;
    }
    let human: Option<Seat> = if auto {
        None
    } else if let Some(seat) = cli_seat {
        Some(seat)
    } else {
        print!("your seat (E/S/W/N, default E): ");
        io::stdout().flush().ok();
        let line = io::stdin()
            .lock()
            .lines()
            .next()
            .and_then(|r| r.ok())
            .unwrap_or_default();
        Some(parse_seat(line.trim()).unwrap_or(Seat::East))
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
        glyphs: scheme,
    };

    println!();
    if auto {
        println!("sikwu REPL — four legal-command AIs, one full one-East match (seed {seed}).");
    } else {
        println!(
            "sikwu REPL — you are {:?}; the other three seats are legal-command AIs (seed {seed}).",
            human.expect("interactive mode has a human seat")
        );
        if stay_on_draw {
            println!("dealer stays on a draw: yes (--stay, the FR-R1 default)");
        } else {
            println!("dealer stays on a draw: no (pass --stay for the FR-R1 default)");
        }
        println!("type 'help' at a prompt for the command reference, 'board' to re-render.");
        if scheme == Scheme::Emoji {
            println!("tile glyphs: emoji (if they print as boxes, pass --tiles english)");
        }
    }

    repl.play_match();
}
