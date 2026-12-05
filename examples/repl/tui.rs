//! Stage 2d of the REPL's TUI effort: the alternate-screen terminal
//! UI as a *card table* — a bordered rectangle in which the rivers
//! and melds are rendered as tiles: under the box scheme (the
//! default) the same 3×4-cell bordered tiles as in hand. The three
//! opponents sit relative to you (the opposite seat across the top,
//! the left-hand seat on the left, the right-hand seat on the
//! right), you across the bottom, and the middle holds the last
//! discard as a full tile labelled with its discarding seat, beside
//! the remaining wall as a square of tile marks that loses one tile
//! each time a draw shrinks the wall. The two side seats' rivers
//! grow vertically: columns of tiles, filled down and then toward
//! the middle. Every seat — including yours — shows its score, river,
//! and exposed melds, so the table reads like a physical mahjong
//! table.
//!
//! The table has two tiers, chosen per frame:
//! - the *card tier* — every river as full board tiles and every
//!   meld as tile groups; the richest board, served while it fits;
//! - the *compact tier* — the top and bottom rivers as one line of
//!   suit-colored compact codes, the side rivers as vertical walls
//!   of 2-row bordered chips (`╭4p╮`/`╰──╯`), the melds as compact
//!   text; served when the card tier outgrows the window. This keeps
//!   a full late game (rivers of ~20 tiles) on a 80×24 terminal.
//!
//! The layout is *positioned*, not streamed: line wrap is disabled,
//! and every element is drawn at an absolute (col, row) computed from
//! the current window size. The table's box always spans the *full
//! terminal height* (top border on row 0, bottom border on the last
//! row) so the frame never changes shape as the rivers grow; the
//! content is top-anchored inside it, the feed fills the spare middle
//! rows, and the action area sits inside the box directly above the
//! bottom border. A resize re-measures the window and the next
//! redraw re-lays out every element at its new position — nothing
//! can reflow and shift a neighbour. When the content cannot fit
//! above the action area, the frame shows the resize notice with the
//! size the table needs.
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────┐
//!  south · 0 pts     hand 1 · round East · dealer East   north · 0 pts
//!                        west · 0 pts                            │
//!                       ┌──┐ ┌──┐ ┌──┐                         │
//!                       │8s│ │ E│ │9m│                         │
//!                       └──┘ └──┘ └──┘                         │
//!  ┌──┐                 wall 67          west · discards        │
//!  │5m│              ▯▯▯▯▯▯▯▯▯           ┌──┐                   │
//!  └──┘              ▯▯▯▯▯▯▯▯▯           │8s│                   │
//!  ┌──┐              ▯▯▯▯▯▯▯▯▯           └──┘                   │
//!  │7d│              ▯▯▯▯▯▯▯▯▯                                    │
//!  └──┘                                                        │
//!                    you (east) · 0 pts                         │
//!  it's your turn — the deal (14 tiles) · discard one of your 14│
//!                 ┌──┐ ┌──┐ ┌──┐ ┌──┐ ┌──┐ ┌──┐ ... ┌──┐      │
//!                 │5m│ │7d│ │7d│ │9d│ │1s│ │6s│ ... │E │      │
//!                 └──┘ └──┘ └──┘ └──┘ └──┘ └──┘ ... └──┘      │
//!                     ^                                         │
//!   ←/→ choose · ⏎ play · type a command · h help · q quit     │
//! └──────────────────────────────────────────────────────────────┘
//! ```
//!
//! The underbracketed row is the interactive selector:
//! - on your turn it is your hand — the tiles in canonical order with
//!   the drawn tile emphasized, moved last, and *preselected* (you
//!   usually want to play what you just drew) — plus the in-turn
//!   kongs and `tsumo` when legal;
//! - in a claims phase it is your claim options (`[win]`, `[pung]`,
//!   `[chow …]`, `[pass]`, …).
//!
//! Under the `box` scheme (the default) the hand is a row of 3×4-cell
//! box-drawn tiles with compact codes elsewhere (`5m`, `E`, `Rd`);
//! the box drawing + ASCII widths are exact on every terminal, so the
//! caret always sits under the selected tile.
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
use crate::tiles::{self, Emphasis, Scheme};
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
// The selector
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

/// How the hand tiles render in the selector (and the claims-phase
/// hand): the 3-row box tile (only under the `box` scheme, when the
/// whole hand fits on one row) or a single-line glyph/label/code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TileMode {
    /// A 3×4-cell box-drawn tile.
    Big,
    /// A single line (glyph, label, or compact code).
    Mini,
}

/// One selectable entry: a legal command plus its presentation.
struct SelItem {
    cmd: Command,
    kind: ItemKind,
    /// The drawn tile, emphasized (client-side annotation).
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

    /// The tile as a one-line label under the scheme (the mini tile
    /// of the box scheme, the emoji glyph, the english label) — the
    /// drawn tile bold, the selection underlined.
    fn tile_label(kind: TileKind, scheme: Scheme, drawn: bool, selected: bool) -> String {
        let s = match scheme {
            Scheme::Box => tiles::code_styled(kind),
            other => tiles::tile(kind, other),
        };
        let s = if drawn { s.bold().to_string() } else { s };
        if selected {
            s.underlined().to_string()
        } else {
            s
        }
    }

