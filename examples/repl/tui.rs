//! Stage 2 of the REPL's TUI effort: the alternate-screen terminal
//! UI with full-frame redraws.
//!
//! The layout is a fixed frame, redrawn whole on every state change
//! (the cursor stays hidden; nothing scrolls):
//!
//! ```text
//!   ═══ hand 1 · round wind East · dealer East · wall 106 live / 24 dead ═══
//!
//!   your hand (11): 🀐 🀓 🀓 🀘 🀇 🀋 🀁 🀂 🀃 🀄 🀅  |  🀞 (just drew)
//!   your melds: …
//!
//!   rivers:
//!     E   …
//!     S   …
//!     W   …
//!     N   …
//!   scores (pts): E 0  S 0  W 0  N 0
//!   ────────────────────────────────────────────────────────────────────
//!     you: discards 🀚
//!   it's your turn — a head draw · discard one of your 11 tiles
//!   🀐 🀓 🀓 🀘 🀇 [tsumo]
//!       ^^
//!   ←/→ choose · ⏎ play · type a command · h help · q quit
//! ```
//!
//! The underbracketed row is the interactive selector:
//! - on your turn it is your hand — the tiles in canonical order with
//!   the drawn tile shown last and bold — plus the in-turn kongs and
//!   `tsumo` when legal;
//! - in a claims phase it is your claim options (`[win]`, `[pung]`,
//!   `[chow …]`, `[pass]`, …).
//!
//! ←/→ move the underbracket, ⏎ plays the selected move. You can also
//! type a command directly (`d 5m`, `tsumo`, `pass`, `kong c 4s`, …)
//! and submit it with ⏎; a slip the engine declines is flashed and
//! the selection stands. The engine remains authoritative: every
//! offered move comes from `legal_commands` (F1) and is applied
//! through `apply`; the TUI adds no engine data and no wire changes.
//!
//! `q`/Esc (with the typed text empty) leaves the table; at a
//! terminal frame ⏎ (or `y`) starts the next hand and `q`/`n`/Esc
//! ends the match. The terminal is restored on every exit path, even
//! a panic (see [`TermGuard`]).

use std::io::{self, Write};

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use crossterm::style::Stylize;
use crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, SetTitle, disable_raw_mode,
    enable_raw_mode,
};

use crate::repl::{self, Repl};
use crate::tiles::{self, Scheme};
use sikwu::command::{Command, KongKind};
use sikwu::engine::Engine;
use sikwu::event::EventKind;
use sikwu::hand::Seat;
use sikwu::observation::MeldView;
use sikwu::phase::{Outcome, Phase, PhasePublic, TurnSource};
use sikwu::tile::{TileId, TileKind};

/// The minimum window width at which a game frame is coherent; below
/// it the TUI shows the resize notice instead.
const MIN_W: usize = 44;

// ---------------------------------------------------------------------
// Terminal guard
// ---------------------------------------------------------------------

/// Owns the terminal mode for the TUI's lifetime: raw mode, the
/// alternate screen, and the hidden cursor. Restores all of it on
/// drop (even on panic), so a crash never leaves the terminal raw or
/// on the alternate screen.
struct TermGuard;

impl TermGuard {
    /// Enter the TUI's terminal mode. Exits the process (leaving the
    /// terminal as it was) if raw mode cannot be entered — the TUI is
    /// unusable without it.
    fn enter() -> Self {
        if let Err(e) = enable_raw_mode() {
            eprintln!("sikwu-repl: could not enter raw mode: {e}");
            std::process::exit(1);
        }
        let _ = crossterm::execute!(
            io::stdout(),
            SetTitle("sikwu — hong kong mahjong"),
            EnterAlternateScreen,
            Hide
        );
        Self
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(io::stdout(), Show, LeaveAlternateScreen);
        let _ = disable_raw_mode();
    }
}

// ---------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------

/// A key the TUI cares about (everything else is ignored).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Left,
    Right,
    Enter,
    Backspace,
    Esc,
    Q,
    H,
    /// The window was resized — the caller simply redraws.
    Resize,
    Char(char),
}

/// Translate a raw key event into a [`Key`] (key-Press events only;
/// repeats and releases are ignored).
fn to_key(k: &KeyEvent) -> Option<Key> {
    if k.kind != KeyEventKind::Press {
        return None;
    }
    match k.code {
        KeyCode::Left => Some(Key::Left),
        KeyCode::Right => Some(Key::Right),
        KeyCode::Enter => Some(Key::Enter),
        KeyCode::Backspace => Some(Key::Backspace),
        KeyCode::Esc => Some(Key::Esc),
        KeyCode::Char('q') | KeyCode::Char('Q') => Some(Key::Q),
        KeyCode::Char('h') | KeyCode::Char('H') => Some(Key::H),
        KeyCode::Char(c) => Some(Key::Char(c)),
        _ => None,
    }
}

impl Repl {
    /// Block until a key the TUI cares about is pressed (or the window
    /// is resized — then [`Key::Resize`]). `None` if the event stream
    /// errors (treated as the user leaving).
    fn wait_key(&mut self) -> Option<Key> {
        loop {
            match event::read() {
                Ok(Event::Key(k)) => {
                    if let Some(key) = to_key(&k) {
                        return Some(key);
                    }
                }
                Ok(Event::Resize(w, h)) => {
                    self.term_w = w as usize;
                    self.term_h = h as usize;
                    return Some(Key::Resize);
                }
                Ok(_) => {} // paste, focus — ignored
                Err(_) => return None,
            }
        }
    }
}

