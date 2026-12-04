//! Stage 2 of the REPL's TUI effort: the alternate-screen terminal
//! UI with full-frame redraws.
//!
//! The layout is *positioned*, not streamed: line wrap is disabled,
//! and every element is drawn at an absolute (col, row) computed from
//! the current window size (top-anchored board, bottom-anchored
//! action area, the feed filling the gap). A resize re-measures the
//! window and the next redraw re-lays out every element at its new
//! position — nothing can reflow and shift a neighbour.
//!
//! ```text
//!           ═══ hand 1 · round wind East · dealer East · wall 73 live / 9 dead ═══
//!
//!     E   🀟            S   🀗            W   🀜            N   🀙
//!           scores (pts):  E 0  S 0  W 0  N 0
//!   ────────────────────────────────────────────────────────────
//!     West: discards 🀜
//!     North: discards 🀙
//!     it's your turn — a head draw · discard one of your 14 tiles
//!           🀛 🀝 🀟 🀟 🀡 🀐 🀕 🀘 🀘 🀌 🀀 🀂 🀄 🀅
//!            ^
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
use crossterm::queue;
use crossterm::style::{Print, Stylize};
use crossterm::terminal::{
    Clear, ClearType, DisableLineWrap, EnableLineWrap, EnterAlternateScreen, LeaveAlternateScreen,
    SetTitle, disable_raw_mode, enable_raw_mode,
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
/// alternate screen, the hidden cursor, and *disabled line wrap* (so
/// a positioned element can never reflow onto the next row and shift
/// the layout). Restores all of it on drop (even on panic), so a
/// crash never leaves the terminal raw, wrapped, or on the alternate
/// screen.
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
            DisableLineWrap,
            Hide
        );
        Self
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(io::stdout(), Show, EnableLineWrap, LeaveAlternateScreen);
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

    /// The entries laid out at `wrap` cells per row (greedy), plus the
    /// caret's position within the layout: `(row, col)` — the row
    /// beneath which the caret sits, and the caret's starting column
    /// relative to the first row's column.
    fn layout(&self, wrap: usize) -> (Vec<String>, Option<(usize, usize)>) {
        let wrap = wrap.max(1);
        // Greedy wrap: an item starts a new row if it would not fit.
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut cur = 0usize;
        for i in 0..self.items.len() {
            let w = self.items[i].width(self.scheme);
            if cur > 0 && cur + 1 + w > wrap {
                rows.push(Vec::new());
                cur = 0;
            }
            cur = if cur == 0 { w.min(wrap) } else { cur + 1 + w };
            rows.last_mut().expect("at least one row").push(i);
        }
        let texts: Vec<String> = rows
            .iter()
            .map(|line| {
                let mut row = String::new();
                for (j, &i) in line.iter().enumerate() {
                    if j > 0 {
                        row.push(' ');
                    }
                    row.push_str(&self.items[i].render(self.scheme, i == self.selected));
                }
                row
            })
            .collect();
        let mut caret = None;
        for (r, line) in rows.iter().enumerate() {
            if let Some(pos) = line.iter().position(|&i| i == self.selected) {
                let mut col = 0usize;
                for &j in line.iter().take(pos) {
                    col += self.items[j].width(self.scheme) + 1;
                }
                caret = Some((r, col));
                break;
            }
        }
        (texts, caret)
    }

    /// The caret mark: one caret per cell for narrow entries, a
    /// centred caret for wider ones.
    fn caret_str(width: usize) -> String {
        if width <= 2 {
            "^".repeat(width.max(1))
        } else {
            format!("{}^", " ".repeat(width / 2))
        }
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

impl StaticItem {
    /// The width is computed from the label (styled text counts its
    /// plain cells), so it can never drift out of sync with the
    /// rendering — the caret position and the centering both build on
    /// it.
    fn new(label: String) -> Self {
        let width = tiles::cells(&label);
        Self { label, width }
    }
}

/// A ←/→/⏎ selector loop over static items. `None` if the user quits
/// or the event stream errors.
fn static_select(repl: &mut Repl, title: &str, items: &[StaticItem], help: &str) -> Option<usize> {
    let mut selected = 0usize;
    loop {
        let w = repl.term_w;
        let h = repl.term_h;

        // The items side by side (labels joined by one space). If
        // they cannot fit, the frame is too small — the notice stands
        // until a resize makes room.
        let mut row = String::new();
        for item in items {
            if !row.is_empty() {
                row.push(' ');
            }
            row.push_str(&item.label);
        }
        let row_w = tiles::cells(&row);
        if row_w > w.saturating_sub(2) {
            repl.draw_notice();
            match repl.wait_key() {
                Some(Key::Q) | Some(Key::Esc) => return None,
                _ => {}
            }
            continue;
        }

        // A centered block: the title, the item row, the caret
        // beneath the selected item, then the help.
        let col0 = w.saturating_sub(row_w) / 2;
        let mid = h.saturating_sub(4) / 2;
        let mut cells = vec![cell_centered(
            mid.saturating_sub(2),
            title.bold().to_string(),
            w,
        )];
        for (i, item) in items.iter().enumerate() {
            let mut col = col0;
            for prev in items.iter().take(i) {
                col += prev.width + 1;
            }
            let label = if i == selected {
                item.label.clone().underlined().to_string()
            } else {
                item.label.clone()
            };
            cells.push(Cell::new(col, mid, label));
        }
        let mut caret_col = col0;
        for item in items.iter().take(selected) {
            caret_col += item.width + 1;
        }
        cells.push(Cell::new(
            caret_col,
            mid + 1,
            Selector::caret_str(items[selected].width),
        ));
        // The help, centered under the block (it wraps only in
        // absurdly narrow windows).
        for (i, line) in tiles::wrap_cells(help, w.saturating_sub(4), 0)
            .iter()
            .enumerate()
        {
            cells.push(cell_centered(
                mid + 3 + i,
                line.clone().dim().to_string(),
                w,
            ));
        }
        repl.draw(&cells);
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
        StaticItem::new("[east]".white().bold().to_string()),
        StaticItem::new("[south]".white().bold().to_string()),
        StaticItem::new("[west]".white().bold().to_string()),
        StaticItem::new("[north]".white().bold().to_string()),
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

/// One positioned element of a frame: styled text at an absolute
/// (col, row) on the alternate screen.
struct Cell {
    col: usize,
    row: usize,
    text: String,
}

impl Cell {
    fn new(col: usize, row: usize, text: impl Into<String>) -> Self {
        Cell {
            col,
            row,
            text: text.into(),
        }
    }
}

/// A cell centered horizontally on `row` (the margin is even on both
/// sides).
fn cell_centered(row: usize, text: String, w: usize) -> Cell {
    Cell::new(w.saturating_sub(tiles::cells(&text)) / 2, row, text)
}

/// A paragraph block starting at `top`: each paragraph wraps to
/// `w - 4` cells (blank line between paragraphs), and every line is
/// centered on the window. Styled text is safe — the escape
/// sequences carry no spaces and count no cells.
fn paragraph_cells(top: usize, w: usize, paras: &[String]) -> Vec<Cell> {
    let mut lines: Vec<String> = Vec::new();
    for p in paras {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend(tiles::wrap_cells(p, w.saturating_sub(4), 0));
    }
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| cell_centered(top + i, l.clone(), w))
        .collect()
}

impl Repl {
    /// Draw a frame: a full-screen clear, then every element at its
    /// absolute (col, row). Line wrap is disabled, so each element
    /// occupies exactly its own row — nothing can reflow and shift a
    /// neighbour. Every position is computed from the current window
    /// size, so a resize event simply re-lays out and redraws.
    fn draw(&self, cells: &[Cell]) {
        let stdout = io::stdout();
        let mut lock = stdout.lock();
        let _ = queue!(lock, MoveTo(0, 0), Clear(ClearType::All));
        for c in cells {
            // Clip to the window (wrap is off — overflow would be
            // printed past the edge), then close any styling the
            // clip may have left open (SGR state persists across
            // lines).
            let text = tiles::clip_cells(&c.text, self.term_w.saturating_sub(c.col));
            let _ = queue!(
                lock,
                MoveTo(c.col as u16, c.row as u16),
                Print(&text),
                Print("\x1b[0m")
            );
        }
        let _ = lock.flush();
    }

    /// The "please resize" stand-in, shown while a frame does not fit
    /// the window (the window is re-measured on every resize event, so
    /// the real frame returns as soon as it fits).
    fn draw_notice(&self) {
        let w = self.term_w;
        let h = self.term_h;
        let top = h.saturating_sub(5) / 2;
        self.draw(&[
            cell_centered(
                top,
                "the terminal is too small for this frame"
                    .bold()
                    .to_string(),
                w,
            ),
            cell_centered(top + 2, format!("you have {} × {}", w, h), w),
            cell_centered(
                top + 3,
                "make the window bigger — the frame returns when it fits"
                    .dim()
                    .to_string(),
                w,
            ),
        ]);
    }

    /// The board section of a game frame, top-anchored: the header
    /// (row 0, centered), the four rivers as columns across the full
    /// width, the scores (centered), and the full-width separator.
    /// Returns the cells and the separator's row (the feed starts
    /// below it).
    fn board_cells(&self, engine: &Engine) -> (Vec<Cell>, usize) {
        let obs = engine.observe(self.viewer());
        let w = self.term_w;
        let mut cells = Vec::new();

        // The header wraps (centered) on narrow windows.
        let header = format!(
            "═══ hand {} · round wind {:?} · dealer {:?} · wall {} live / {} dead ═══",
            self.hand_no,
            obs.round_wind,
            obs.dealer,
            obs.wall.live_remaining,
            obs.wall.dead_remaining
        );
        let header_lines = tiles::wrap_cells(&header, w.saturating_sub(4), 0);
        for (i, hl) in header_lines.iter().enumerate() {
            cells.push(cell_centered(i, hl.clone().bold().to_string(), w));
        }
        let header_rows = header_lines.len();

        // The rivers: four columns across the full width.
        let col_w = (w.saturating_sub(7)) / 4;
        let mut river_rows = 0usize;
        for index in 0..4 {
            let seat = Seat::from_index(index).expect("a seat index is in 0..4");
            let col = 1 + index * (col_w + 1);
            let river = tiles::tile_lines(&obs.rivers[index], self.glyphs, col_w);
            cells.push(Cell::new(
                col,
                header_rows + 1,
                repl::seat_short(seat).white().bold().to_string(),
            ));
            for (i, row) in river.iter().enumerate() {
                cells.push(Cell::new(col, header_rows + 2 + i, row.clone()));
            }
            river_rows = river_rows.max(river.len());
        }

        let scores_row = header_rows + 2 + river_rows;
        let s = &self.match_.scores;
        cells.push(cell_centered(
            scores_row,
            format!(
                "scores (pts):  E {}  S {}  W {}  N {}",
                s[0].to_json(),
                s[1].to_json(),
                s[2].to_json(),
                s[3].to_json()
            ),
            w,
        ));
        let sep_row = scores_row + 1;
        cells.push(Cell::new(0, sep_row, "─".repeat(w).dim().to_string()));
        (cells, sep_row)
    }

    /// The recent feed lines, placed in the row region `top..=bottom`
    /// (bottom-aligned: the most recent line sits lowest, next to the
    /// action area).
    fn feed_cells(&self, top: usize, bottom: usize) -> Vec<Cell> {
        if bottom < top {
            return Vec::new();
        }
        let space = bottom - top + 1;
        let mut wrapped: Vec<String> = Vec::new();
        for line in &self.feed {
            for wline in tiles::wrap_cells(&format!("  {line}"), self.term_w, 2) {
                wrapped.push(wline);
            }
        }
        let start = wrapped.len().saturating_sub(space);
        let rows = &wrapped[start..];
        let first = bottom + 1 - rows.len();
        rows.iter()
            .enumerate()
            .map(|(i, line)| Cell::new(0, first + i, line.clone().dim().to_string()))
            .collect()
    }

    /// The human's prompt frame: the board (top-anchored), the feed
    /// (the middle gap), and the bottom-anchored action area: a
    /// flashed error, the note, the hand (claims phase only — on your
    /// turn the selector *is* the hand), melds, flowers, the
    /// selector, and the key help.
    fn draw_select_frame(
        &self,
        engine: &Engine,
        note: &str,
        sel: &Selector,
        buffer: &str,
        error: &Option<String>,
        hand_is_selector: bool,
    ) {
        let w = self.term_w;
        let h = self.term_h;
        let (board, sep_row) = self.board_cells(engine);

        // Measure the bottom stack (top to bottom) before placing it.
        let wrap = w.saturating_sub(4);
        let (sel_rows, caret) = sel.layout(wrap);
        let block_h = sel_rows.len() + usize::from(caret.is_some());
        let note_wrap = tiles::wrap_cells(note, wrap, 0);
        let note_rows = note_wrap.len().min(2);
        let hand_rows = if hand_is_selector {
            Vec::new()
        } else {
            self.hand_rows(engine, wrap)
        };
        let obs = engine.observe(self.viewer());
        let yours: Vec<&MeldView> = obs.melds.iter().filter(|m| m.by == self.viewer()).collect();
        let flowers = &obs.flowers[self.viewer().index()];
        let bottom_h = usize::from(error.is_some())
            + note_rows
            + hand_rows.len()
            + usize::from(!yours.is_empty())
            + usize::from(!flowers.is_empty())
            + block_h
            + 1;
        let need_h = sep_row + 2 + bottom_h;
        if w < MIN_W || need_h > h {
            self.draw_notice();
            return;
        }

        let bottom_top = h - bottom_h;
        let mut cells = board;
        let mut r = bottom_top;
        if let Some(err) = error {
            cells.push(Cell::new(2, r, err.as_str().red().to_string()));
            r += 1;
        }
        for nline in note_wrap.iter().take(note_rows) {
            cells.push(Cell::new(2, r, nline.clone()));
            r += 1;
        }
        for hrow in &hand_rows {
            cells.push(Cell::new(2, r, hrow.clone().dim().to_string()));
            r += 1;
        }
        if !yours.is_empty() {
            cells.push(Cell::new(
                2,
                r,
                format!(
                    "your melds: {}",
                    yours
                        .iter()
                        .map(|m| repl::meld_str(m, self.glyphs))
                        .collect::<Vec<_>>()
                        .join("  |  ")
                ),
            ));
            r += 1;
        }
        if !flowers.is_empty() {
            cells.push(Cell::new(
                2,
                r,
                format!(
                    "your flowers: {}",
                    flowers
                        .iter()
                        .map(|f| tiles::tile(TileKind::Flower(*f), self.glyphs))
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
            ));
            r += 1;
        }
        // The selector block, centered. The caret occupies its own
        // row, inserted directly beneath the row holding the
        // selection — the rows below it shift down by one.
        let sel_w = sel_rows.iter().map(|s| tiles::cells(s)).max().unwrap_or(0);
        let block_col = w.saturating_sub(sel_w) / 2;
        for (i, srow) in sel_rows.iter().enumerate() {
            let row_off = i + usize::from(caret.is_some_and(|(cr, _)| i > cr));
            cells.push(Cell::new(block_col, r + row_off, srow.clone()));
        }
        if let Some((cr, cc)) = caret {
            let cw = sel.items[sel.selected].width(self.glyphs);
            cells.push(Cell::new(
                block_col + cc,
                r + cr + 1,
                Selector::caret_str(cw),
            ));
        }
        // The status row: the key help (shortened on narrow windows),
        // or the typed command.
        let status = if buffer.is_empty() {
            if w >= 54 {
                "←/→ choose · ⏎ play · type a command · h help · q quit"
                    .dim()
                    .to_string()
            } else {
                "←/→ move · ⏎ play · h help · q quit".dim().to_string()
            }
        } else {
            format!("> {}", buffer).bold().to_string()
                + "   ⏎ submit · esc clear".dim().to_string().as_str()
        };
        cells.push(Cell::new(1, h - 1, status));
        // The feed fills the gap between the separator and the
        // bottom block.
        cells.extend(self.feed_cells(sep_row + 1, bottom_top.saturating_sub(1)));
        self.draw(&cells);
    }

    /// The hand rows for the claims-phase view (the plain hand, the
    /// drawn tile not set apart — no discard is on offer), wrapped to
    /// `wrap` cells, at most two rows.
    fn hand_rows(&self, engine: &Engine, wrap: usize) -> Vec<String> {
        let obs = engine.observe(self.viewer());
        let prefix = format!("your hand ({}): ", obs.hand.len());
        let avail = wrap.saturating_sub(tiles::cells(&prefix));
        let rows = tiles::tile_lines(&obs.hand, self.glyphs, avail);
        rows.into_iter()
            .take(2)
            .enumerate()
            .map(|(i, row)| {
                if i == 0 {
                    format!("{prefix}{row}")
                } else {
                    format!("{}{row}", " ".repeat(prefix.len()))
                }
            })
            .collect()
    }

    /// The terminal frame: the board (top-anchored), the feed, the
    /// reveal (bottom-anchored), and the next-hand prompt.
    fn draw_terminal_frame(&self, engine: &Engine, outcome: &Outcome) {
        let w = self.term_w;
        let h = self.term_h;
        let (board, sep_row) = self.board_cells(engine);
        let reveal = self.terminal_lines(engine, outcome);
        let bottom_h = reveal.len() + 1;
        let need_h = sep_row + 2 + bottom_h;
        if w < MIN_W || need_h > h {
            self.draw_notice();
            return;
        }
        let bottom_top = h - bottom_h;
        let mut cells = board;
        for (i, row) in reveal.iter().enumerate() {
            cells.push(Cell::new(1, bottom_top + i, row.clone()));
        }
        cells.push(Cell::new(
            1,
            h - 1,
            "⏎ next hand · q end the match".dim().to_string(),
        ));
        cells.extend(self.feed_cells(sep_row + 1, bottom_top.saturating_sub(1)));
        self.draw(&cells);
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
    /// The human's prompt: the selector loop. `hand_is_selector` is
    /// true when the selector *is* the hand (your turn) and false in
    /// the claims phase (where the hand is shown separately). `None`
    /// if the user quits (q/Esc with the typed text empty, or the
    /// event stream errored); `Some(cmd)` on ⏎ — the selected entry,
    /// or a typed free-form command. A free-form slip that the engine
    /// would decline is flashed and the loop continues.
    fn selector_loop(
        &mut self,
        engine: &Engine,
        note: &str,
        sel: &mut Selector,
        hand_is_selector: bool,
    ) -> Option<Command> {
        let mut buffer = String::new();
        let mut error = self.last_error.take();
        loop {
            self.draw_select_frame(engine, note, sel, &buffer, &error, hand_is_selector);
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
        let mut note = format!("it's your turn — {label} · discard one of your {n} tiles");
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
                "{from:?} just discarded {} — claims are open",
                tiles::tile(discard.kind(), self.glyphs)
            ),
            PhasePublic::RobKongClaims { konger, tile } => match tile {
                Some(tile) => format!(
                    "{konger:?} declares a face-up kong of {} — rob it or pass",
                    tiles::tile(tile, self.glyphs)
                ),
                None => format!(
                    "{konger:?} declares a concealed kong (the tile stays hidden) — rob it or pass"
                ),
            },
            _ => "claims are open".to_string(),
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
                        let Some(cmd) = self.selector_loop(engine, &note, &mut sel, true) else {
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
                            let Some(cmd) = self.selector_loop(engine, &note, &mut sel, false)
                            else {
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
            let w = self.term_w;
            let h = self.term_h;
            let top = h.saturating_sub(11) / 2;
            let rule = self.rule_line().cyan().to_string();
            let paras = vec![
                format!(
                    "you are {:?} · seed {} · dealer stays on a draw: {}",
                    seat,
                    self.seed,
                    if self.match_.rules.dealer_stays_on_draw {
                        "yes"
                    } else {
                        "no"
                    }
                ),
                "the other three seats are legal-command AIs".to_string(),
                scheme_note.trim_start().to_string(),
                "the engine is authoritative: every move is offered from legal_commands and checked by apply (F1)"
                    .dim()
                    .to_string(),
                "⏎ start · q quit".dim().to_string(),
            ];
            let paras_cells = paragraph_cells(top + 4, w, &paras);
            let mut cells = vec![
                Cell::new(1, top, rule.clone()),
                cell_centered(
                    top + 1,
                    "s i k w u  —  Hong Kong mahjong (144 tiles)"
                        .bold()
                        .to_string(),
                    w,
                ),
                Cell::new(1, top + 2, rule),
            ];
            cells.extend(paras_cells);
            self.draw(&cells);
            match self.wait_key() {
                Some(Key::Enter) | Some(Key::Char('y')) | Some(Key::Char('Y')) => return true,
                Some(Key::Q) | Some(Key::Esc) | None => return false,
                Some(_) => {}
            }
        }
    }

    /// The key reference (press any key to continue).
    fn draw_help(&self) {
        let w = self.term_w;
        let mut cells: Vec<Cell> = Vec::new();
        let mut r = 1usize;
        cells.push(Cell::new(2, r, "keys".bold().to_string()));
        r += 1;
        for plain in [
            "← / →      move the underbracket",
            "⏎ (enter)  play the selected move — or submit a typed command",
            "esc        clear the typed text (quit when the text is empty)",
            "h          this help",
            "q          leave the table",
        ] {
            for line in tiles::wrap_cells(plain, w.saturating_sub(6), 4) {
                cells.push(Cell::new(0, r, line));
                r += 1;
            }
        }
        r += 1;
        cells.push(Cell::new(
            2,
            r,
            "type a command directly (the engine stays the arbiter):"
                .bold()
                .to_string(),
        ));
        r += 1;
        for plain in [
            "d 5m / discard 5m · tsumo / t · win / w · pung",
            "chow 6d 7d 8d · kong c|a|o 4s · pass",
        ] {
            for line in tiles::wrap_cells(plain, w.saturating_sub(6), 4) {
                cells.push(Cell::new(0, r, line));
                r += 1;
            }
        }
        r += 1;
        for line in tiles::wrap_cells(
            "the underbracketed row is your seat's legal_commands (F1): on your turn it is your hand (the bold tile is the one you just drew, shown last) plus the in-turn kongs and tsumo; in a claims phase it is your claim options.",
            w.saturating_sub(4),
            2,
        ) {
            cells.push(Cell::new(0, r, line.dim().to_string()));
            r += 1;
        }
        r += 1;
        cells.push(Cell::new(2, r, "any key to continue".dim().to_string()));
        self.draw(&cells);
    }

    /// The closing frame (any key exits).
    fn closing(&mut self) {
        let w = self.term_w;
        let h = self.term_h;
        let mut body: Vec<String> = Vec::new();
        if self.quit_mid_hand {
            body.push(
                "you left the table mid-hand — the engine's state was authoritative"
                    .yellow()
                    .to_string(),
            );
        }
        if self.match_.game_over() {
            body.push("the one-East match is over (FR-M3)".to_string());
        }
        let s = &self.match_.scores;
        body.push(
            format!(
                "final scores: E {}  S {}  W {}  N {}",
                s[0].to_json(),
                s[1].to_json(),
                s[2].to_json(),
                s[3].to_json()
            )
            .bold()
            .to_string(),
        );
        body.push(format!("hands played: {}", self.match_.hands_played()));
        body.push("thanks for playing — press any key".dim().to_string());

        // A vertically centered block: rule, title, rule, paragraph.
        let paras_cells = paragraph_cells(0, w, &body);
        let block_h = paras_cells.last().map(|c| c.row + 1).unwrap_or(0);
        let top = h.saturating_sub(3 + block_h) / 2;
        let rule = self.rule_line().cyan().to_string();
        let mut cells = vec![
            Cell::new(1, top, rule.clone()),
            cell_centered(
                top + 1,
                "s i k w u  —  Hong Kong mahjong".bold().to_string(),
                w,
            ),
            Cell::new(1, top + 2, rule),
        ];
        // Shift the paragraph cells down by `top`.
        for c in paras_cells {
            cells.push(Cell::new(c.col, c.row + top + 4, c.text));
        }
        self.draw(&cells);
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