    /// The kong entry's label under the scheme.
    fn kong_label(kind: KongKind, tile: TileKind, scheme: Scheme) -> String {
        let t: String = match scheme {
            Scheme::Box => tiles::code_styled(tile),
            Scheme::Emoji => tiles::tile(tile, scheme),
            Scheme::English => tiles::bare_label(tile).to_string(),
        };
        let prefix = match kind {
            KongKind::Concealed | KongKind::Open => "[kong ",
            KongKind::Added => "[+kong ",
        };
        format!("{prefix}{t}]").cyan().to_string()
    }

    /// The chow entry's label under the scheme.
    fn chow_label(run: &[TileKind; 3], scheme: Scheme) -> String {
        let t = |k: TileKind| -> String {
            match scheme {
                Scheme::Box => tiles::code_styled(k),
                Scheme::Emoji => tiles::tile(k, scheme),
                Scheme::English => tiles::bare_label(k).to_string(),
            }
        };
        format!("[chow {} {} {}]", t(run[0]), t(run[1]), t(run[2]))
            .yellow()
            .to_string()
    }

    /// The entry's rows for one frame: the box big tile is three
    /// rows, everything else one (the selection underlined, the drawn
    /// tile bold).
    fn rows(&self, scheme: Scheme, mode: TileMode, selected: bool) -> Vec<String> {
        match &self.kind {
            ItemKind::Tile(tile) => match (scheme, mode) {
                (Scheme::Box, TileMode::Big) => {
                    let emphasis = if selected {
                        Emphasis::Selected
                    } else if self.drawn {
                        Emphasis::Drawn
                    } else {
                        Emphasis::Plain
                    };
                    tiles::box_tile(*tile, emphasis)
                }
                _ => vec![Self::tile_label(*tile, scheme, self.drawn, selected)],
            },
            ItemKind::Kong(kind, tile) => {
                let s = Self::kong_label(*kind, *tile, scheme);
                vec![if selected {
                    s.underlined().to_string()
                } else {
                    s
                }]
            }
            ItemKind::Tsumo => {
                let s = "[tsumo]".green().bold().to_string();
                vec![if selected {
                    s.underlined().to_string()
                } else {
                    s
                }]
            }
            ItemKind::Win => {
                let s = "[win]".red().bold().to_string();
                vec![if selected {
                    s.underlined().to_string()
                } else {
                    s
                }]
            }
            ItemKind::Pung => {
                let s = "[pung]".yellow().to_string();
                vec![if selected {
                    s.underlined().to_string()
                } else {
                    s
                }]
            }
            ItemKind::Chow(run) => {
                let s = Self::chow_label(run, scheme);
                vec![if selected {
                    s.underlined().to_string()
                } else {
                    s
                }]
            }
            ItemKind::Pass => {
                let s = "[pass]".grey().to_string();
                vec![if selected {
                    s.underlined().to_string()
                } else {
                    s
                }]
            }
        }
    }

    /// The display width in cells — measured from the entry's own
    /// first row (styled text counts its plain cells), so it can
    /// never drift out of sync with the rendering.
    fn width(&self, scheme: Scheme, mode: TileMode) -> usize {
        tiles::cells(&self.rows(scheme, mode, false)[0])
    }
}

/// The interactive strip: the legal commands as a selectable block,
/// wrapped to fit, with the caret on its own row directly beneath
/// the row holding the selection.
struct Selector {
    items: Vec<SelItem>,
    selected: usize,
    scheme: Scheme,
    mode: TileMode,
}

impl Selector {
    fn new(commands: Vec<Command>, scheme: Scheme, mode: TileMode) -> Selector {
        Selector {
            items: commands.into_iter().map(SelItem::from_cmd).collect(),
            selected: 0,
            scheme,
            mode,
        }
    }

    /// Move the selection one entry left — *ring-wise*: left of the
    /// first entry is the last one.
    fn move_left(&mut self) {
        if self.items.is_empty() {
            return;
        }
        self.selected = if self.selected == 0 {
            self.items.len() - 1
        } else {
            self.selected - 1
        };
    }

    /// Move the selection one entry right — *ring-wise*: right of
    /// the last entry is the first one.
    fn move_right(&mut self) {
        if self.items.is_empty() {
            return;
        }
        self.selected = (self.selected + 1) % self.items.len();
    }

    /// The entries' commands (for the free-form parser's validation
    /// against the legal set).
    fn commands(&self) -> Vec<Command> {
        self.items.iter().map(|item| item.cmd).collect()
    }