// ---------------------------------------------------------------------
// The selector row
// ---------------------------------------------------------------------

/// What a selector entry is; its label and colors are derived at draw
/// time so the selected state can be re-styled per frame.
#[derive(Debug, Clone, Copy)]
enum ItemKind {
    /// A discard of the tile.
    Tile(TileKind),
    /// An in-turn kong (the quad's tile, or the pung's for `Added`).
    Kong(KongKind, TileKind),
    Tsumo,
    Win,
    Pung,
    /// A chow claim (the run, engine order).
    Chow([TileKind; 3]),
    Pass,
}

/// One selectable entry: a legal command plus its presentation.
struct SelItem {
    cmd: Command,
    kind: ItemKind,
    /// The drawn tile, shown bold (client-side annotation).
    drawn: bool,
}

impl SelItem {
    fn from_cmd(cmd: Command) -> SelItem {
        let kind = match &cmd {
            Command::Discard { tile, .. } => ItemKind::Tile(*tile),
            Command::Kong { kind, tile, .. } => ItemKind::Kong(*kind, *tile),
            Command::Tsumo { .. } => ItemKind::Tsumo,
            Command::Win { .. } => ItemKind::Win,
            Command::Pung { .. } => ItemKind::Pung,
            Command::Chow { run, .. } => ItemKind::Chow(*run),
            Command::Pass { .. } => ItemKind::Pass,
        };
        SelItem {
            cmd,
            kind,
            drawn: false,
        }
    }

    /// The display width in cells (the mahjong emoji are full-width,
    /// so 2 in the `emoji` scheme).
    fn width(&self, scheme: Scheme) -> usize {
        match &self.kind {
            ItemKind::Tile(tile) => tiles::tile_width(*tile, scheme),
            ItemKind::Kong(kind, tile) => match kind {
                KongKind::Concealed | KongKind::Open => 7 + tiles::tile_width(*tile, scheme),
                KongKind::Added => 8 + tiles::tile_width(*tile, scheme),
            },
            ItemKind::Tsumo => "[tsumo]".len(),
            ItemKind::Win => "[win]".len(),
            ItemKind::Pung => "[pung]".len(),
            ItemKind::Pass => "[pass]".len(),
            ItemKind::Chow(run) => {
                9 + run
                    .iter()
                    .map(|t| tiles::tile_width(*t, scheme))
                    .sum::<usize>()
            }
        }
    }

    /// The styled label for one frame (the selection underlined, the
    /// drawn tile bold).
    fn render(&self, scheme: Scheme, selected: bool) -> String {
        let s = match &self.kind {
            ItemKind::Tile(tile) => tiles::tile(*tile, scheme),
            ItemKind::Kong(kind, tile) => {
                let prefix = match kind {
                    KongKind::Concealed | KongKind::Open => "[kong ",
                    KongKind::Added => "[+kong ",
                };
                format!("{prefix}{}", tiles::tile(*tile, scheme))
                    .cyan()
                    .to_string()
            }
            ItemKind::Tsumo => "[tsumo]".green().bold().to_string(),
            ItemKind::Win => "[win]".red().bold().to_string(),
            ItemKind::Pung => "[pung]".yellow().to_string(),
            ItemKind::Chow(run) => format!(
                "[chow {} {} {}]",
                tiles::tile(run[0], scheme),
                tiles::tile(run[1], scheme),
                tiles::tile(run[2], scheme)
            )
            .yellow()
            .to_string(),
            ItemKind::Pass => "[pass]".grey().to_string(),
        };
        let s = if self.drawn { s.bold().to_string() } else { s };
        if selected {
            s.underlined().to_string()
        } else {
            s
        }
    }
}

/// The interactive strip: the legal commands as a selectable row,
/// wrapped to fit, with the underbracket directly beneath the
/// selected entry.
struct Selector {
    items: Vec<SelItem>,
    selected: usize,
    scheme: Scheme,
}

impl Selector {
    fn new(commands: Vec<Command>, scheme: Scheme) -> Selector {
        Selector {
            items: commands.into_iter().map(SelItem::from_cmd).collect(),
            selected: 0,
            scheme,
        }
    }

    fn move_left(&mut self) {
        if self.selected > 0 {
            self.selected -= 1;
        }
    }

    fn move_right(&mut self) {
        if self.selected + 1 < self.items.len() {
            self.selected += 1;
        }
    }

    /// The entries' commands (for the free-form parser's validation
    /// against the legal set).
    fn commands(&self) -> Vec<Command> {
        self.items.iter().map(|item| item.cmd).collect()
    }

    /// The row's lines (wrapped at `wrap` cells) with the underbracket
    /// inserted directly beneath the line holding the selected entry.
    fn render(&self, wrap: usize) -> Vec<String> {
        // Greedy wrap: an item starts a new line if it would not fit.
        let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
        let mut cur = 0usize;
        for i in 0..self.items.len() {
            let w = self.items[i].width(self.scheme);
            if cur > 0 && cur + 1 + w > wrap {
                lines.push(Vec::new());
                cur = 0;
            }
            cur = if cur == 0 { w } else { cur + 1 + w };
            lines.last_mut().expect("at least one line").push(i);
        }

        let mut out = Vec::with_capacity(lines.len() + 1);
        for line in &lines {
            let mut row = "  ".to_string();
            for (j, &i) in line.iter().enumerate() {
                if j > 0 {
                    row.push(' ');
                }
                row.push_str(&self.items[i].render(self.scheme, i == self.selected));
            }
            out.push(row);

            // The underbracket, directly beneath the selected entry.
            if let Some(pos) = line.iter().position(|&i| i == self.selected) {
                let mut col = 2usize; // the row's indent
                for &j in line.iter().take(pos) {
                    col += self.items[j].width(self.scheme) + 1;
                }
                let w = self.items[self.selected].width(self.scheme);
                // A single caret for one-cell labels, a centred caret
                // for wider ones.
                let caret = if w <= 2 {
                    "^".repeat(w)
                } else {
                    format!("{}^", " ".repeat(w / 2))
                };
                out.push(format!("{}{}", " ".repeat(col), caret));
            }
        }
        out
    }
}

// ---------------------------------------------------------------------
// Static selectors (seat choice)
// ---------------------------------------------------------------------

/// A static entry for the non-game selectors: a styled label and its
/// display width (no wrapping — the seat row is short).
struct StaticItem {
    label: String,
    width: usize,
}

/// A ←/→/⏎ selector loop over static items. `None` if the user quits
/// or the event stream errors.
fn static_select(repl: &mut Repl, title: &str, items: &[StaticItem], help: &str) -> Option<usize> {
    let mut selected = 0usize;
    loop {
        let mut lines: Vec<String> = Vec::new();
        lines.push(String::new());
        lines.push(title.bold().to_string());
        lines.push(String::new());
        let mut row = "  ".to_string();
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                row.push(' ');
            }
            let label = if i == selected {
                item.label.clone().underlined().to_string()
            } else {
                item.label.clone()
            };
            row.push_str(&label);
        }
        lines.push(row);
        let mut col = 2usize;
        for item in items.iter().take(selected) {
            col += item.width + 1;
        }
        let w = items[selected].width;
        let caret = if w <= 2 {
            "^".repeat(w)
        } else {
            format!("{}^", " ".repeat(w / 2))
        };
        lines.push(format!("{}{}", " ".repeat(col), caret));
        lines.push(String::new());
        for line in tiles::wrap_cells(&format!("  {help}"), repl.term_w, 2) {
            lines.push(line.dim().to_string());
        }
        repl.print_frame(&lines);
        match repl.wait_key()? {
            Key::Left => {
                selected = selected.saturating_sub(1);
            }
            Key::Right => {
                if selected + 1 < items.len() {
                    selected += 1;
                }
            }
            Key::Enter => return Some(selected),
            Key::Q | Key::Esc => return None,
            _ => {}
        }
    }
}

/// The seat labels, colored like the winds (bold white).
fn seat_items() -> [StaticItem; 4] {
    [
        StaticItem {
            label: "[east]".white().bold().to_string(),
            width: 7,
        },
        StaticItem {
            label: "[south]".white().bold().to_string(),
            width: 8,
        },
        StaticItem {
            label: "[west]".white().bold().to_string(),
            width: 7,
        },
        StaticItem {
            label: "[north]".white().bold().to_string(),
            width: 8,
        },
    ]
}

/// Wrap a plain line (its leading spaces included) to `width` and
/// apply the same style to every resulting line.
fn styled_wrap(
    plain: String,
    width: usize,
    indent: usize,
    style: impl Fn(String) -> String,
) -> Vec<String> {
    tiles::wrap_cells(&plain, width, indent)
        .into_iter()
        .map(style)
        .collect()
}

// ---------------------------------------------------------------------
// Frames
// ---------------------------------------------------------------------

impl Repl {
    /// Write one frame: full-screen clear, top-anchored, cursor stays
    /// hidden. A frame that does not fit the window is replaced by the
    /// resize notice (the window is re-measured on every resize event,
    /// so the real frame returns as soon as it fits).
    fn print_frame(&self, lines: &[String]) {
        let final_lines: Vec<String> = if self.term_w < MIN_W || lines.len() > self.term_h {
            self.resize_notice(lines)
        } else {
            lines.to_vec()
        };
        let mut buf = String::new();
        for line in &final_lines {
            buf.push_str(line);
            buf.push('\n');
        }
        let _ = crossterm::execute!(io::stdout(), MoveTo(0, 0), Clear(ClearType::All));
        let _ = io::stdout().write_all(buf.as_bytes());
        let _ = io::stdout().flush();
    }

    /// The "please resize" stand-in shown while a frame does not fit
    /// the window.
    fn resize_notice(&self, lines: &[String]) -> Vec<String> {
        let mut out = vec![String::new()];
        out.extend(styled_wrap(
            "  the terminal is too small for this frame".to_string(),
            self.term_w,
            2,
            |s| s.bold().to_string(),
        ));
        if self.term_w >= 64 {
            let need_w = lines
                .iter()
                .map(|l| tiles::cells(l))
                .max()
                .unwrap_or(MIN_W)
                .max(MIN_W);
            let need_h = lines.len().max(self.term_h);
            out.extend(styled_wrap(
                format!(
                    "  you have {} columns × {} lines — this frame needs {} × {}",
                    self.term_w, self.term_h, need_w, need_h
                ),
                self.term_w,
                2,
                |s| s,
            ));
        }
        out.extend(styled_wrap(
            "  make the window bigger — the frame returns when it fits".to_string(),
            self.term_w,
            2,
            |s| s.dim().to_string(),
        ));
        out.truncate(self.term_h.max(1));
        out
    }