    /// The entries laid out at `wrap` cells per row (greedy), plus
    /// the caret's position: `(row, col)` — the row index at which
    /// the caret's own row is inserted (directly beneath the row
    /// holding the selection), and the caret's starting column
    /// relative to the block's first column. Short entries are
    /// vertically centered within a row of taller ones (a 1-row kong
    /// label sits mid-way through a 3-row tile row).
    fn layout(&self, wrap: usize) -> (Vec<String>, Option<(usize, usize)>) {
        let wrap = wrap.max(1);
        // Greedy wrap: an item starts a new row if it would not fit.
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut cur = 0usize;
        for i in 0..self.items.len() {
            let w = self.items[i].width(self.scheme, self.mode);
            if cur > 0 && cur + 1 + w > wrap {
                rows.push(Vec::new());
                cur = 0;
            }
            cur = if cur == 0 { w.min(wrap) } else { cur + 1 + w };
            rows.last_mut().expect("at least one row").push(i);
        }
        let mut block: Vec<String> = Vec::new();
        let mut caret = None;
        for line in &rows {
            let rh = line
                .iter()
                .map(|&i| self.items[i].rows(self.scheme, self.mode, false).len())
                .max()
                .unwrap_or(0);
            for r in 0..rh {
                let mut s = String::new();
                for (j, &i) in line.iter().enumerate() {
                    if j > 0 {
                        s.push(' ');
                    }
                    let item_rows = self.items[i].rows(self.scheme, self.mode, i == self.selected);
                    let off = (rh - item_rows.len()) / 2;
                    if r >= off && r < off + item_rows.len() {
                        s.push_str(&item_rows[r - off]);
                    } else {
                        s.push_str(&" ".repeat(self.items[i].width(self.scheme, self.mode)));
                    }
                }
                block.push(s);
            }
            if let Some(pos) = line.iter().position(|&i| i == self.selected) {
                let mut col = 0usize;
                for &j in line.iter().take(pos) {
                    col += self.items[j].width(self.scheme, self.mode) + 1;
                }
                // The caret's own row is inserted directly beneath
                // this row's block (the rows below shift down).
                caret = Some((block.len() - 1, col));
            }
        }
        (block, caret)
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
            // Ring-wise, like the hand selector.
            Key::Left => {
                selected = if selected == 0 {
                    items.len() - 1
                } else {
                    selected - 1
                };
            }
            Key::Right => selected = (selected + 1) % items.len(),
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
#[derive(Clone)]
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

fn cell_centered(row: usize, text: String, w: usize) -> Cell {
    Cell::new(w.saturating_sub(tiles::cells(&text)) / 2, row, text)
}

/// A cell right-aligned to `w - 2` (the margin on the right is two
/// cells, mirroring the left margin of the table).
fn cell_right(row: usize, text: &str, w: usize) -> Cell {
    Cell::new(
        w.saturating_sub(2 + tiles::cells(text)),
        row,
        text.to_string(),
    )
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

    /// The resize notice with the card table's required size: the
    /// table reports how big the window must be to hold the rivers,
    /// melds, and the wall square as tiles.
    fn draw_notice_req(&self, rw: usize, rh: usize) {
        let w = self.term_w;
        let h = self.term_h;
        let top = h.saturating_sub(6) / 2;
        self.draw(&[
            cell_centered(
                top,
                "the terminal is too small for the card table"
                    .bold()
                    .to_string(),
                w,
            ),
            cell_centered(
                top + 2,
                format!(
                    "you have {} × {} — the table needs about {} × {}",
                    w, h, rw, rh
                ),
                w,
            ),
            cell_centered(
                top + 3,
                "make the window bigger — the frame returns when it fits"
                    .dim()
                    .to_string(),
                w,
            ),
        ]);
    }

    // -----------------------------------------------------------------
    // The table
    // -----------------------------------------------------------------

    /// A seat's table label: name, score, and its exposed flowers
    /// (`north · 0 pts · Sp Au`). The direction word is blue (like
    /// the dots suit); for the human's row "you" stays bold white.
    fn seat_label(&self, obs: &sikwu::observation::Observation, seat: Seat, you: bool) -> String {
        let dir = format!("{:?}", seat).to_lowercase().blue().to_string();
        let name = if you {
            format!("{} ({})", "you".bold(), dir)
        } else {
            dir
        };
        let pts = format!("{}", obs.scores[seat.index()].to_json()).bold();
        let mut label = format!("{} · {pts} pts", name);
        if !obs.flowers[seat.index()].is_empty() {
            label.push_str(" · ");
            label.push_str(
                &obs.flowers[seat.index()]
                    .iter()
                    .map(tiles::flower_styled)
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        label
    }

    /// The side seat's melds as board tiles when the widest meld
    /// group fits the strip width, otherwise the compact bracketed
    /// text wrapped to the strip width (the tiles would spill into
    /// the middle, where the opposite seat and your seat live).
    fn meld_rows(&self, melds: &[MeldView], scheme: Scheme, wrap: usize) -> Vec<String> {
        if melds.is_empty() {
            return Vec::new();
        }
        let widest = melds
            .iter()
            .map(|m| tiles::meld_group(m, scheme).2)
            .max()
            .unwrap_or(0);
        if widest <= wrap {
            tiles::meld_tile_rows(melds, scheme, wrap)
        } else {
            let text = melds
                .iter()
                .map(|m| tiles::meld_str(m, scheme))
                .collect::<Vec<_>>()
                .join("  ");
            tiles::wrap_cells(&text, wrap, 0)
        }
    }

    /// A river as compact code line(s) — the compact tier's top and
    /// bottom rivers: the space-joined suit-colored codes wrapped to
    /// `wrap` cells, one display row per line.
    /// A seat's exposed melds as compact text line(s) — the compact
    /// tier's melds: the bracketed meld strings joined with two
    /// spaces and wrapped to `wrap` cells.
    fn meld_text_rows(&self, melds: &[MeldView], scheme: Scheme, wrap: usize) -> Vec<String> {
        if melds.is_empty() {
            return Vec::new();
        }
        let text = melds
            .iter()
            .map(|m| tiles::meld_str(m, scheme))
            .collect::<Vec<_>>()
            .join("  ");
        tiles::wrap_cells(&text, wrap.max(4), 0)
    }

    fn river_code_rows(&self, ids: &[sikwu::tile::TileId], wrap: usize) -> Vec<String> {
        if ids.is_empty() {
            return Vec::new();
        }
        let text = ids
            .iter()
            .map(|id| tiles::code_styled(id.kind()))
            .collect::<Vec<_>>()
            .join(" ");
        tiles::wrap_cells(&text, wrap.max(4), 0)
    }

    /// The table's middle: the last discard as a full board tile,
    /// labelled with its discarding seat, beside the remaining wall
    /// as a square of tile marks that loses one tile per draw. The
    /// label row carries the wall count (centered over the square)
    /// and the discard label (centered over the tile); the tile sits
    /// centered under its label. The rows are plain styled strings —
    /// the caller centers each on the window.
    fn zone_rows(
        &self,
        last: Option<(Seat, TileKind)>,
        wall_n: usize,
        square: Vec<String>,
        scheme: Scheme,
    ) -> Vec<String> {
        if square.is_empty() && last.is_none() {
            return Vec::new();
        }
        let tile = last.map(|(_, kind)| tiles::board_tile(Some(kind), scheme));
        let label_right = match last {
            Some((seat, _)) => {
                let dir = format!("{:?}", seat).to_lowercase().blue().to_string();
                format!("{dir} {}", "· discards".dim())
            }
            None => String::new(),
        };
        let width_left = square.first().map(|s| tiles::cells(s)).unwrap_or(0);
        let tile_w = tile.as_ref().map(|t| tiles::cells(&t[0])).unwrap_or(0);
        let right_w = tiles::cells(&label_right).max(tile_w);
        let gap = usize::from(tile.is_some()) * 2;
        let height = 1 + square.len().max(tile.as_ref().map_or(0, |t| t.len()));
        let mut out = vec![String::new(); height];
        if width_left > 0 {
            // The label can be wider than a small square: it simply
            // spills out symmetrically (saturating, no underflow).
            let label = format!("wall {wall_n}").dim().to_string();
            let pad = width_left.saturating_sub(tiles::cells(&label)) / 2;
            out[0].push_str(&" ".repeat(pad));
            out[0].push_str(&label);
        }
        if gap > 0 {
            out[0].push_str(&" ".repeat(gap));
        }
        if !label_right.is_empty() {
            let pad = (right_w - tiles::cells(&label_right)) / 2;
            out[0].push_str(&" ".repeat(pad));
            out[0].push_str(&label_right);
        }
        // The body rows: the square on the left, the tile on the
        // right (centered under its label).
        for (i, row) in square.iter().enumerate() {
            let pad = width_left.saturating_sub(tiles::cells(row)) / 2;
            out[i + 1].push_str(&" ".repeat(pad));
            out[i + 1].push_str(&row.as_str().dim().to_string());
            if gap > 0 {
                out[i + 1].push_str(&" ".repeat(gap));
            }
            if let Some(t) = &tile {
                if i < t.len() {
                    let pad = (right_w - tiles::cells(&t[i])) / 2;
                    out[i + 1].push_str(&" ".repeat(pad));
                    out[i + 1].push_str(&t[i]);
                }
            }
        }
        // An empty wall leaves the tile rows under the label alone.
        if square.is_empty() {
            if let Some(t) = &tile {
                for (i, row) in t.iter().enumerate() {
                    let pad = (right_w - tiles::cells(row)) / 2;
                    out[i + 1].push_str(&" ".repeat(pad));
                    out[i + 1].push_str(row);
                }
            }
        }
        out
    }

    /// The card table: a bordered rectangle in which every river and
    /// meld is rendered as board tiles — the same tiles as in hand.
    /// The three opponents sit relative to the viewer (opposite
    /// across the top, the left-hand and right-hand seats in the
    /// side strips, the viewer across the bottom). The side seats'
    /// rivers are vertical walls of tiles: columns of tiles, filled
    /// down and then toward the middle. The middle holds the last
    /// discard as a full tile labelled with its discarding seat and
    /// the remaining wall as a square of tile marks that loses one
    /// tile per draw; the recent feed fills the spare middle rows.
    ///
    /// Returns the table's cells (absolute rows `0..th-1`, the
    /// bottom border on row `th-1`) and the total height, or the
    /// required window size when the table cannot fit.
    /// The card table for the current window (see
    /// [`card_table_at`](Repl::card_table_at)).
    fn card_table(
        &self,
        engine: &Engine,
        action_h: usize,
    ) -> Result<(Vec<Cell>, usize), (usize, usize)> {
        // Tier one: every river and meld as full board tiles — the
        // richest board, needing the taller windows.
        let t1 = self.card_table_pass(engine, action_h, self.term_w, self.term_h, true);
        if let Ok(t) = t1 {
            return Ok(t);
        }
        // Tier two: the top and bottom rivers as compact code lines
        // (one display row each); the side rivers, melds, zone and
        // hand stay tiles. Serves the shorter windows.
        let t2 = self.card_table_pass(engine, action_h, self.term_w, self.term_h, false);
        if let Ok(t) = t2 {
            return Ok(t);
        }
        // Neither fits: report the smaller requirement — the compact
        // tier needs the less height, and that is the more useful
        // number to show.
        match (t1, t2) {
            (Err((w1, h1)), Err((w2, h2))) => Err(if h1 <= h2 { (w1, h1) } else { (w2, h2) }),
            _ => unreachable!("both passes returned Err above"),
        }
    }

    fn card_table_pass(
        &self,
        engine: &Engine,
        action_h: usize,
        w: usize,
        h: usize,
        card_rivers: bool,
    ) -> Result<(Vec<Cell>, usize), (usize, usize)> {
        let obs = engine.observe(self.viewer());
        let scheme = self.glyphs;
        let rows_per = tiles::board_tile_rows(scheme);
        // One tile plus the joining space, in display cells — the
        // English labels are long, so the stride is conservative
        // (the fit check must never underestimate the row count).
        let wall_stride = if card_rivers {
            match scheme {
                Scheme::Box => 5,
                Scheme::Emoji => 3,
                Scheme::English => 16,
            }
        } else {
            // The compact tier's side walls are bordered chips:
            // 4 cells plus the joining gap, in every scheme.
            5
        };
        // Display rows per tile in the side wall: full board tiles in
        // the card tier, 2-row chips in the compact tier.
        let side_rows_per = if card_rivers { rows_per } else { 2 };
        let melds_of = |s: Seat| -> Vec<MeldView> {
            obs.melds.iter().filter(|m| m.by == s).cloned().collect()
        };

        // The table is relative to the viewer: the viewer is always
        // at the bottom, so the three other seats are the opponents —
        // opposite across the top, left-hand on the left, right-hand
        // on the right (turns proceed counter-clockwise, so the
        // right-hand seat plays just before the viewer).
        let you = self.viewer();
        let opposite = Seat::from_index((you.index() + 2) % 4).expect("a seat index is in 0..4");
        let left = Seat::from_index((you.index() + 1) % 4).expect("a seat index is in 0..4");
        let right = Seat::from_index((you.index() + 3) % 4).expect("a seat index is in 0..4");

        let n_l = obs.rivers[left.index()].len();
        let n_r = obs.rivers[right.index()].len();
        let wall_n = obs.wall.live_remaining;
        // The last discard: the live claims-phase discard when one is
        // open, else the client-tracked ordinary last discard.
        let last = obs
            .current_discard
            .map(|(s, id)| (s, id.kind()))
            .or(self.last_discard);

        let hi = h.saturating_sub(2 + action_h);
        // The side strips' width is a fixed point: the wall's column
        // count depends on the rows left for it, which depend on the
        // side labels and melds, which depend on the strip width —
        // and the labels want at most two rows.
        let label_of = |s: Seat| self.seat_label(&obs, s, false);
        let mut strip_cols = 1usize;
        let mut per_col = 1usize;
        for _ in 0..16 {
            let strip_w = strip_cols * wall_stride - 1;
            let cw = w.saturating_sub(4 + 2 * strip_w);
            if cw < 21 {
                // Too narrow for this many columns: the final check
                // below reports the smallest height that fits.
                break;
            }
            let label_rows = tiles::wrap_cells(&label_of(left), strip_w, 0)
                .len()
                .max(tiles::wrap_cells(&label_of(right), strip_w, 0).len());
            if label_rows > 2 {
                // Too narrow for a two-row label: widen the strip.
                strip_cols += 1;
                continue;
            }
            let m_side = if card_rivers {
                self.meld_rows(&melds_of(left), scheme, strip_w)
                    .len()
                    .max(self.meld_rows(&melds_of(right), scheme, strip_w).len())
            } else {
                self.meld_text_rows(&melds_of(left), scheme, strip_w)
                    .len()
                    .max(self.meld_text_rows(&melds_of(right), scheme, strip_w).len())
            };
            let avail = hi.saturating_sub(label_rows + m_side);
            per_col = (avail / side_rows_per).max(1);
            let cols_needed = n_l.max(n_r).div_ceil(per_col).max(1);
            if cols_needed <= strip_cols {
                break;
            }
            strip_cols = cols_needed;
        }
        // The final geometry (the loop's last iteration), checked for
        // real: the rendered rows can only be fewer than estimated.
        let strip_w = strip_cols * wall_stride - 1;
        let cw = w.saturating_sub(4 + 2 * strip_w);
        if cw < 21 {
            // The side walls need more columns than this width can
            // afford: report the smallest *height* that fits the
            // table at this width (a taller window buys the side
            // walls more rows per column, so fewer columns).
            let mut needed = None;
            for hc in (h + 1)..=96 {
                if self
                    .card_table_pass(engine, action_h, w, hc, card_rivers)
                    .is_ok()
                {
                    needed = Some(hc);
                    break;
                }
            }
            return Err(match needed {
                Some(hc) => (w, hc),
                None => (21 + 4 + 2 * strip_w, h),
            });
        }
        if n_l.max(n_r).div_ceil(per_col) > strip_cols {
            return Err((w, h + 1));
        }
        // The top and bottom seats: their rivers (full board tiles in
        // the card tier, compact code lines in the compact tier) and
        // their melds (tile groups while they fit, compact text
        // otherwise).
        let (opp_river, you_river): (Vec<String>, Vec<String>) = if card_rivers {
            (
                tiles::river_tile_rows(&obs.rivers[opposite.index()], scheme, cw),
                tiles::river_tile_rows(&obs.rivers[you.index()], scheme, cw),
            )
        } else {
            (
                self.river_code_rows(&obs.rivers[opposite.index()], cw),
                self.river_code_rows(&obs.rivers[you.index()], cw),
            )
        };
        let (m_op, m_you) = if card_rivers {
            (
                self.meld_rows(&melds_of(opposite), scheme, cw),
                self.meld_rows(&melds_of(you), scheme, cw),
            )
        } else {
            (
                self.meld_text_rows(&melds_of(opposite), scheme, cw),
                self.meld_text_rows(&melds_of(you), scheme, cw),
            )
        };
        let (m_l, m_r) = if card_rivers {
            (
                self.meld_rows(&melds_of(left), scheme, strip_w),
                self.meld_rows(&melds_of(right), scheme, strip_w),
            )
        } else {
            (
                self.meld_text_rows(&melds_of(left), scheme, strip_w),
                self.meld_text_rows(&melds_of(right), scheme, strip_w),
            )
        };
        let label_l = tiles::wrap_cells(&label_of(left), strip_w, 0);
        let label_r = tiles::wrap_cells(&label_of(right), strip_w, 0);
        let label_rows = label_l.len().max(label_r.len());
        // The wall square is capped by the center's budget: it stays
        // a square while there is room, then flattens to a squarish
        // rectangle (still exactly `n` marks, still losing one per
        // draw) as the rivers and melds grow.
        // The center's budget, without the zone: the opposite label,
        // your label, and the rivers and melds (the header lives in
        // the top border; the content may touch the bottom border).
        let base = 1 + opp_river.len() + m_op.len() + 1 + you_river.len() + m_you.len();
        let max_square = if wall_n > 0 {
            hi.saturating_sub(base + 1)
        } else {
            0
        };
        let wall_rows = tiles::wall_grid(wall_n, max_square);
        let zone_h = if wall_rows.is_empty() && last.is_none() {
            0
        } else {
            1 + wall_rows.len().max(rows_per)
        };
        let wall_h = {
            let wall_tiles = n_l.max(n_r);
            if wall_tiles == 0 {
                0
            } else {
                let cols = wall_tiles.div_ceil(per_col);
                (if cols <= 1 { wall_tiles } else { per_col }) * side_rows_per
            }
        };
        let side_h = label_rows + wall_h + m_l.len().max(m_r.len());
        let center_h =
            1 + opp_river.len() + m_op.len() + zone_h + 1 + you_river.len() + m_you.len();
        let interior_h = center_h.max(side_h);
        if interior_h > hi {
            return Err((w, interior_h + 2 + action_h));
        }

        let mut cells = Vec::new();
        // The top border carries the hand header (one saved row).
        let header = format!(
            "hand {} · round {:?} · dealer {:?}",
            self.hand_no, obs.round_wind, obs.dealer
        )
        .bold()
        .to_string();
        let border_w = w.saturating_sub(2);
        let hw = tiles::cells(&header);
        let left_pad = border_w.saturating_sub(hw) / 2;
        cells.push(Cell::new(
            0,
            0,
            format!(
                "┌{}{}{}",
                "─".repeat(left_pad),
                header,
                "─".repeat(border_w.saturating_sub(left_pad + hw))
            ),
        ));
        let mut r = 1usize;
        // The opposite seat (centered): label, river, melds.
        cells.push(cell_centered(r, self.seat_label(&obs, opposite, false), w));
        r += 1;
        for row in &opp_river {
            cells.push(cell_centered(r, row.clone(), w));
            r += 1;
        }
        for row in &m_op {
            cells.push(cell_centered(r, row.clone(), w));
            r += 1;
        }
        // The middle: the last discard + the (capped) wall square.
        for row in self.zone_rows(last, wall_n, wall_rows, scheme) {
            cells.push(cell_centered(r, row, w));
            r += 1;
        }
        // Your seat (centered): the feed fills the spare rows between
        // the middle and your label (the most recent lines, lowest).
        let you_h = 1 + you_river.len() + m_you.len();
        let spare = interior_h.saturating_sub((r - 1) + you_h);
        let feed_n = spare.min(3);
        let start = self.feed.len().saturating_sub(feed_n);
        for line in &self.feed[start..] {
            let first = tiles::wrap_cells(line, w.saturating_sub(8), 0)
                .into_iter()
                .next()
                .unwrap_or_default();
            cells.push(cell_centered(r, first.dim().to_string(), w));
            r += 1;
        }
        let mut you_label = self.seat_label(&obs, you, true);
        if obs.dealer == you {
            you_label.push_str(" · dealer");
        }
        cells.push(cell_centered(r, you_label, w));
        r += 1;
        for row in &you_river {
            cells.push(cell_centered(r, row.clone(), w));
            r += 1;
        }
        for row in &m_you {
            cells.push(cell_centered(r, row.clone(), w));
            r += 1;
        }
        // The side strips: labels at the top, the vertical tile
        // wall, the melds below — alongside the center content.
        for (i, line) in label_l.iter().enumerate() {
            cells.push(Cell::new(2, 1 + i, line.clone()));
        }
        let (l_wall, _) = if card_rivers {
            tiles::river_tile_wall(&obs.rivers[left.index()], scheme, per_col)
        } else {
            tiles::river_chip_wall(&obs.rivers[left.index()], per_col)
        };
        for (i, row) in l_wall.iter().enumerate() {
            cells.push(Cell::new(2, 1 + label_l.len() + i, row.clone()));
        }
        for (i, row) in m_l.iter().enumerate() {
            cells.push(Cell::new(
                2,
                1 + label_l.len() + l_wall.len() + i,
                row.clone(),
            ));
        }
        for (i, line) in label_r.iter().enumerate() {
            cells.push(cell_right(1 + i, line, w));
        }
        let (r_wall, _) = if card_rivers {
            tiles::river_tile_wall(&obs.rivers[right.index()], scheme, per_col)
        } else {
            tiles::river_chip_wall(&obs.rivers[right.index()], per_col)
        };
        for (i, row) in r_wall.iter().enumerate() {
            cells.push(cell_right(1 + label_r.len() + i, row, w));
        }
        for (i, row) in m_r.iter().enumerate() {
            cells.push(cell_right(1 + label_r.len() + r_wall.len() + i, row, w));
        }
        // The table's box always spans the full terminal height: the
        // vertical borders run through every row below the header
        // (the action area sits inside them, placed by the frame
        // renderers), and the bottom border is the last row. The
        // content is top-anchored; the spare rows between it and the
        // action area are the frame's to fill.
        for row in 1..=h.saturating_sub(2) {
            cells.push(Cell::new(0, row, "│"));
            cells.push(Cell::new(w - 1, row, "│"));
        }
        cells.push(Cell::new(
            0,
            h - 1,
            format!("└{}┘", "─".repeat(w.saturating_sub(2))),
        ));
        Ok((cells, h))
    }

    /// The human's prompt frame: the card table (the three
    /// opponents relative to you — opposite across the top, the side
    /// seats' rivers as vertical tile walls — your seat across the
    /// bottom; the last discard and the shrinking wall square in the
    /// middle), its box spanning the full terminal height, and the
    /// action area drawn inside the box above the bottom border: a
    /// flashed error, the note, the hand (claims phase only — on
    /// your turn the selector *is* the hand), the selector, and the
    /// key help.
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

        // Measure the action area (below the table) before placing it.
        let wrap = w.saturating_sub(4);
        let (sel_rows, caret) = sel.layout(wrap);
        let note_wrap = tiles::wrap_cells(note, wrap, 0);
        let note_rows = note_wrap.len().min(2);
        let (hand_rows, hand_big) = if hand_is_selector {
            (Vec::new(), false)
        } else {
            self.hand_rows(engine, wrap)
        };
        let action_h = usize::from(error.is_some())
            + note_rows
            + hand_rows.len()
            + sel_rows.len()
            + usize::from(caret.is_some())
            + 1; // the status row
        let (mut cells, _) = match self.card_table(engine, action_h) {
            Ok(t) => t,
            Err((rw, rh)) => {
                self.draw_notice_req(rw, rh);
                return;
            }
        };
        if w < MIN_W {
            self.draw_notice();
            return;
        }
        // The table's box spans the full terminal height; the action
        // area is drawn inside it, directly above the bottom border.
        let action_top = h.saturating_sub(1 + action_h);
        let mut r = action_top;
        if let Some(err) = error {
            cells.push(Cell::new(2, r, err.as_str().red().to_string()));
            r += 1;
        }
        for nline in note_wrap.iter().take(note_rows) {
            cells.push(Cell::new(2, r, nline.clone()));
            r += 1;
        }
        if hand_big {
            // A 3-row block of box tiles, centered.
            for hrow in &hand_rows {
                cells.push(cell_centered(r, hrow.clone(), w));
                r += 1;
            }
        } else if !hand_rows.is_empty() {
            for hrow in &hand_rows {
                cells.push(Cell::new(2, r, hrow.clone().dim().to_string()));
                r += 1;
            }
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
            let cw = sel.items[sel.selected].width(self.glyphs, sel.mode);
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
        cells.push(Cell::new(1, h - 2, status));
        self.draw(&cells);
    }

    /// The hand rows for the claims-phase view: under the box scheme
    /// (when the hand fits on one row) a 3-row block of box tiles
    /// (the drawn tile emphasized); otherwise the compact
    /// "your hand (n): …" lines.
    fn hand_rows(&self, engine: &Engine, wrap: usize) -> (Vec<String>, bool) {
        let obs = engine.observe(self.viewer());
        let n = obs.hand.len();
        let big =
            self.glyphs == Scheme::Box && n * tiles::BOX_TILE_W + (n.saturating_sub(1)) <= wrap;
        if big {
            let drawn = self.drawn_tile(engine);
            let mut rows: Vec<String> = vec![String::new(); 3];
            for (i, id) in obs.hand.iter().enumerate() {
                let emphasis = if Some(id.kind()) == drawn {
                    Emphasis::Drawn
                } else {
                    Emphasis::Plain
                };
                let t = tiles::box_tile(id.kind(), emphasis);
                for r in 0..3 {
                    if i > 0 {
                        rows[r].push(' ');
                    }
                    rows[r].push_str(&t[r]);
                }
            }
            (rows, true)
        } else {
            let prefix = format!("your hand ({}): ", n);
            let avail = wrap.saturating_sub(tiles::cells(&prefix));
            let mut rows = tiles::tile_lines(&obs.hand, self.glyphs, avail);
            rows.truncate(2);
            let rows = rows
                .into_iter()
                .enumerate()
                .map(|(i, row)| {
                    if i == 0 {
                        format!("{prefix}{row}")
                    } else {
                        format!("{}{row}", " ".repeat(prefix.len()))
                    }
                })
                .collect();
            (rows, false)
        }
    }

    /// The terminal frame: the card table (your seat across the
    /// bottom, the last discard and the wall square in the middle)
    /// and the bottom-anchored reveal + next-hand prompt.
    fn draw_terminal_frame(&self, engine: &Engine, outcome: &Outcome) {
        let w = self.term_w;
        let h = self.term_h;
        let reveal = self.terminal_lines(engine, outcome);
        let action_h = reveal.len() + 1; // the status row
        let (mut cells, _) = match self.card_table(engine, action_h) {
            Ok(t) => t,
            Err((rw, rh)) => {
                self.draw_notice_req(rw, rh);
                return;
            }
        };
        if w < MIN_W {
            self.draw_notice();
            return;
        }
        // The table's box spans the full terminal height; the reveal
        // is drawn inside it, directly above the bottom border.
        let reveal_top = h.saturating_sub(1 + action_h);
        for (i, row) in reveal.iter().enumerate() {
            cells.push(Cell::new(1, reveal_top + i, row.clone()));
        }
        cells.push(Cell::new(
            1,
            h - 2,
            "⏎ next hand · q end the match".dim().to_string(),
        ));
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
                            .map(|m| tiles::meld_str(m, self.glyphs))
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
                                melds.join("  ")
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
            note.push_str(match self.glyphs {
                Scheme::Box => " · cyan border = the tile you just drew",
                _ => " · bold = the tile you just drew",
            });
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
    /// the in-turn kongs and `tsumo` when legal. The hand renders as
    /// 3-row box tiles when the box scheme is active and the whole
    /// hand fits on one row; otherwise as a single line.
    ///
    /// The selection starts on the freshly drawn tile — the one you
    /// usually want to play — or on the first tile when nothing was
    /// drawn this turn (the deal, a discard-only claim turn).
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
        let wrap = self.term_w.saturating_sub(4);
        let big = self.glyphs == Scheme::Box
            && discards.len() * tiles::BOX_TILE_W + discards.len().saturating_sub(1) <= wrap;
        let mut sel = Selector::new(
            discards,
            self.glyphs,
            if big { TileMode::Big } else { TileMode::Mini },
        );
        for item in &mut sel.items {
            if let ItemKind::Tile(tile) = item.kind {
                item.drawn = Some(tile) == drawn;
            }
        }
        sel.items.extend(extras.into_iter().map(SelItem::from_cmd));
        // Start the selection on the freshly drawn tile: it was moved
        // to the end of the discards above, and the extras are never
        // discards — so the last discard of that kind is the drawn
        // one. (No drawn tile, e.g. the deal or a discard-only claim
        // turn: the first tile stands.)
        if let Some(drawn) = drawn {
            if let Some(pos) = sel
                .items
                .iter()
                .rposition(|item| matches!(&item.kind, ItemKind::Tile(tile) if *tile == drawn))
            {
                sel.selected = pos;
            }
        }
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
                            let mut sel = Selector::new(commands, self.glyphs, TileMode::Mini);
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
            // A fresh hand: the previous drawn-tile baseline and the
            // previous hand's last discard are gone.
            self.prev_hand.clear();
            self.last_drawn = None;
            self.last_discard = None;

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
            Scheme::Box => {
                "tile glyphs: box (compact codes 5m, E, Rd — restart with --tiles emoji or --tiles english)"
            }
            Scheme::Emoji => {
                "tile glyphs: emoji (if they print as boxes, restart with --tiles box)"
            }
            Scheme::English => "tile glyphs: english labels",
        };
        loop {
            let w = self.term_w;
            let h = self.term_h;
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
                scheme_note.to_string(),
                "the engine is authoritative: every move is offered from legal_commands and checked by apply (F1)"
                    .dim()
                    .to_string(),
                "⏎ start · q quit".dim().to_string(),
            ];
            // The block height depends on how the paragraphs wrap at
            // this width, so measure the real cells before centering.
            let paras_cells = paragraph_cells(0, w, &paras);
            let block_h = 3 + 1 + paras_cells.last().map(|c| c.row + 1).unwrap_or(0);
            if w < MIN_W || block_h > h {
                self.draw_notice();
                match self.wait_key() {
                    Some(Key::Q) | Some(Key::Esc) | None => return false,
                    Some(_) => {}
                }
                continue;
            }
            let top = (h - block_h) / 2;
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
            // Shift the paragraph cells down to the block.
            for c in paras_cells {
                cells.push(Cell::new(c.col, c.row + top + 4, c.text));
            }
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
            "the underbracketed row is your seat's legal_commands (F1): on your turn it is your hand (the cyan-bordered tile is the one you just drew, shown last and preselected) plus the in-turn kongs and tsumo; in a claims phase it is your claim options. ←/→ wrap around.",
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
        let block_h = 4 + paras_cells.last().map(|c| c.row + 1).unwrap_or(0);
        if w < MIN_W || block_h > h {
            self.draw_notice();
            let _ = self.wait_key();
            return;
        }
        let top = (h - block_h) / 2;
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