    /// The frame separator (dim, board → action area), sized to the
    /// window.
    fn separator(&self) -> String {
        ("  ".to_string() + &"─".repeat(self.term_w.saturating_sub(2)))
            .dim()
            .to_string()
    }

    /// The recent feed lines (the last few of the event feed — the
    /// count adapts to the window height so a tall board still fits).
    fn feed_lines(&self) -> Vec<String> {
        let n = if self.term_h >= 28 {
            4
        } else if self.term_h >= 24 {
            2
        } else {
            0
        };
        let start = self.feed.len().saturating_sub(n);
        let mut out = Vec::new();
        for line in &self.feed[start..] {
            for wrapped in tiles::wrap_cells(&format!("  {line}"), self.term_w, 2) {
                out.push(wrapped.dim().to_string());
            }
        }
        out
    }

    /// The board section of a game frame: header, the hand (the drawn
    /// tile set apart), the viewer's melds and flowers, the rivers,
    /// and the scores.
    fn board_lines(&self, engine: &Engine) -> Vec<String> {
        let obs = engine.observe(self.viewer());
        let mut lines: Vec<String> = Vec::new();

        let header = format!(
            "hand {} · round wind {:?} · dealer {:?} · wall {} live / {} dead",
            self.hand_no,
            obs.round_wind,
            obs.dealer,
            obs.wall.live_remaining,
            obs.wall.dead_remaining
        );
        let framed = format!("═══ {header} ═══");
        // The framed header overflows narrow windows; the plain one
        // wraps instead.
        if tiles::cells(&framed) <= self.term_w {
            lines.push(framed.bold().to_string());
        } else {
            for line in tiles::wrap_cells(&format!("  {header}"), self.term_w, 2) {
                lines.push(line.bold().to_string());
            }
        }
        lines.push(String::new());

        // The hand, with the drawn tile set apart (the client-side
        // observation diff — the authoritative stream is untouched).
        // Wraps under the prefix when the window is narrow.
        let hand = &obs.hand;
        let prefix = format!("  your hand ({}): ", hand.len());
        let avail = self.term_w.saturating_sub(prefix.len());
        let base = if let Some(drawn) = self.drawn_tile(engine) {
            let mut base = hand.clone();
            if let Some(pos) = base.iter().position(|id| id.kind() == drawn) {
                base.remove(pos);
            }
            base
        } else {
            hand.clone()
        };
        let mut rows = tiles::tile_lines(&base, self.glyphs, avail);
        if let Some(drawn) = self.drawn_tile(engine) {
            let drawn_part = format!("| {} (just drew)", tiles::tile(drawn, self.glyphs).bold());
            match rows.last_mut() {
                Some(last) if tiles::cells(last) + 2 + tiles::cells(&drawn_part) <= avail => {
                    last.push_str(&format!("  {drawn_part}"));
                }
                _ => rows.push(drawn_part),
            }
        }
        for (i, row) in rows.iter().enumerate() {
            lines.push(if i == 0 {
                format!("{prefix}{row}")
            } else {
                format!("{}{row}", " ".repeat(prefix.len()))
            });
        }

        let yours: Vec<&MeldView> = obs.melds.iter().filter(|m| m.by == self.viewer()).collect();
        if !yours.is_empty() {
            lines.push(format!(
                "  your melds: {}",
                yours
                    .iter()
                    .map(|m| repl::meld_str(m, self.glyphs))
                    .collect::<Vec<_>>()
                    .join("  |  ")
            ));
        }
        let flowers = &obs.flowers[self.viewer().index()];
        if !flowers.is_empty() {
            lines.push(format!(
                "  your flowers: {}",
                flowers
                    .iter()
                    .map(|f| tiles::tile(TileKind::Flower(*f), self.glyphs))
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }

        lines.push(String::new());
        lines.push("  rivers:".to_string());
        for index in 0..4 {
            let seat = Seat::from_index(index).expect("a seat index is in 0..4");
            let wrapped = tiles::tile_lines(
                &obs.rivers[index],
                self.glyphs,
                self.term_w.saturating_sub(8),
            );
            for (i, row) in wrapped.iter().enumerate() {
                if i == 0 {
                    lines.push(format!("    {:<3} {row}", repl::seat_short(seat)));
                } else {
                    lines.push(format!("        {row}"));
                }
            }
        }

        let s = &self.match_.scores;
        lines.push(format!(
            "  scores (pts): E {}  S {}  W {}  N {}",
            s[0].to_json(),
            s[1].to_json(),
            s[2].to_json(),
            s[3].to_json()
        ));
        lines
    }

    /// The human's prompt frame: the board, the feed, the note, the
    /// selector row, a flashed error if any, and the key help.
    fn draw_select_frame(
        &self,
        engine: &Engine,
        note: &str,
        sel: &Selector,
        buffer: &str,
        error: &Option<String>,
    ) {
        let mut lines = self.board_lines(engine);
        lines.push(self.separator());
        lines.extend(self.feed_lines());
        lines.extend(styled_wrap(note.to_string(), self.term_w, 2, |s| s));
        lines.extend(sel.render(self.term_w.saturating_sub(2)));
        if let Some(err) = error {
            lines.extend(styled_wrap(format!("  {err}"), self.term_w, 2, |s| {
                s.red().to_string()
            }));
        }
        if buffer.is_empty() {
            lines.extend(styled_wrap(
                "  ←/→ choose · ⏎ play · type a command · h help · q quit".to_string(),
                self.term_w,
                2,
                |s| s.dim().to_string(),
            ));
        } else {
            let plain = format!("  > {buffer}   ⏎ submit · esc clear");
            if tiles::cells(&plain) <= self.term_w {
                lines.push(
                    format!("  > {buffer}").bold().to_string()
                        + "   ⏎ submit · esc clear".dim().to_string().as_str(),
                );
            } else {
                lines.extend(styled_wrap(plain, self.term_w, 2, |s| s.bold().to_string()));
            }
        }
        self.print_frame(&lines);
    }

    /// The terminal frame: the board, the feed, the reveal, and the
    /// next-hand prompt.
    fn draw_terminal_frame(&self, engine: &Engine, outcome: &Outcome) {
        let mut lines = self.board_lines(engine);
        lines.push(self.separator());
        lines.extend(self.feed_lines());
        lines.extend(self.terminal_lines(engine, outcome));
        lines.push("  ⏎ next hand · q end the match".dim().to_string());
        self.print_frame(&lines);
    }

    /// The terminal reveal (the action area of the terminal frame):
    /// the outcome, the revealed hands, and the transfers — the
    /// engine's own view, rendered from the public observation.
    fn terminal_lines(&self, engine: &Engine, outcome: &Outcome) -> Vec<String> {
        let obs = engine.observe(self.viewer());
        let mut out = Vec::new();
        match outcome {
            Outcome::Win { winners, transfers } => {
                for winner in winners {
                    let fans = winner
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
                        .join(", ");
                    out.extend(styled_wrap(
                        format!(
                            "  ★ {:?} WINS — {} faan ({}) — {} points",
                            winner.winner,
                            winner.total,
                            fans,
                            winner.points.to_json()
                        ),
                        self.term_w,
                        2,
                        |s| s.red().bold().to_string(),
                    ));
                }
                if let Some(revealed) = &obs.winner_hands {
                    for hand in revealed {
                        let melds: Vec<String> = hand
                            .melds
                            .iter()
                            .map(|m| repl::meld_str(m, self.glyphs))
                            .collect();
                        let plain = if melds.is_empty() {
                            format!(
                                "    {}'s hand: {}",
                                repl::seat_short(hand.winner),
                                tiles::tiles(&hand.hand, self.glyphs)
                            )
                        } else {
                            format!(
                                "    {}'s hand: {}  +  {}",
                                repl::seat_short(hand.winner),
                                tiles::tiles(&hand.hand, self.glyphs),
                                melds.join("  |  ")
                            )
                        };
                        out.extend(styled_wrap(plain, self.term_w, 4, |s| s));
                    }
                }
                out.extend(styled_wrap(
                    format!(
                        "    transfers: E {:+}  S {:+}  W {:+}  N {:+}",
                        transfers[0].to_json(),
                        transfers[1].to_json(),
                        transfers[2].to_json(),
                        transfers[3].to_json()
                    ),
                    self.term_w,
                    4,
                    |s| s,
                ));
            }
            Outcome::FalseWin { by, penalty } => {
                out.extend(styled_wrap(
                    format!(
                        "  ✗ {:?} declared a FALSE WIN (no winning shape, or below the 3-fan minimum)",
                        by
                    ),
                    self.term_w,
                    2,
                    |s| s.yellow().to_string(),
                ));
                if let Some(revealed) = &obs.winner_hands {
                    for hand in revealed {
                        out.extend(styled_wrap(
                            format!(
                                "    {}'s hand: {}",
                                repl::seat_short(hand.winner),
                                tiles::tiles(&hand.hand, self.glyphs)
                            ),
                            self.term_w,
                            4,
                            |s| s,
                        ));
                    }
                }
                out.extend(styled_wrap(
                    format!(
                        "    penalty: E {:+}  S {:+}  W {:+}  N {:+}",
                        penalty[0].to_json(),
                        penalty[1].to_json(),
                        penalty[2].to_json(),
                        penalty[3].to_json()
                    ),
                    self.term_w,
                    4,
                    |s| s,
                ));
            }
            Outcome::Draw => {
                out.extend(styled_wrap(
                    "  — drawn hand: the wall was exhausted, no score change.".to_string(),
                    self.term_w,
                    2,
                    |s| s,
                ));
            }
        }
        if matches!(outcome, Outcome::FalseWin { .. }) {
            out.extend(styled_wrap(
                "  (the false hand is replayed on the same wall — FR-M4)".to_string(),
                self.term_w,
                2,
                |s| s.dim().to_string(),
            ));
        }
        out
    }
}

// ---------------------------------------------------------------------
// The human's prompt: the selector loop
// ---------------------------------------------------------------------

impl Repl {
    /// The human's prompt: the selector loop. `None` if the user quits
    /// (q/Esc with the typed text empty, or the event stream errored);
    /// `Some(cmd)` on ⏎ — the selected entry, or a typed free-form
    /// command. A free-form slip that the engine would decline is
    /// flashed and the loop continues.
    fn selector_loop(
        &mut self,
        engine: &Engine,
        note: &str,
        sel: &mut Selector,
    ) -> Option<Command> {
        let mut buffer = String::new();
        let mut error = self.last_error.take();
        loop {
            self.draw_select_frame(engine, note, sel, &buffer, &error);
            match self.wait_key()? {
                Key::Left => {
                    sel.move_left();
                    error = None;
                }
                Key::Right => {
                    sel.move_right();
                    error = None;
                }
                Key::Enter => {
                    if buffer.is_empty() {
                        return Some(sel.items[sel.selected].cmd);
                    }
                    match repl::parse_free_form(&buffer, &sel.commands()) {
                        Some(cmd) => return Some(cmd),
                        None => error = Some("can't read that — press h for help".to_string()),
                    }
                    buffer.clear();
                }
                Key::Backspace => {
                    buffer.pop();
                }
                Key::Esc => {
                    if buffer.is_empty() {
                        return None;
                    }
                    buffer.clear();
                }
                Key::Q => {
                    if buffer.is_empty() {
                        return None;
                    }
                    buffer.push('q');
                }
                Key::H => {
                    if buffer.is_empty() {
                        self.draw_help();
                        let _ = self.wait_key();
                    } else {
                        buffer.push('h');
                    }
                }
                Key::Resize => {} // the loop redraws at the new size
                Key::Char(c) => buffer.push(c),
            }
        }
    }

    /// The in-turn action-area note.
    fn in_turn_note(&self, engine: &Engine, seat: Seat, source: &TurnSource) -> String {
        let n = engine.observe(seat).hand.len();
        let label = match source {
            TurnSource::Deal => "the deal (14 tiles)",
            TurnSource::Head => "a head draw",
            TurnSource::Tail => "a replacement draw",
            TurnSource::Claim => "a claimed discard (discard only)",
        };
        let mut note = format!("  it's your turn — {label} · discard one of your {n} tiles");
        if self.drawn_tile(engine).is_some() {
            note.push_str(" · bold = the tile you just drew");
        }
        note
    }

    /// The claims action-area note (the public projection — never the
    /// private eligibility map).
    fn claims_note(&self, engine: &Engine) -> String {
        let obs = engine.observe(self.viewer());
        match obs.phase {
            PhasePublic::ClaimsOpen { discard, from } => format!(
                "  {from:?} just discarded {} — claims are open",
                tiles::tile(discard.kind(), self.glyphs)
            ),
            PhasePublic::RobKongClaims { konger, tile } => match tile {
                Some(tile) => format!(
                    "  {konger:?} declares a face-up kong of {} — rob it or pass",
                    tiles::tile(tile, self.glyphs)
                ),
                None => format!(
                    "  {konger:?} declares a concealed kong (the tile stays hidden) — rob it or pass"
                ),
            },
            _ => "  claims are open".to_string(),
        }
    }

    /// The in-turn selector: the hand as discards (canonical order,
    /// the drawn tile moved last — the way the table shows it), then
    /// the in-turn kongs and `tsumo` when legal.
    fn build_hand_selector(&self, engine: &Engine, seat: Seat) -> Selector {
        let commands = engine.legal_commands(seat);
        let drawn = self.drawn_tile(engine);
        let (mut discards, extras): (Vec<Command>, Vec<Command>) = commands
            .into_iter()
            .partition(|c| matches!(c, Command::Discard { .. }));
        if let Some(drawn) = drawn {
            if let Some(pos) = discards
                .iter()
                .position(|c| matches!(c, Command::Discard { tile, .. } if *tile == drawn))
            {
                let item = discards.remove(pos);
                discards.push(item);
            }
        }
        let mut sel = Selector::new(discards, self.glyphs);
        for item in &mut sel.items {
            if let ItemKind::Tile(tile) = item.kind {
                item.drawn = Some(tile) == drawn;
            }
        }
        sel.items.extend(extras.into_iter().map(SelItem::from_cmd));
        sel
    }
}

// ---------------------------------------------------------------------
// Steps and the match drive
// ---------------------------------------------------------------------

impl Repl {
    /// The human's step: a legal command is always accepted (F1); a
    /// free-form slip that the engine declines is flashed and the
    /// prompt returns (the selection stands).
    fn human_apply(&mut self, engine: &mut Engine, cmd: Command, seat: Seat) {
        match self.apply_step(engine, cmd, seat) {
            Ok((feed, is_pass)) => {
                if !is_pass {
                    self.feed_push(format!("you: {feed}"));
                }
                self.last_error = None;
            }
            Err(e) => {
                self.last_error = Some(format!("the engine declined: {e}"));
            }
        }
    }

    /// The AI's step: an `Err` on a legal command is an F1 violation.
    fn ai_apply(&mut self, engine: &mut Engine, cmd: Command, seat: Seat) {
        let (feed, is_pass) = self.apply_step(engine, cmd, seat).unwrap_or_else(|e| {
            panic!("F1 violation — {seat:?}'s legal command {cmd:?} was rejected: {e}")
        });
        // AI passes in claim phases stay silent (signal-to-noise).
        if !is_pass {
            self.feed_push(format!("{seat:?}: {feed}"));
        }
    }

    /// The terminal pause: the reveal frame, ⏎/y for the next hand,
    /// q/n/Esc to end the match. Sets `quit` when the match ends.
    fn terminal_pause(&mut self, engine: &Engine, outcome: &Outcome) {
        let headline = match outcome {
            Outcome::Win { winners, .. } => {
                let names = winners
                    .iter()
                    .map(|w| format!("{:?}", w.winner))
                    .collect::<Vec<_>>()
                    .join(" & ");
                format!("★ {names} win")
            }
            Outcome::FalseWin { by, .. } => format!("✗ {by:?} false win (penalty applied)"),
            Outcome::Draw => "— drawn hand".to_string(),
        };
        self.feed_push(headline);
        loop {
            self.draw_terminal_frame(engine, outcome);
            match self.wait_key() {
                Some(Key::Enter) | Some(Key::Char('y')) | Some(Key::Char('Y')) => return,
                Some(Key::Q) | Some(Key::Char('n')) | Some(Key::Esc) | None => {
                    self.quit = true;
                    return;
                }
                Some(_) => {}
            }
        }
    }

    /// Drive one hand to its terminal outcome through the TUI.
    /// `None` if the user left mid-hand (`quit` and `quit_mid_hand`
    /// are set).
    fn play_hand_tui(&mut self, engine: &mut Engine) -> Option<Outcome> {
        loop {
            match &engine.state().phase {
                Phase::InTurn { seat, source } => {
                    if Some(*seat) == self.human {
                        let note = self.in_turn_note(engine, *seat, source);
                        let mut sel = self.build_hand_selector(engine, *seat);
                        let Some(cmd) = self.selector_loop(engine, &note, &mut sel) else {
                            self.quit = true;
                            self.quit_mid_hand = true;
                            return None;
                        };
                        self.human_apply(engine, cmd, *seat);
                    } else {
                        let commands = engine.legal_commands(*seat);
                        assert!(
                            !commands.is_empty(),
                            "the in-turn seat's legal_commands is never empty (a discard is always legal)"
                        );
                        let cmd = self.rng.pick(&commands);
                        self.ai_apply(engine, cmd, *seat);
                    }
                }
                Phase::ClaimsOpen { .. } | Phase::RobKongClaims { .. } => {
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
                            let note = self.claims_note(engine);
                            let mut sel = Selector::new(commands, self.glyphs);
                            let Some(cmd) = self.selector_loop(engine, &note, &mut sel) else {
                                self.quit = true;
                                self.quit_mid_hand = true;
                                return None;
                            };
                            self.human_apply(engine, cmd, seat);
                        } else {
                            let cmd = self.rng.pick(&commands);
                            self.ai_apply(engine, cmd, seat);
                        }
                    }
                }
                Phase::Terminal(outcome) => {
                    self.terminal_pause(engine, outcome);
                    return Some(outcome.clone());
                }
                _ => unreachable!("the engine's phase has exactly four forms"),
            }
        }
    }

    /// A full match through the TUI: hand after hand until the user
    /// quits or the one-East match is over (FR-M3).
    fn play_match_tui(&mut self) {
        let mut replaying = false;
        while !self.quit && !self.match_.game_over() {
            if !replaying {
                self.hand_no += 1;
            }
            // FR-M4/D9: a false hand is replayed on the same wall —
            // re-supplied verbatim.
            let wall = if replaying {
                self.last_wall
            } else {
                let mut wall = TileId::all();
                self.rng.shuffle(&mut wall);
                wall
            };
            self.last_wall = wall;

            let setup = self.match_.next_setup(wall);
            let (mut engine, deal) = Engine::begin_hand(setup)
                .unwrap_or_else(|e| panic!("the match's setup must always be valid: {e}"));
            // A fresh hand: the previous drawn-tile baseline is gone.
            self.prev_hand.clear();
            self.last_drawn = None;

            for event in &deal {
                if let EventKind::FlowerExposed { by, flower } = &event.kind {
                    self.feed_push(format!(
                        "deal: {by:?} exposes {}",
                        tiles::tile(TileKind::Flower(*flower), self.glyphs)
                    ));
                }
            }

            let Some(outcome) = self.play_hand_tui(&mut engine) else {
                break; // the user left mid-hand
            };
            self.match_.record(&outcome);
            replaying = matches!(outcome, Outcome::FalseWin { .. });
        }
    }
}

// ---------------------------------------------------------------------
// Static frames: seat choice, welcome, help, closing
// ---------------------------------------------------------------------

impl Repl {
    /// The frame's horizontal rule, sized to the window.
    fn rule_line(&self) -> String {
        "  ".to_string() + &"━".repeat(self.term_w.saturating_sub(2))
    }

    /// The welcome frame: ⏎ (or y) starts the match, q/Esc leaves.
    fn welcome(&mut self) -> bool {
        let seat = self.human.expect("the seat is chosen before the welcome");
        let scheme_note = match self.glyphs {
            Scheme::Emoji => {
                "  tile glyphs: emoji (if they print as boxes, restart with --tiles english)"
            }
            Scheme::English => "  tile glyphs: english labels",
        };
        loop {
            let mut lines: Vec<String> = vec![
                String::new(),
                self.rule_line().cyan().to_string(),
                "       s i k w u  —  Hong Kong mahjong (144 tiles)"
                    .bold()
                    .to_string(),
                self.rule_line().cyan().to_string(),
                String::new(),
            ];
            lines.extend(styled_wrap(
                format!(
                    "  you are {:?} · seed {} · dealer stays on a draw: {}",
                    seat,
                    self.seed,
                    if self.match_.rules.dealer_stays_on_draw {
                        "yes"
                    } else {
                        "no"
                    }
                ),
                self.term_w,
                2,
                |s| s,
            ));
            lines.push("  the other three seats are legal-command AIs".to_string());
            lines.extend(styled_wrap(scheme_note.to_string(), self.term_w, 2, |s| s));
            lines.push(String::new());
            lines.extend(styled_wrap(
                "  the engine is authoritative: every move is offered from legal_commands and checked by apply (F1)"
                    .to_string(),
                self.term_w,
                2,
                |s| s.dim().to_string(),
            ));
            lines.push(String::new());
            lines.push("  ⏎ start · q quit".dim().to_string());
            self.print_frame(&lines);
            match self.wait_key() {
                Some(Key::Enter) | Some(Key::Char('y')) | Some(Key::Char('Y')) => return true,
                Some(Key::Q) | Some(Key::Esc) | None => return false,
                Some(_) => {}
            }
        }
    }

    /// The key reference (press any key to continue).
    fn draw_help(&self) {
        let mut lines: Vec<String> = vec![String::new()];
        lines.extend(styled_wrap("  keys".to_string(), self.term_w, 2, |s| {
            s.bold().to_string()
        }));
        for plain in [
            "    ← / →      move the underbracket",
            "    ⏎ (enter)  play the selected move — or submit a typed command",
            "    esc        clear the typed text (quit when the text is empty)",
            "    h          this help",
            "    q          leave the table",
        ] {
            lines.extend(styled_wrap(plain.to_string(), self.term_w, 4, |s| s));
        }
        lines.push(String::new());
        lines.extend(styled_wrap(
            "  type a command directly (the engine stays the arbiter):".to_string(),
            self.term_w,
            2,
            |s| s.bold().to_string(),
        ));
        for plain in [
            "    d 5m / discard 5m · tsumo / t · win / w · pung",
            "    chow 6d 7d 8d · kong c|a|o 4s · pass",
        ] {
            lines.extend(styled_wrap(plain.to_string(), self.term_w, 4, |s| s));
        }
        lines.push(String::new());
        lines.extend(styled_wrap(
            "  the underbracketed row is your seat's legal_commands (F1): on your turn it is your hand (the bold tile is the one you just drew, shown last) plus the in-turn kongs and tsumo; in a claims phase it is your claim options.".to_string(),
            self.term_w,
            2,
            |s| s.dim().to_string(),
        ));
        lines.push(String::new());
        lines.extend(styled_wrap(
            "  any key to continue".to_string(),
            self.term_w,
            2,
            |s| s.dim().to_string(),
        ));
        self.print_frame(&lines);
    }

    /// The closing frame (any key exits).
    fn closing(&mut self) {
        let mut lines: Vec<String> = vec![
            String::new(),
            self.rule_line().cyan().to_string(),
            "       s i k w u  —  Hong Kong mahjong".bold().to_string(),
            self.rule_line().cyan().to_string(),
            String::new(),
        ];
        if self.quit_mid_hand {
            lines.extend(styled_wrap(
                "  you left the table mid-hand — the engine's state was authoritative".to_string(),
                self.term_w,
                2,
                |s| s.yellow().to_string(),
            ));
        }
        if self.match_.game_over() {
            lines.extend(styled_wrap(
                "  the one-East match is over (FR-M3)".to_string(),
                self.term_w,
                2,
                |s| s,
            ));
        }
        let s = &self.match_.scores;
        lines.extend(styled_wrap(
            format!(
                "  final scores: E {}  S {}  W {}  N {}",
                s[0].to_json(),
                s[1].to_json(),
                s[2].to_json(),
                s[3].to_json()
            ),
            self.term_w,
            2,
            |s| s.bold().to_string(),
        ));
        lines.extend(styled_wrap(
            format!("  hands played: {}", self.match_.hands_played()),
            self.term_w,
            2,
            |s| s,
        ));
        lines.push(String::new());
        lines.extend(styled_wrap(
            "  thanks for playing — press any key".to_string(),
            self.term_w,
            2,
            |s| s.dim().to_string(),
        ));
        self.print_frame(&lines);
        let _ = self.wait_key();
    }
}

// ---------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------

/// The interactive entry point: the alternate-screen TUI (seat choice,
/// welcome, the match, closing). Leaves the terminal restored on every
/// path.
pub fn run_tui(repl: &mut Repl) {
    let _guard = TermGuard::enter();

    // The window size (re-measured on every resize event).
    let (w, h) = crossterm::terminal::size().unwrap_or((80, 24));
    repl.term_w = w as usize;
    repl.term_h = h as usize;

    // The seat (if the CLI did not give one).
    if repl.human.is_none() {
        let Some(choice) = static_select(
            repl,
            "choose your seat",
            &seat_items(),
            "←/→ choose · ⏎ select · q quit",
        ) else {
            return;
        };
        let seats = [Seat::East, Seat::South, Seat::West, Seat::North];
        repl.human = Some(seats[choice]);
    }
    if !repl.welcome() {
        return;
    }
    repl.play_match_tui();
    repl.closing();
}
