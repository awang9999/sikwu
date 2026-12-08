//! Stage 2d of the REPL's TUI effort: the alternate-screen terminal
//! UI as a *card table* — a bordered rectangle in which the rivers
//! and melds are rendered as tiles: under the box scheme (the
//! default) the same 3×4-cell bordered tiles as in hand. The three
//! opponents sit relative to you (the opposite seat across the top,
//! the left-hand seat on the left, the right-hand seat on the
//! right), you across the bottom, and the middle holds the remaining
//! wall as a single blank tile (the tile back) with the wall's count
//! beside it, and beneath it the last discard — a full tile labelled
//! with its discarding seat in the roomiest zones, one labelled line
//! in the compact language (`north · discards 5s`) in the tighter
//! ones. Each river's newest tile also wears a bold white border
//! (the claim's red while it is under claim), so every seat's last
//! discard stays visible in its own river — including when the
//! middle zone's block degrades away on a tight window. In the side
//! strips the seats' exposed melds sit right below their labels,
//! top-anchored at row 4: in the card tier each meld is a row band
//! of bordered board tiles (the meld's word over its tiles — the
//! strip widens as needed so the group's tiles sit on one row — up
//! to the game's four-meld limit), in the compact tier the compact
//! text. Below the meld band, with one row of space, the rivers
//! grow vertically: columns of tiles, filled down and then toward
//! the middle. Every seat — including yours — shows its score,
//! river, and exposed melds, so the table reads like a physical
//! mahjong table.
//!
//! The table has two tiers, chosen per frame:
//! - the *card tier* — every river as full board tiles and every
//!   meld as tile groups (the side seats' as one group per row band
//!   down their strip); the richest board, served while it fits;
//! - the *compact tier* — the top and bottom rivers as one line of
//!   suit-colored compact codes, the side rivers as vertical walls
//!   of 2-row bordered chips (`╭4p╮`/`╰──╯`), the melds as compact
//!   text; served when the card tier outgrows the window. This keeps
//!   a full late game (rivers of ~20 tiles) on a 80×24 terminal.
//!
//! The tier is *sticky*: the pass that rendered the previous board
//! frame leads the order, so a window whose card tier fits only the
//! deal (80×24) does not flip tiers mid-hand or at the next deal —
//! the board's visual style is stable for the whole match. A window
//! resize clears the stickiness, so a new size gets a fresh tier
//! choice: the richest tier whose bands fit *and* whose middle zone
//! still holds the wall block (the back plus the discard's line). A
//! window whose richest tier would leave the zone too small for the
//! block falls back to the tier with the biggest zone (the block
//! degrades inside it — see below) rather than serving a board whose
//! middle goes dark.
//!
//! The layout is *positioned*, not streamed: line wrap is disabled,
//! and every element is drawn at an absolute (col, row) computed from
//! the current window size. The table's box always spans the *full
//! terminal height* (top border on row 0, bottom border on the last
//! row) so the frame never changes shape as the rivers grow. Inside,
//! the geometry is *banded*: every seat's content lives in a fixed
//! band of the content zone — the opposite seat's river and melds
//! pinned to the top, your label, river and melds pinned to the
//! bottom, the side strips' melds top-anchored below their labels
//! and their walls top-anchored below the meld band (one row of
//! space in between), and the middle zone (wall back, last-discard
//! tile, feed) between them at a fixed position. Adding tiles to a
//! river or a
//! meld grows its band's content in place and never moves an anchor
//! row; the wall back stays centered in the middle zone (the count
//! and the discard's label hang to its right). The top
//! border carries only the hand header — every seat's state lives
//! inside the box (the opposite seat's label in row 1, the side
//! seats' in their strips); the action area (note, hand, selector,
//! status) sits inside the box directly above the bottom border.
//! A resize re-measures the window and the next redraw re-lays out
//! every element at its new position —
//! nothing can reflow and shift a neighbour. When the bands cannot
//! fit at all, the frame shows the resize notice with the size the
//! table needs.
//!
//! On the tightest windows the middle zone degrades gracefully: the
//! last discard's full tile drops to the one-line form first, then
//! the line drops out (the discard stays narrated in the feed), then
//! the wall back itself (the count drops with it).
//! The action area (note, hand, selector, status — the frames'
//! prompts) is budgeted at its worst case across the play frames
//! (a claims frame is a row or two taller than a discard frame), so
//! the bottom band's anchor is a function of the window and the pass
//! alone — the band never moves when the phase changes. On a window
//! too small for the reservation (or once the board has grown past
//! it — a meld band eats the side wall's budget), the frame's own
//! height serves and the band may move between phases there; the
//! hand-result frame (the reveal) is a pause screen and serves its
//! own height too. (The side seats' melds used to spill onto the
//! note row on a very tight window when a side seat held four
//! exposed melds; they now have their own bottom-anchored band in
//! the strips, and a pass whose band would not fit degrades to the
//! compact tier or the resize notice instead.)
//!
//! ```text
//! ┌──────────hand 1 · round East (1/4) · dealer East─────────────────┐
//! │                      west · 0 pts                       │
//! │ south · 0 pts      ┌──┐ ┌──┐ ┌──┐        north · 0 pts │
//! │                    │8s│ │ E│ │9m│                      │
//! │                    └──┘ └──┘ └──┘                      │
//! │  ┌──┐                       ┌──┐                        │
//! │  │5m│                      │  │ × 67                   │
//! │  └──┘                       └──┘                        │
//! │  ┌──┐               west · discards                     │
//! │  │7d│                      ┌──┐                         │
//! │  └──┘                      │8s│                         │
//! │                             └──┘                        │
//! │                  you (east) · 0 pts · dealer            │
//! │ it's your turn — the deal (14 tiles) · discard one of…  │
//! │               ┌──┐ ┌──┐ ┌──┐ ┌──┐ ┌──┐ ┌──┐ ... ┌──┐   │
//! │               │5m│ │7d│ │7d│ │9d│ │1s│ │6s│ ... │E │   │
//! │               └──┘ └──┘ └──┘ └──┘ └──┘ └──┘ ... └──┘   │
//! │                   ^                                     │
//! │  ←/→ choose · ⏎ play · type a command · h help · q quit │
//! └──────────────────────────────────────────────────────────┘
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
//! the selection stands. `T` (uppercase — lowercase `t` is typed
//! into the buffer, it starts `tsumo`) switches the tile style
//! between the box scheme and bracketed english labels at runtime;
//! `--tiles` only chooses the starting one. The engine remains
//! authoritative: every offered move comes from `legal_commands`
//! (F1) and is applied through `apply`; the TUI adds no engine data
//! and no wire changes.
//!
//! `q`/Esc (with the typed text empty) leaves the table; Ctrl-C is
//! the abort signal — in the input it clears the typed text (and,
//! with it empty, leaves, like Esc), and in every other frame it
//! leaves (the log overlay just closes). At a terminal frame ⏎ (or
//! `y`) starts the next hand and `q`/`n`/Esc/Ctrl-C ends the match.
//! The terminal is restored on every exit path, even a panic (see
//! [`TermGuard`]).
//!
//! When a hand ends, the TUI shows a hand-result frame: every
//! seat's concealed hand revealed as bordered board tiles (like the
//! hand row on the card table), the outcome line, and the point
//! transfers. The tiers degrade by fit: every hand as tiles, then
//! the winner's hand as tiles (the others in compact codes), then
//! every hand in compact codes; when none fits the window, the
//! classic terminal frame (the card table with the reveal lines)
//! serves instead. On the result frame, `b` toggles the final card
//! table (the river and the winning discard — the frame hides the
//! table, and the toggle restores it).
//!
//! The input line takes bracketed paste: a pasted command lands in
//! the buffer whole (whitespace runs — pasted text often carries
//! newlines — are folded to single spaces), with a soft reversed
//! caret marking the end (the real cursor is hidden for the whole
//! TUI).

use std::io::{self, Write};
use std::time::Duration;

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
};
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
use sikwu::scoring::fans::FanName;
use sikwu::scoring::payout::Points;
use sikwu::tile::{Honor, TileId, TileKind};

/// The minimum window width at which a game frame is coherent; below
/// it the TUI shows the resize notice instead.
const MIN_W: usize = 44;
/// The smallest height the card table is aimed at (the "too small"
/// stand-in below this width says "needs about 44 × 20").
const MIN_H: usize = 20;

/// The fan glossary (backlog II #13): every `FanName` the engine
/// can score, with its faan and a one-line gloss — the names the
/// result frame prints (the Debug names, as rendered). The faan
/// values are the engine's (the frozen docs in
/// `scoring/fans.rs`); the test `fan_glossary_covers_every_fan`
/// pins the list against the engine's variants.
const FAN_GLOSSARY: [(FanName, u8, &str); 34] = [
    (FanName::AllChows, 1, "all four sets are chows"),
    (FanName::AllPungs, 3, "all four sets are pungs or kongs"),
    (FanName::MixedOneSuit, 3, "one suit plus at least one honor"),
    (
        FanName::FullFlush,
        7,
        "every tile one suit, no honors (subsumes MixedOneSuit)",
    ),
    (
        FanName::MixedOrphans,
        1,
        "only terminals and honors, at least one of each",
    ),
    (
        FanName::SmallDragons,
        5,
        "two dragon pungs and a pair of the third",
    ),
    (FanName::GreatDragons, 8, "three dragon pungs, any pair"),
    (FanName::SmallWinds, 6, "three wind pungs and a wind pair"),
    (FanName::SevenPairs, 4, "seven pairs, no melds"),
    (FanName::AllHonors, 10, "every tile an honor"),
    (
        FanName::FourConcealedPungs,
        10,
        "four concealed pungs or kongs",
    ),
    (FanName::AllOrphans, 10, "every tile a 1 or 9, no honors"),
    (FanName::NineGates, 10, "the nine-gates shape"),
    (
        FanName::GreatWinds,
        13,
        "a pung or kong of each of the four winds",
    ),
    (FanName::FourKongs, 13, "four kongs"),
    (FanName::ThirteenOrphans, 13, "the thirteen-orphans shape"),
    (FanName::SeatWind, 1, "a pung or kong of your seat wind"),
    (
        FanName::PrevailingWind,
        1,
        "a pung or kong of the round wind",
    ),
    (FanName::RedDragon, 1, "a pung or kong of the red dragon"),
    (
        FanName::GreenDragon,
        1,
        "a pung or kong of the green dragon",
    ),
    (
        FanName::WhiteDragon,
        1,
        "a pung or kong of the white dragon",
    ),
    (FanName::NoFlowers, 1, "the winner exposed no flowers"),
    (
        FanName::OwnWindFlower,
        1,
        "a plant flower matching the winner's seat",
    ),
    (
        FanName::OwnWindSeason,
        1,
        "a season matching the winner's seat",
    ),
    (FanName::AllFourFlowers, 2, "all four plant flowers"),
    (FanName::AllFourSeasons, 2, "all four seasons"),
    (
        FanName::SelfPick,
        1,
        "the winning tile was the winner's own draw",
    ),
    (FanName::ConcealedHand, 1, "the hand won fully concealed"),
    (FanName::RobTheKong, 1, "the win robbed a kong"),
    (
        FanName::LastCatch,
        1,
        "the winning tile was the last tile of the hand",
    ),
    (
        FanName::WinOnKong,
        1,
        "the win came from a kong-replacement draw",
    ),
    (
        FanName::KongOnKong,
        8,
        "the win came from a double-kong draw",
    ),
    (FanName::Heavenly, 13, "the dealer won on the initial deal"),
    (
        FanName::Earthly,
        13,
        "a non-dealer won on the first discard",
    ),
];

// ---------------------------------------------------------------------
// Terminal guard
// ---------------------------------------------------------------------

/// Owns the terminal mode for the TUI's lifetime: raw mode, the
/// alternate screen, the hidden cursor, *disabled line wrap* (so a
/// positioned element can never reflow onto the next row and shift the
/// layout), and *bracketed paste* (so pasted text arrives as one
/// `Event::Paste` the input buffer can take whole). Restores all of it
/// on drop (even on panic), so a crash never leaves the terminal raw,
/// wrapped, pasting, or on the alternate screen.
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
            EnableBracketedPaste,
            Hide
        );
        Self
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(
            io::stdout(),
            Show,
            DisableBracketedPaste,
            EnableLineWrap,
            LeaveAlternateScreen
        );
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
    Up,
    Down,
    Enter,
    Backspace,
    Esc,
    Q,
    H,
    /// The event log overlay.
    Log,
    /// Cycle the tile scheme (box ↔ english). Uppercase `T` only —
    /// lowercase `t` is the first letter of a typed `tsumo`.
    Tiles,
    /// The wall is short (≤ 10 live tiles): the board frame's count
    /// pulses bold ↔ dim on a timer (backlog #15) — the caller
    /// redraws on each pulse.
    WallPulse,
    /// The window was resized — the caller simply redraws.
    Resize,
    /// Ctrl-C — the abort signal (raw mode delivers it as the control
    /// character `\u{3}`): it clears the typed command — and, with the
    /// buffer empty, leaves the table, like Esc — and leaves every
    /// other frame (the log overlay just closes).
    CtrlC,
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
        KeyCode::Up => Some(Key::Up),
        KeyCode::Down => Some(Key::Down),
        KeyCode::Enter => Some(Key::Enter),
        KeyCode::Backspace => Some(Key::Backspace),
        KeyCode::Esc => Some(Key::Esc),
        KeyCode::Char('q') | KeyCode::Char('Q') => Some(Key::Q),
        KeyCode::Char('h') | KeyCode::Char('H') => Some(Key::H),
        KeyCode::Char('f') | KeyCode::Char('F') => Some(Key::Log),
        // Uppercase `T` only — lowercase `t` is typed into the buffer
        // (it starts `tsumo`).
        KeyCode::Char('T') => Some(Key::Tiles),
        // The wall-short pulse (backlog #15): uppercase `P` only —
        // lowercase `p` is typed into the buffer (it starts `pass`).
        KeyCode::Char('P') => Some(Key::WallPulse),
        // Control characters never reach the command buffer: Ctrl-C
        // is the abort signal (raw mode delivers it as the character
        // `\u{3}` — pushing it would type an invisible cell that only
        // fails at submit time), every other C0 control (Ctrl-D,
        // Ctrl-L, …) is dropped.
        KeyCode::Char(c) if c < ' ' => {
            if c == '\u{3}' {
                Some(Key::CtrlC)
            } else {
                None
            }
        }
        KeyCode::Char(c) => Some(Key::Char(c)),
        _ => None,
    }
}

impl Repl {
    /// Cycle the tile scheme (box ↔ english) — the `T` key. The
    /// sticky card-table pass is cleared with the scheme: english
    /// tiles are far wider, so a pass chosen under the old scheme
    /// may no longer fit (the same reset a resize performs).
    fn cycle_scheme(&mut self) {
        self.glyphs = match self.glyphs {
            Scheme::Box => Scheme::English,
            Scheme::English => Scheme::Box,
        };
        self.sticky_pass = None;
    }

    /// Block until a key the TUI cares about is pressed (or the window
    /// is resized — then [`Key::Resize`]). `None` if the event stream
    /// errors (treated as the user leaving). A bracketed-paste event
    /// goes into `paste_sink` when one is given (the input buffer) and
    /// is dropped otherwise.
    fn wait_key(&mut self, mut paste_sink: Option<&mut String>) -> Option<Key> {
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
                    // A new size gets a fresh tier choice — the
                    // sticky tier may not fit the new shape (and a
                    // bigger window deserves the richest tier that
                    // fits it).
                    self.sticky_pass = None;
                    return Some(Key::Resize);
                }
                Ok(Event::Paste(text)) => {
                    if let Some(buffer) = paste_sink.as_mut() {
                        paste_into(buffer, &text);
                    }
                }
                Ok(_) => {} // focus — ignored
                Err(_) => return None,
            }
        }
    }

    /// A key wait that also returns when no key arrives in `timeout`
    /// (the claim flash pulses on the timeout). `End` is the read
    /// error that makes [`Self::wait_key`] return `None`. Paste
    /// routing as in [`Self::wait_key`].
    fn wait_key_timed(&mut self, timeout: Duration, mut paste_sink: Option<&mut String>) -> Waited {
        loop {
            match event::poll(timeout) {
                Ok(true) => match event::read() {
                    Ok(Event::Key(k)) => {
                        if let Some(key) = to_key(&k) {
                            return Waited::Key(key);
                        }
                    }
                    Ok(Event::Resize(w, h)) => {
                        self.term_w = w as usize;
                        self.term_h = h as usize;
                        // A new size gets a fresh tier choice — the
                        // sticky tier may not fit the new shape (and a
                        // bigger window deserves the richest tier that
                        // fits it).
                        self.sticky_pass = None;
                        return Waited::Key(Key::Resize);
                    }
                    Ok(Event::Paste(text)) => {
                        if let Some(buffer) = paste_sink.as_mut() {
                            paste_into(buffer, &text);
                        }
                    }
                    Ok(_) => {} // focus — ignored
                    Err(_) => return Waited::End,
                },
                Ok(false) => return Waited::Timeout,
                Err(_) => return Waited::End,
            }
        }
    }
}

/// Fold a pasted chunk into the single-line command buffer: every
/// whitespace run (pasted text often carries newlines) becomes one
/// space, everything else is kept verbatim, and a paste never leads
/// with a space (an empty buffer stays empty).
fn paste_into(buffer: &mut String, text: &str) {
    for c in text.chars() {
        if c.is_whitespace() {
            if !buffer.is_empty() && !buffer.ends_with(' ') {
                buffer.push(' ');
            }
        } else {
            buffer.push(c);
        }
    }
}

/// The outcome of a timed key wait: a key, a timeout (no key in
/// time — the claim flash pulses on this), or an end (the event
/// stream errored — quit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waited {
    Key(Key),
    Timeout,
    End,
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
    /// of the box scheme, the english label) — the drawn tile bold,
    /// the selection underlined.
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

    /// Re-derive the tile mode for the current wrap width: the box
    /// scheme shows a hand as 3-row box tiles only while the whole
    /// hand fits on one row, and compact codes otherwise. The mode
    /// is re-derived on every draw, so a live resize — a shrink
    /// that makes the big tiles wrap, a grow that lets them fit
    /// again — changes the mode with the window (the build-time
    /// mode is only the initial value).
    fn refresh_mode(&mut self, wrap: usize) {
        let tiles = self
            .items
            .iter()
            .filter(|item| matches!(item.kind, ItemKind::Tile(_)))
            .count();
        let big = tiles > 0
            && self.scheme == Scheme::Box
            && tiles * tiles::BOX_TILE_W + tiles.saturating_sub(1) <= wrap;
        self.mode = if big { TileMode::Big } else { TileMode::Mini };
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
            match repl.wait_key(None) {
                Some(Key::Q) | Some(Key::Esc) | Some(Key::CtrlC) => return None,
                _ => {}
            }
            continue;
        }

        // A centered block strictly inside the outer box: the
        // title, the item row, the caret beneath the selected item,
        // then the help.
        let col0 = w.saturating_sub(row_w) / 2;
        let mid = 1 + (h.saturating_sub(6)) / 2;
        let mid = mid.max(3);
        let mut cells = repl.outer_box();
        cells.push(cell_centered(
            mid.saturating_sub(2),
            title.bold().to_string(),
            w,
        ));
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
        // absurdly narrow windows); rows past the bottom border are
        // dropped.
        for (i, line) in tiles::wrap_cells(help, w.saturating_sub(4), 0)
            .iter()
            .enumerate()
        {
            if mid + 3 + i + 1 < h {
                cells.push(cell_centered(
                    mid + 3 + i,
                    line.clone().dim().to_string(),
                    w,
                ));
            }
        }
        repl.draw(&cells);
        match repl.wait_key(None)? {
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
            Key::Q | Key::Esc | Key::CtrlC => return None,
            _ => {}
        }
    }
}

/// The seat labels, colored like the winds (bold blue — the same
/// direction color the in-game seat labels use, so the seat chosen
/// here wears the color it wears at the table).
fn seat_items() -> [StaticItem; 4] {
    [
        StaticItem::new("[east]".blue().bold().to_string()),
        StaticItem::new("[south]".blue().bold().to_string()),
        StaticItem::new("[west]".blue().bold().to_string()),
        StaticItem::new("[north]".blue().bold().to_string()),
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

/// The canonical ID of a kind's first copy (a kind's copies occupy
/// the run from that ID — see [`TileId::all`]).
fn kind_base(kind: TileKind) -> u16 {
    TileId::all()
        .iter()
        .find(|id| id.kind() == kind)
        .map(|id| id.0)
        .unwrap_or(0)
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

/// The fitted fixed-band geometry of one card-table pass: the bands'
/// sizes, the middle zone's split, and the side strip's width and
/// column capacity. Produced by the pure `fit` check inside
/// [`Repl::card_table_pass`], so the height search can test candidates
/// without re-rendering.
/// The middle-zone block's variant, chosen by the fit: the richest
/// form of the block that the zone's top part can hold, so the block
/// renders whole (never half a form).
#[derive(Clone, Copy, PartialEq)]
enum ZoneVariant {
    /// The wall back and its count alone (the tightest zones, and
    /// the deal frame before any discard).
    Back,
    /// The wall back and its count, and the last discard as one
    /// labelled line in the compact language
    /// (`west · discards 8s` — the seat, the verb, the tile's
    /// suit-colored code).
    Line,
    /// The wall back and its count, and the last discard as a full
    /// board tile under a label naming its discarding seat (the card
    /// tier's roomy zones).
    Full,
}

/// How the hand-result frame renders the concealed hands — a fit
/// ladder, richest first (see [`Repl::draw_result_frame`]): every
/// hand as bordered board tiles, then only the winner's hand as
/// board tiles, then every hand in compact codes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ResultTier {
    /// Every hand as bordered board tiles (like the hand row on the
    /// card table).
    All,
    /// Only the winner's hand as board tiles; the others in compact
    /// codes (the classic highlight).
    Winner,
    /// Every hand in compact codes (the tightest windows).
    Codes,
}

struct BandGeo {
    /// The content zone's last row (rows 1..=hi).
    hi: usize,
    /// The side strips' column count.
    strip_cols: usize,
    /// The top and bottom river bands' height (rows).
    ro: usize,
    /// The top and bottom (center) meld bands' height (rows).
    mo: usize,
    /// The side strips' meld band's height (rows) — the band is
    /// top-anchored at row 4 (rows `4..=3 + sm`), the wall's
    /// top-anchored block starts at row `5 + sm` (one row of space
    /// in between).
    sm: usize,
    /// The middle zone's top part — the wall block's budget (rows).
    t: usize,
    /// The feed's fixed slice of the middle zone's bottom (rows).
    feed_n: usize,
    /// The side strips' width (cells).
    strip_w: usize,
    /// The zone block's form (see [`ZoneVariant`]).
    variant: ZoneVariant,
    /// The short-wall count's pulse is on (backlog #15) — the
    /// board frame's timer phase, passed through to `zone_rows`.
    pulse: bool,
    /// The center's width (cells).
    cw: usize,
    /// The side walls' tiles per column.
    per_col: usize,
}

/// One card-table pass's result: the positioned cells, the height
/// the pass served, and the middle zone's height (`t + feed_n` —
/// the wall block's top part plus the feed's slice). The zone's
/// height lets the pass choice in `card_table` prefer a pass
/// whose zone still holds the wall block over one whose bands fit
/// but whose zone would go dark.
struct PassOut {
    /// The positioned cells for the frame.
    cells: Vec<Cell>,
    /// The content height the pass served.
    h: usize,
    /// The middle zone's height (rows).
    zone: usize,
}

/// A centered line that never touches the outer border: a line
/// wider than the inner width (w - 2) is clipped rather than printed
/// over the border (for a line that fits, (inner - tw) / 2 + 1 ==
/// (w - tw) / 2, so fitted lines land exactly where before).
fn cell_centered(row: usize, text: String, w: usize) -> Cell {
    let inner = w.saturating_sub(2);
    let text = tiles::clip_cells(&text, inner);
    let col = 1 + (inner.saturating_sub(tiles::cells(&text))) / 2;
    Cell::new(col, row, text)
}

/// A line centered within the column range `[col0, col0+width)`,
/// clipped to `width` when it is wider (the card table's center
/// region — between the side strips — is narrower than the window,
/// and a line wider than it would spill into a strip and collide
/// with the side walls).
fn cell_centered_in(row: usize, text: String, col0: usize, width: usize) -> Cell {
    let text = tiles::clip_cells(&text, width);
    let col = col0 + width.saturating_sub(tiles::cells(&text)) / 2;
    Cell::new(col, row, text)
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

/// The prevailing wind's place in the full game: the East round
/// is 1/4, the South 2/4, the West 3/4, the North 4/4 (the game
/// runs all four winds, FR-M3). A dragon is never a prevailing
/// wind (the match layer rejects it), so the fallback is
/// unreachable in a live frame.
fn wind_number(wind: Honor) -> u8 {
    match wind {
        Honor::East => 1,
        Honor::South => 2,
        Honor::West => 3,
        Honor::North => 4,
        _ => 0,
    }
}

/// The selector frame's status row (backlog II #14): the key help,
/// phase-aware. One row serves three phases with different keys —
/// the in-turn discard (`⏎` plays a tile, a command may be typed),
/// the claims window (`⏎` takes the preselected claim, 1/2/3 pick
/// by position), and the tsumo/win confirm (`⏎` confirms; its
/// esc/q go BACK, not quit — so the quit hint is dropped there).
/// Width-adaptive: each line is only shown in the tier whose usable
/// width (the window minus the 2-cell border margin, the row is
/// drawn at col 1) holds it — the full in-turn line is 54 cells, so
/// it needs `w >= 56`, not 54. Pure, so the wording and the fit
/// are testable without a terminal.
fn select_status(confirming: bool, in_turn: bool, w: usize) -> &'static str {
    if confirming {
        // 28 cells — it fits every window the frame accepts.
        "⏎ confirm · esc or q go back"
    } else if in_turn {
        if w >= 56 {
            "←/→ choose · ⏎ play · type a command · h help · q quit"
        } else {
            "←/→ move · ⏎ play · h help · q quit"
        }
    } else if w >= 54 {
        "←/→ choose · ⏎ claim · 1/2/3 pick · h help · q quit"
    } else {
        "←/→ move · ⏎ claim · h help · q quit"
    }
}

/// The help block's fit in a window of height `h`: the highest
/// content row that renders (exclusive), and whether the block
/// overflowed. An overflowing block loses its tail — which
/// includes the "any key to continue" hint — and one extra row,
/// kept clear as the spacer above the marker that takes the last
/// row (a marker over a content row would overlap). Pure, so the
/// rule is testable without a terminal.
fn help_fit(content: &[(usize, usize, String)], h: usize) -> (usize, bool) {
    let last = content.iter().map(|&(_, r, _)| r).max().unwrap_or(0);
    let truncated = last + 1 >= h;
    (
        if truncated {
            h.saturating_sub(3)
        } else {
            h.saturating_sub(1)
        },
        truncated,
    )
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
    ///
    /// Every static frame shares this shape: the outer border touches
    /// all four edges of the terminal, and all content — the player's
    /// state included — sits strictly inside it (rows 1..h-2).
    fn draw_notice(&self) {
        let w = self.term_w;
        let h = self.term_h;
        self.draw_notice_lines(
            "the terminal is too small for this frame",
            &format!("you have {} × {}", w, h),
        );
    }

    /// The resize notice with the card table's required size: the
    /// table reports how big the window must be to hold the rivers
    /// and melds as tiles.
    /// The "too small" stand-in cells: a frame that does not fit the
    /// window (the window is re-measured on every resize event, so
    /// the real frame returns as soon as it fits).
    fn notice_req_cells(&self, rw: usize, rh: usize) -> Vec<Cell> {
        let w = self.term_w;
        let h = self.term_h;
        self.notice_cells(
            "the terminal is too small for the card table",
            &format!(
                "you have {} × {} — the table needs about {} × {}",
                w, h, rw, rh
            ),
        )
    }

    fn draw_notice_req(&self, rw: usize, rh: usize) {
        self.draw(&self.notice_req_cells(rw, rh));
    }

    /// The notice's shared layout as positioned cells: the outer box,
    /// then a small centered block — the title, a blank, the size
    /// line, the hint. The lines wrap to the inner width; when the
    /// window is too short for the whole block, the block drops lines
    /// from the bottom. The box is always drawn, so the frame never
    /// leaves content outside the border.
    fn notice_cells(&self, title: &str, detail: &str) -> Vec<Cell> {
        let w = self.term_w;
        let h = self.term_h;
        let mut rows: Vec<String> = vec![title.bold().to_string(), String::new()];
        for line in tiles::wrap_cells(detail, w.saturating_sub(4), 0) {
            rows.push(line);
        }
        for line in tiles::wrap_cells(
            "make the window bigger — the frame returns when it fits",
            w.saturating_sub(4),
            0,
        ) {
            rows.push(line.dim().to_string());
        }
        let inner = h.saturating_sub(2);
        let n = rows.len().min(inner);
        let top = 1 + inner.saturating_sub(n) / 2;
        let mut cells = self.outer_box();
        for (i, text) in rows.iter().take(n).enumerate() {
            if !text.is_empty() {
                cells.push(cell_centered(top + i, text.clone(), w));
            }
        }
        cells
    }

    /// Draw the resize notice: the "too small" stand-in shown while a
    /// frame does not fit the window (the window is re-measured on
    /// every resize event, so the real frame returns as soon as it
    /// fits).
    fn draw_notice_lines(&self, title: &str, detail: &str) {
        self.draw(&self.notice_cells(title, detail));
    }

    /// The frame's outer border: a box touching all four edges of
    /// the terminal — the top border on row 0, the bottom on the
    /// last row, the side borders in columns 0 and w-1. The static
    /// frames (welcome, closing, notices, help, seat choice) draw
    /// this first and place their content strictly inside.
    fn outer_box(&self) -> Vec<Cell> {
        let w = self.term_w;
        let h = self.term_h;
        let mut cells = vec![Cell::new(
            0,
            0,
            format!("┌{}┐", "─".repeat(w.saturating_sub(2))),
        )];
        for row in 1..h.saturating_sub(1) {
            cells.push(Cell::new(0, row, "│".to_string()));
            cells.push(Cell::new(w.saturating_sub(1), row, "│".to_string()));
        }
        if h > 1 {
            cells.push(Cell::new(
                0,
                h - 1,
                format!("└{}┘", "─".repeat(w.saturating_sub(2))),
            ));
        }
        cells
    }

    // -----------------------------------------------------------------
    // The table
    // -----------------------------------------------------------------

    /// The frame's top border with the hand header centered (the
    /// card table and the hand-result frame share it). The header
    /// carries the wind's place in the full game (`round East
    /// (1/4)` — the match's progress; there is no fixed hand total,
    /// since the dealer stays on a win and false hands replay) and
    /// degrades to its short form, then to an empty border, as the
    /// window narrows.
    fn header_border(&self, obs: &sikwu::observation::Observation, w: usize) -> Cell {
        let wn = wind_number(obs.round_wind);
        let full = format!(
            "hand {} · round {:?} ({wn}/4) · dealer {:?}",
            self.hand_no, obs.round_wind, obs.dealer
        )
        .bold()
        .to_string();
        let short = format!(
            "hand {} · round {:?} ({wn}/4)",
            self.hand_no, obs.round_wind
        )
        .bold()
        .to_string();
        let border_w = w.saturating_sub(2);
        let header = if tiles::cells(&full) <= border_w {
            full
        } else if tiles::cells(&short) <= border_w {
            short
        } else {
            String::new()
        };
        let hw = tiles::cells(&header);
        let left_pad = (border_w.saturating_sub(hw)) / 2;
        let right_pad = border_w.saturating_sub(hw).saturating_sub(left_pad);
        Cell::new(
            0,
            0,
            format!(
                "┌{}{}{}┐",
                "─".repeat(left_pad),
                header,
                "─".repeat(right_pad)
            ),
        )
    }

    /// A seat's table label: name, score, and its exposed flowers
    /// (`north · 0 pts · Sp Au`). The direction word is blue (like
    /// the dots suit); for the human's row "you" stays bold white.
    /// The score is passed in rather than read from the observation:
    /// the card table shows the entering scores, the hand-result
    /// frame the post-hand ones.
    fn seat_label(
        &self,
        obs: &sikwu::observation::Observation,
        seat: Seat,
        you: bool,
        score: Points,
    ) -> String {
        let dir = format!("{:?}", seat).to_lowercase().blue().to_string();
        let name = if you {
            format!("{} ({})", "you".bold(), dir)
        } else {
            dir
        };
        let pts = format!("{}", score.to_json()).bold();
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
        // The dealer marker rides EVERY seat label — the card table
        // and the result frame alike (backlog #10: the table used to
        // mark only your seat while the result frame marked all
        // seats). The header names the dealer absolutely ("dealer
        // East"); this is the per-seat mark.
        if obs.dealer == seat {
            label.push_str(" · dealer");
        }
        label
    }

    /// A center-seat's melds (the opposite seat's and yours) as
    /// board tiles when the widest meld group fits the center width,
    /// otherwise the compact bracketed text wrapped to it (the tiles
    /// would spill into the side strips). The side seats' melds have
    /// their own rendering — [`tiles::side_meld_tile_rows`], one
    /// group per row band down the strip.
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

    /// `tail` is the emphasis of the river's newest code (its last
    /// element) — bold, or red+bold while it is the discard under
    /// claim (the zone block's claim line does the same).
    fn river_code_rows(
        &self,
        ids: &[sikwu::tile::TileId],
        wrap: usize,
        tail: Option<Emphasis>,
    ) -> Vec<String> {
        if ids.is_empty() {
            return Vec::new();
        }
        let last = ids.len() - 1;
        let text = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let s = tiles::code_styled(id.kind());
                if i != last {
                    return s;
                }
                match tail {
                    Some(Emphasis::Claim) => s.red().bold().to_string(),
                    Some(_) => s.bold().to_string(),
                    None => s,
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        tiles::wrap_cells(&text, wrap.max(4), 0)
    }

    /// The middle-zone block in its fitted form: the remaining wall
    /// as a single blank tile (the tile back — the face is hidden)
    /// with the wall's count beside it, and, beneath it, the last
    /// discard in the chosen [`ZoneVariant`] (a full board tile under
    /// a label, one labelled line in the compact language
    /// `west · discards 8s`, or nothing). The rows are
    /// left-aligned on the tile back's left edge (the back's column
    /// 0) — the back renders intact, and the count and the
    /// discard's label hang to its right; the caller anchors the
    /// block on the back in the fixed middle zone's top part. The
    /// rows are plain styled strings.
    fn zone_rows(
        &self,
        wall_n: usize,
        last: Option<(Seat, TileKind)>,
        scheme: Scheme,
        variant: ZoneVariant,
        emphasize: bool,
        pulse: bool,
    ) -> Vec<String> {
        let back = tiles::tile_back(scheme);
        // The count sits beside the back's middle row (the glyph
        // schemes' single row is its own middle).
        // The count: the short-wall marker ("!", backlog #15) — ≤ 10
        // live tiles, the threshold `pace` pulses against — is
        // red+bold while a discard is under claim, yellow otherwise;
        // the pulse adds the bold beat (the on phase of `pace`'s
        // timer), so the eye goes to the count even mid-hand. A long
        // wall keeps the plain dim count, pulse or not.
        let count = if wall_n <= 10 {
            let base = if emphasize {
                format!("× {wall_n} !").red()
            } else {
                format!("× {wall_n} !").yellow()
            };
            if pulse {
                base.bold().to_string()
            } else {
                base.to_string()
            }
        } else {
            format!("× {wall_n}").dim().to_string()
        };
        let mid = back.len() / 2;
        let mut out = back
            .iter()
            .enumerate()
            .map(|(i, row)| {
                if i == mid {
                    format!("{row}  {count}")
                } else {
                    row.clone()
                }
            })
            .collect::<Vec<_>>();
        if let Some((seat, kind)) = last {
            let dir = format!("{:?}", seat).to_lowercase().blue().to_string();
            // The discard under claim: a red verb and a red, bold tile
            // (the eye goes straight to the tile you can take).
            let verb = if emphasize {
                "· discards".red().to_string()
            } else {
                "· discards".dim().to_string()
            };
            match variant {
                ZoneVariant::Full => {
                    out.push(format!("{dir} {verb}"));
                    out.extend(tiles::board_tile_em(
                        Some(kind),
                        scheme,
                        if emphasize {
                            Emphasis::Claim
                        } else {
                            Emphasis::Plain
                        },
                    ));
                }
                ZoneVariant::Line => {
                    let mut tile = tiles::feed_tile(kind, scheme);
                    if emphasize {
                        tile = tile.red().bold().to_string();
                    }
                    out.push(format!("{dir} {verb} {tile}"));
                }
                ZoneVariant::Back => {}
            }
        }
        // The rows are left-aligned on the back's left edge: the
        // back's three rows share their left column (centering them
        // on the count's wider middle row would slide the middle row
        // off the border rows and break the tile), and the count
        // and the label rows hang to the back's right.
        out
    }

    /// The card table: a bordered rectangle in which every river and
    /// meld is rendered as board tiles — the same tiles as in hand.
    /// The three opponents sit relative to the viewer (opposite
    /// across the top, the left-hand and right-hand seats in the
    /// side strips, the viewer across the bottom). In the side
    /// strips the exposed melds sit right below the seat labels,
    /// top-anchored (one meld per row band — the meld's word over
    /// its tiles, the strip widened so the group's tiles sit on one
    /// row — in the card tier, the compact text in the compact
    /// tier); below them, with one row of space, the rivers are
    /// vertical walls of tiles: columns of tiles, filled down and
    /// then toward the middle. The middle
    /// holds the remaining wall as a single blank tile (the tile
    /// back) with the wall's count beside it — the back is centered
    /// in the middle zone, its rows left-aligned on the back's left
    /// edge (the count and the discard's label hang to its right) —
    /// and beneath it the
    /// last discard: a full tile labelled with its discarding seat
    /// in the roomiest zones, one labelled line in the compact
    /// language in the tighter ones; the recent feed fills the
    /// spare middle rows.
    ///
    /// Returns the table's cells (absolute rows `0..th-1`, the
    /// bottom border on row `th-1`) and the total height, or the
    /// required window size when the table cannot fit.
    /// The card table for the current window (see
    /// [`card_table`](Repl::card_table)).
    fn card_table(
        &mut self,
        engine: &Engine,
        action_h: usize,
        pulse: bool,
    ) -> Result<(Vec<Cell>, usize), (usize, usize)> {
        // The passes in preference order: full board tiles (the
        // richest board) with the stable wide strip, then the same
        // with the narrow-strip hold, then the compact tier in both
        // holds. The narrow hold serves the short windows: the side
        // wall keeps fewer columns and the late-game chips spill
        // into extra columns beside the strip instead of widening
        // it. The sticky pass — the one that rendered the previous
        // board frame — leads the order so the board's visual style
        // stays stable across hands and while the rivers grow.
        // A pass is *chosen* only while its middle zone still holds
        // the wall block's standard form (the back plus the
        // discard's line): a pass whose bands fit but whose zone
        // would go dark is skipped in favor of a richer zone, and
        // when no pass reaches the line the one with the biggest
        // zone serves anyway (the block degrades inside it rather
        // than the frame failing). When no pass's bands fit at
        // all, report the smallest required height — the shortest
        // window growth that recovers the board.
        const PASSES: [(bool, usize); 4] = [(true, 18usize), (true, 10), (false, 20), (false, 10)];
        let mut order = [0usize, 1, 2, 3];
        if let Some(sticky) = self.sticky_pass {
            let pos = order
                .iter()
                .position(|&i| i == sticky)
                .expect("sticky is a pass index");
            order.swap(0, pos);
        }
        // The zone's height in the wall block's standard form (the
        // back's rows plus the discard's line).
        let line_zone = tiles::board_tile_rows(self.glyphs) + 1;
        let mut fails: Vec<(usize, usize)> = Vec::new();
        // The best degraded candidate: the pass with the biggest
        // middle zone among those whose bands fit.
        let mut best: Option<(usize, usize, PassOut)> = None;
        for &i in &order {
            match self.card_table_pass(
                engine,
                action_h,
                self.term_w,
                self.term_h,
                PASSES[i].0,
                PASSES[i].1,
                pulse,
            ) {
                Ok(out) => {
                    if out.zone >= line_zone {
                        self.sticky_pass = Some(i);
                        return Ok((out.cells, out.h));
                    }
                    let better = match &best {
                        Some((b, _, _)) => out.zone > *b,
                        None => true,
                    };
                    if better {
                        best = Some((out.zone, i, out));
                    }
                }
                Err(req) => fails.push(req),
            }
        }
        if let Some((_, i, out)) = best {
            self.sticky_pass = Some(i);
            return Ok((out.cells, out.h));
        }
        Err(fails
            .iter()
            .min_by_key(|&(_, h)| h)
            .copied()
            .expect("the four passes all returned a result above"))
    }

    /// The two reservation levels for the play frames' action area
    /// (backlog II #4): `(full, common)` — the worst-case height of
    /// the action area across the play frames (the selector frames
    /// — discard, claims, confirm — and the pacing board frame),
    /// with and without the transient rows (the flashed error, the
    /// tenpai readout). The card table budgets the action area for
    /// the reservation, so the bottom band's anchor (`hi`) is a
    /// function of the window and the pass alone — the band never
    /// moves when the phase changes.
    ///
    /// The components, at their worst (every bound is
    /// over-estimated on purpose — an over-reservation costs a row
    /// of empty space, an under-reservation would render the action
    /// area over the band): the note (two wrapped lines, the third
    /// is cut with a "…"), the tenpai readout (two lines — the
    /// longest wait list wraps to two at the minimum width), the
    /// hand (three box-tile rows; the compact and english forms are
    /// truncated to two), the selector (the your-turn hand as
    /// items — two wrapped lines at most, the big tile mode vetted
    /// to one; the claims phase's options are narrower than the
    /// hand's labels, so the same bound), the caret, and the status
    /// row.
    fn reserved_action_h(scheme: Scheme, wrap: usize) -> (usize, usize) {
        let hand = if scheme == Scheme::Box { 3 } else { 2 };
        let hand_sel = if scheme == Scheme::Box {
            2
        } else {
            // The english label is 15 cells; the greedy wrap of 14
            // of them at `wrap` cells per row (a 15-cell item plus
            // the joining gap fits `k` per row while
            // `16·k − 1 ≤ wrap`).
            let per_row = ((wrap + 1) / 16).max(1);
            14_usize.div_ceil(per_row)
        };
        let claims = hand + hand_sel + 1; // hand + claims selector + caret
        let your_turn = hand_sel + 1; // the hand as the selector + caret
        let common = 2 + claims.max(your_turn) + 1; // note + … + status
        let full = common + 1 + 2; // + the error row + the tenpai line
        (full, common)
    }

    /// The card table with the play frames' action area reserved
    /// (backlog II #4): the bands are budgeted for the worst-case
    /// action height, so the bottom band stays put when the phase
    /// changes (a claims frame is a row or two taller than a
    /// discard frame). The richest reservation that both fits the
    /// window and covers the frame's actual action height serves;
    /// when the window is too small for the reservations (or the
    /// board has grown past them — a meld band eats the side wall's
    /// budget), the frame's own height serves and the bands may
    /// move between phases there, as before the reservation.
    fn card_table_reserved(
        &mut self,
        engine: &Engine,
        actual: usize,
        pulse: bool,
    ) -> Result<(Vec<Cell>, usize), (usize, usize)> {
        let wrap = self.term_w.saturating_sub(4);
        let (full, common) = Self::reserved_action_h(self.glyphs, wrap);
        let mut last = (self.term_w, self.term_h);
        for r in [full, common, actual] {
            if r < actual {
                continue; // the content would overflow the reservation
            }
            match self.card_table(engine, r, pulse) {
                Ok(t) => return Ok(t),
                Err(req) => last = req,
            }
        }
        Err(last)
    }

    /// One card-table pass: the fitted bands and the positioned
    /// cells, or the smallest taller window that would fit them.
    #[allow(clippy::too_many_arguments)] // a full-pass renderer: each input is distinct
    fn card_table_pass(
        &self,
        engine: &Engine,
        action_h: usize,
        w: usize,
        h: usize,
        card_rivers: bool,
        wall_hold: usize,
        pulse: bool,
    ) -> Result<PassOut, (usize, usize)> {
        let obs = engine.observe(self.viewer());
        let scheme = self.glyphs;
        let rows_per = tiles::board_tile_rows(scheme);
        // One tile plus the joining space, in display cells — the
        // English labels are long, so the stride is conservative
        // (the fit check must never underestimate the row count).
        let wall_stride = if card_rivers {
            match scheme {
                Scheme::Box => 5,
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

        let wall_n = obs.wall.live_remaining;
        // The last discard: the live claims-phase discard when one is
        // open, else the client-tracked ordinary last discard.
        let last = obs
            .current_discard
            .map(|(s, id)| (s, id.kind()))
            .or(self.last_discard);
        // A live claims-phase discard is under claim — highlight it so
        // the eye goes straight to the tile the human can take. (In the
        // rob-kong phase `current_discard` is `None`, so the ordinary
        // last discard stays unmarked.)
        let emphasize = obs.current_discard.is_some();
        // Each river's newest tile wears the tail emphasis: the
        // claim's red mark while it is under claim, a bold white mark
        // otherwise (every seat's last discard stays visible in its
        // own river — including when the middle zone's block degrades
        // away on a tight window).
        let tail_of = |seat: Seat| -> Option<Emphasis> {
            if obs.rivers[seat.index()].is_empty() {
                return None;
            }
            Some(
                if obs
                    .current_discard
                    .as_ref()
                    .is_some_and(|(s, _)| *s == seat)
                {
                    Emphasis::Claim
                } else {
                    Emphasis::Latest
                },
            )
        };

        // The content zone: the rows inside the box above the action
        // area (rows 1..=hi). Every seat's content lives in a *fixed*
        // band of this zone, so adding tiles never moves an anchor —
        // the opposite seat's bands are pinned to the top, your
        // bands to the bottom, the side strips' melds top-anchored
        // at row 4 (their walls top-anchored below the meld band,
        // one row of space in between), and the middle zone keeps
        // the wall block fully centered. The top seat's label and the wall's count live
        // in the top border (row 0), so they cost no content rows.
        // The river band holds the full river in both tiers: 18
        // discards — the rare extra tiles of an exhausted game spill
        // into the middle zone instead of moving the bands. (The
        // side walls keep their own hold and spill into extra
        // columns beside the strip.) The center's meld band holds
        // three groups; a fourth meld is rare and spills. The side
        // meld band holds the game's four-meld limit, one group per
        // row band.
        let river_max = 18usize;
        let meld_max = 3usize;
        // The worst-case group widths, widest first (a chow of
        // board tiles, a kong of board tiles, …; compact text
        // otherwise): [chow, kong, ckong, pung].
        let group_widths = if card_rivers {
            match scheme {
                Scheme::Box => [19usize, 19, 14, 4],
                Scheme::English => [35, 35, 26, 8],
            }
        } else {
            [15usize, 10, 10, 9]
        };
        // Display lines to place `meld_max` groups (two cells
        // between groups) in a width.
        let meld_lines = |width: usize| -> usize {
            let mut lines = 1usize;
            let mut cur = 0usize;
            for g in group_widths.iter().take(meld_max) {
                let need = if cur == 0 { *g } else { cur + 2 + *g };
                if cur > 0 && need > width {
                    lines += 1;
                    cur = *g;
                } else {
                    cur = need;
                }
            }
            lines
        };
        // The river band's rows at a center width: full board-tile
        // rows (the card tier) or one row of compact codes (the
        // compact tier — a code is at most two cells, plus the
        // joining space).
        let river_band = |cw: usize| -> usize {
            if card_rivers {
                let per_line = (cw - 1) / wall_stride;
                river_max.div_ceil(per_line) * rows_per
            } else {
                (river_max * 3 - 1).div_ceil(cw)
            }
        };
        // The center's meld band rows at a center width: board-tile
        // groups while the widest group fits (a label row plus the
        // tile rows), compact text otherwise.
        let center_meld_band = |cw: usize| -> usize {
            if !card_rivers {
                meld_lines(cw)
            } else if group_widths[0] <= cw {
                meld_lines(cw) * (rows_per + 1)
            } else {
                meld_lines(cw)
            }
        };
        // The side strips' meld band, at the strip's width: the card
        // tier's bordered board tiles (one group per row band — the
        // dim word over the group's tiles, wrapped to the strip), the
        // compact tier's compact text (the bracketed meld strings
        // wrapped to the strip, hard-split when a word outgrows it).
        // The band's height is the worse side seat's actual row
        // count — the band is bottom-anchored at `hi`, and the wall's
        // budget clears it (with one row of space) exactly as it
        // clears the center's meld band.
        let side_meld_rows = |width: usize| -> usize {
            let mut max = 0usize;
            for seat in [left, right] {
                let melds = melds_of(seat);
                if melds.is_empty() {
                    continue;
                }
                let rows = if card_rivers {
                    tiles::side_meld_tile_rows(&melds, scheme, width)
                } else {
                    self.meld_text_rows(&melds, scheme, width)
                };
                max = max.max(rows.len());
            }
            max
        };

        // The seat holding the turn (an in-turn phase only — in a
        // claims window every seat is being asked, so no single
        // label is marked): its seat label renders bold, so the eye
        // can follow play while the AIs move.
        let on_turn = match engine.state().phase {
            Phase::InTurn { seat, .. } => Some(seat),
            _ => None,
        };

        // The side strips' width is a fixed point: the wall's column
        // count depends on the rows left for it (the content zone
        // minus your meld band), which depend on the strip width —
        // and the labels want at most two rows. The strip never
        // takes the center below 21 columns.
        let label_of = |s: Seat| {
            let label = self.seat_label(&obs, s, false, obs.scores[s.index()]);
            if on_turn == Some(s) {
                label.bold().to_string()
            } else {
                label
            }
        };
        let max_strip = (w.saturating_sub(4 + 21) / (2 * wall_stride)).max(1);
        // The card tier's box-scheme side melds render one group per
        // row band: the group's full row of tiles (three — four for a
        // kong) must fit the strip on one line. A narrower strip
        // splits the group (two tiles, then one below), which breaks
        // the meld's row — so the strip starts at the wall-column
        // count that fits the widest side group (the strip width is
        // `cols × wall_stride − 1`, and `n` columns hold an `n`
        // -tile row exactly). The English tier's group is a vertical
        // stack of labels — one label per line, never split — and
        // the compact tier's melds are text, so no minimum applies
        // there.
        let meld_min_cols = if card_rivers && scheme == Scheme::Box {
            melds_of(left)
                .iter()
                .chain(melds_of(right).iter())
                .map(|m| usize::from(matches!(m.kind, sikwu::meld::MeldKind::Kong { .. })) + 3)
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        // Fit the fixed bands into a window of `hc` rows: the pure
        // geometry — the side strip's fixed point, the bands' sizes,
        // and the middle zone. `None` when the bands do not fit
        // (the middle zone degrades rather than failing: the
        // last-discard tile, then the wall back itself).
        let fit = |hc: usize| -> Option<BandGeo> {
            let hi = hc.saturating_sub(2 + action_h);
            let mut strip_cols = meld_min_cols.max(1);
            loop {
                let strip_w = strip_cols * wall_stride - 1;
                let cw = w.saturating_sub(4 + 2 * strip_w);
                if cw < 21 {
                    return None;
                }
                let label_rows = tiles::wrap_cells(&label_of(left), strip_w, 0)
                    .len()
                    .max(tiles::wrap_cells(&label_of(right), strip_w, 0).len());
                if label_rows > 2 && strip_cols < max_strip {
                    strip_cols += 1;
                    continue;
                }
                // The side strips' meld band at this strip width (the
                // worse side seat's rows) — independent of the
                // center's meld band, which the wall does not share
                // rows with.
                let sm = side_meld_rows(strip_w);
                // The side strips' order: the meld band top-anchored
                // at row 4 (rows `4..=3 + sm`), one row of space
                // (row `4 + sm`), then the wall's top-anchored
                // column block (rows `5 + sm..=hi`).
                let sw_avail = hi.saturating_sub(5 + sm);
                let per_col = sw_avail / side_rows_per;
                if per_col > 0 && wall_hold.div_ceil(per_col) > strip_cols && strip_cols < max_strip
                {
                    // Not enough wall columns for the full river:
                    // widen the strip (the center keeps at least 21
                    // columns).
                    strip_cols += 1;
                    continue;
                }
                break;
            }
            let strip_w = strip_cols * wall_stride - 1;
            let cw = w.saturating_sub(4 + 2 * strip_w);
            let ro = river_band(cw);
            let sm = side_meld_rows(strip_w);
            let mo = center_meld_band(cw);
            // The side meld band is top-anchored at row 4 with `sm`
            // rows (rows `4..=3 + sm`): the band plus the space row
            // (row `4 + sm`) must fit in the content zone, i.e.
            // `sm <= hi - 5` — the wall's budget
            // (rows `5 + sm..=hi`) is then non-negative.
            if sm > hi.saturating_sub(5) {
                return None;
            }
            // The middle zone: the fixed band between the two meld
            // bands and your label row (top: 1 + ro + mo rows — the
            // opposite label row plus the river and meld bands;
            // bottom: 1 + ro + mo rows). The bands must not overlap.
            if hi < 2 + 2 * ro + 2 * mo {
                return None;
            }
            let cm = hi - 2 - 2 * ro - 2 * mo;
            // The zone block's forms, tallest first: the wall back
            // (one board tile's rows) and, beneath it, the last
            // discard — a label row plus its board-tile rows (the
            // card tier's roomy zones), or one labelled line in the
            // compact language (the other zones). The form is
            // chosen on the zone's whole height: the full tile is
            // worth its rows from a full block up (below that it
            // would cost the feed every line), the one-line form
            // from its own rows up, and below three rows even the
            // back alone drops out (the bands, not the zone, are
            // the frame's minimum — the discard stays narrated in
            // the rivers).
            let back_rows = rows_per;
            let line_rows = back_rows + 1;
            let full_rows = back_rows + 1 + usize::from(card_rivers) * rows_per;
            let variant = match last {
                Some(_) if card_rivers && cm >= full_rows => ZoneVariant::Full,
                Some(_) if cm >= line_rows => ZoneVariant::Line,
                _ => ZoneVariant::Back,
            };
            let block_rows = match variant {
                ZoneVariant::Full => full_rows,
                ZoneVariant::Line => line_rows,
                ZoneVariant::Back => back_rows,
            };
            // The feed keeps a fixed slice of the middle zone's
            // bottom (a moving feed would move the centered block):
            // at most three lines, and the zone's top part keeps
            // the block (which the zone's height already vetted).
            // When even the back alone does not fit, the whole
            // zone is feed (the block renders nothing, and the
            // rows would otherwise go dark).
            let (feed_n, t) = if cm >= block_rows {
                let feed_n = cm.saturating_sub(block_rows).min(3);
                (feed_n, cm - feed_n)
            } else {
                let feed_n = cm.min(3);
                (feed_n, cm - feed_n)
            };
            // The side wall's column capacity. The wall block is
            // top-anchored at row `5 + sm`, below the side meld band
            // (rows `4..=3 + sm`) and the space row (`4 + sm`), so it
            // has rows `5 + sm..=hi` = `hi - sm - 5`. This must match
            // the fit loop above exactly — the loop vetted
            // `strip_cols` with this same budget, and a larger
            // `per_col` here would render a wall block into the space
            // (or the band).
            let sw_avail = hi.saturating_sub(5 + sm);
            let per_col = sw_avail / side_rows_per;
            // A side river that cannot show a single column is not
            // a table: the pass fails (the ladder serves a lower
            // tier or the resize notice) rather than rendering a
            // board whose side rivers are invisible. An empty side
            // river (the deal) has nothing to show, so it does not
            // fail.
            if per_col == 0
                && (!obs.rivers[left.index()].is_empty() || !obs.rivers[right.index()].is_empty())
            {
                return None;
            }
            // The zone block degrades gracefully when the zone's top
            // part is too small: the last-discard tile drops out
            // first (the discard stays narrated in the feed), then
            // the wall back itself (the count drops with it — the
            // bands, not the zone, are the frame's minimum).
            Some(BandGeo {
                hi,
                ro,
                mo,
                sm,
                t,
                feed_n,
                strip_w,
                cw,
                per_col,
                strip_cols,
                variant,
                pulse,
            })
        };
        // The bands for this window, or the smallest *taller*
        // window that fits the table at this width (a taller window
        // buys the side walls more rows per column, so fewer
        // columns, so wider center bands). The search is
        // iterative: every candidate is tested against the pure
        // geometry above, never against another search.
        let geo = match fit(h) {
            Some(g) => g,
            None => {
                let mut needed = None;
                for hc in (h + 1)..=96 {
                    if fit(hc).is_some() {
                        needed = Some(hc);
                        break;
                    }
                }
                return Err(match needed {
                    Some(hc) => (w, hc),
                    None => (w, h + 1),
                });
            }
        };
        let BandGeo {
            hi,
            ro,
            mo,
            sm,
            t,
            feed_n,
            strip_w,
            cw,
            per_col,
            strip_cols,
            variant,
            pulse,
        } = geo;

        // The bands' absolute rows (content zone rows 1..=hi): the
        // opposite seat's label pinned to row 1, its river and
        // melds below, yours to the bottom, the side strips' melds
        // top-anchored at row 4 (the wall below them keeps one row
        // of space above itself) — every anchor row is fixed for
        // this window.
        let top_river0 = 2usize;
        let top_meld0 = 2 + ro;
        let mid0 = 2 + ro + mo;
        let you_label0 = hi - ro - mo;
        let you_river0 = you_label0 + 1;
        let meld0 = hi - mo + 1;
        // The side wall's first row: below the side meld band
        // (rows `4..=3 + sm`) and the space row (`4 + sm`).
        let side_wall0 = 5 + sm;

        // The side walls' overflow is bounded to one column per side:
        // beyond that, a long river in a deep game would eat the
        // center (the clear region below). The walls show their most
        // recent `strip + one overflow column` tiles; the older ones
        // are still narrated in the feed. Every center-region element
        // (the opposite river/melds, the zone block, the feed, your
        // label/river/melds) is constrained to the clear region (the
        // center minus the reserved overflow columns), so none of
        // them can spill into an overflow column.
        const MAX_OVERFLOW_COLS: usize = 1;
        let cs = 2 + strip_w;
        // A zero budget (`per_col == 0`) shows no wall tiles at all
        // (the river stays narrated in the feed) — a tile that does
        // not fit its row budget would render into the space above
        // the wall.
        let ov_cols_l = if per_col == 0 {
            0
        } else {
            obs.rivers[left.index()]
                .len()
                .saturating_sub(strip_cols * per_col)
                .div_ceil(per_col)
                .min(MAX_OVERFLOW_COLS)
        };
        let ov_cols_r = if per_col == 0 {
            0
        } else {
            obs.rivers[right.index()]
                .len()
                .saturating_sub(strip_cols * per_col)
                .div_ceil(per_col)
                .min(MAX_OVERFLOW_COLS)
        };
        let ovl_zone = wall_stride * ov_cols_l;
        let ovr_zone = wall_stride * ov_cols_r;
        let zone_avail = cw.saturating_sub(ovl_zone).saturating_sub(ovr_zone).max(1);
        // The most recent tiles each side wall may show (the strip
        // plus its bounded overflow), oldest dropped beyond that.
        let show_l = obs.rivers[left.index()]
            .len()
            .min((strip_cols + ov_cols_l) * per_col);
        let show_r = obs.rivers[right.index()]
            .len()
            .min((strip_cols + ov_cols_r) * per_col);

        // The top and bottom seats: their rivers (full board tiles in
        // the card tier, compact code lines in the compact tier) and
        // their melds (tile groups while they fit, compact text
        // otherwise). The side seats' melds are bordered board tiles
        // (one group per row band, wrapped to the strip) in the card
        // tier, compact text in the compact tier.
        let (opp_river, you_river): (Vec<String>, Vec<String>) = if card_rivers {
            (
                tiles::river_tile_rows(
                    &obs.rivers[opposite.index()],
                    scheme,
                    cw,
                    tail_of(opposite),
                ),
                tiles::river_tile_rows(&obs.rivers[you.index()], scheme, cw, tail_of(you)),
            )
        } else {
            (
                self.river_code_rows(&obs.rivers[opposite.index()], cw, tail_of(opposite)),
                self.river_code_rows(&obs.rivers[you.index()], cw, tail_of(you)),
            )
        };
        // The river band holds `river_max` discards (`ro` lines); an
        // exhausted game's river runs longer, so keep only the most
        // recent `ro` lines (the band's height) — the older discards
        // stay narrated in the feed, and the bands do not move.
        let trim_river = |mut v: Vec<String>| {
            if v.len() > ro {
                v = v.split_off(v.len() - ro);
            }
            v
        };
        let opp_river = trim_river(opp_river);
        let you_river = trim_river(you_river);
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
        // The side seats' melds in their own band (always on —
        // empty for a side seat with no exposed meld): bordered
        // board tiles in the card tier, compact text in the compact
        // tier, both wrapped to the strip.
        let m_l = if card_rivers {
            tiles::side_meld_tile_rows(&melds_of(left), scheme, strip_w)
        } else {
            self.meld_text_rows(&melds_of(left), scheme, strip_w)
        };
        let m_r = if card_rivers {
            tiles::side_meld_tile_rows(&melds_of(right), scheme, strip_w)
        } else {
            self.meld_text_rows(&melds_of(right), scheme, strip_w)
        };
        let label_l = tiles::wrap_cells(&label_of(left), strip_w, 0);
        let label_r = tiles::wrap_cells(&label_of(right), strip_w, 0);

        let mut cells = Vec::new();
        // The top border carries only the hand header (centered);
        // every seat's state lives inside the box — the opposite
        // seat's label in row 1, the side seats' in their strips.
        // (The wall's count lives with the wall back in the middle
        // zone.)
        cells.push(self.header_border(&obs, w));
        // The opposite seat's state, inside the box: its label
        // pinned to row 1 (the top border no longer carries it).
        cells.push(cell_centered(
            1,
            self.seat_label(&obs, opposite, false, obs.scores[opposite.index()]),
            w,
        ));
        // The opposite seat, pinned to the top: the river
        // top-anchored in its band, the melds top-anchored in their
        // band — none of these rows moves as tiles are added.
        let clear_col0 = cs + ovl_zone;
        for (i, row) in opp_river.iter().enumerate() {
            cells.push(cell_centered_in(
                top_river0 + i,
                row.clone(),
                clear_col0,
                zone_avail,
            ));
        }
        for (i, row) in m_op.iter().enumerate() {
            cells.push(cell_centered_in(
                top_meld0 + i,
                row.clone(),
                clear_col0,
                zone_avail,
            ));
        }
        // The zone block in its fitted form, vertically centered in
        // the zone's top part — fully centered, and still, because
        // the zone and the feed slice are fixed. (The fit already
        // chose the richest form the top part holds; when even the
        // back alone would not fit, the zone stays empty and the
        // bands, not the zone, are the frame's minimum.) The block
        // must also fit the zone's *clear* width (the center minus
        // the side walls' overflow columns, which print over the
        // zone): when the richest form that fits the height is too
        // wide, it degrades (full tile, then the one-line discard,
        // then the back alone) until its rows sit clear of the walls.
        let ladder: [ZoneVariant; 3] = [ZoneVariant::Full, ZoneVariant::Line, ZoneVariant::Back];
        let start = match variant {
            ZoneVariant::Full => 0,
            ZoneVariant::Line => 1,
            ZoneVariant::Back => 2,
        };
        let form_rows = |v: ZoneVariant| -> usize {
            match v {
                ZoneVariant::Full => rows_per + 1 + rows_per,
                ZoneVariant::Line => rows_per + 1,
                ZoneVariant::Back => rows_per,
            }
        };
        let mut zone: Vec<String> = Vec::new();
        for &v in &ladder[start..] {
            if t < form_rows(v) {
                continue; // the top part is too short for this form
            }
            let z = self.zone_rows(wall_n, last, scheme, v, emphasize, pulse);
            let zw = z.iter().map(|r| tiles::cells(r)).max().unwrap_or(0);
            if zw <= zone_avail {
                zone = z;
                break;
            }
            // The form is wider than the clear region (the side
            // walls' overflow columns print over the zone): degrade
            // to the next smaller form. When even the back alone
            // does not fit, the zone stays empty and serves the
            // feed alone (the same degradation the height vetoes
            // apply — the bands, not the zone, are the minimum).
        }
        let v_off = t.saturating_sub(zone.len()) / 2;
        let zw = zone.iter().map(|r| tiles::cells(r)).max().unwrap_or(0);
        // The block's anchor is the tile back — its left edge is the
        // block's column 0 (the rows are left-aligned on it): center
        // the back in the clear region, clamped so the widest row
        // (the back's middle row with the count, or a label) never
        // overflows the region (the ladder vetted `zw <=
        // zone_avail`).
        let back_w = tiles::tile_back(scheme)
            .iter()
            .map(|r| tiles::cells(r))
            .max()
            .unwrap_or(0);
        let block_left = ((zone_avail - back_w) / 2).min(zone_avail - zw);
        let zone_col0 = cs + ovl_zone + block_left;
        for (i, row) in zone.iter().enumerate() {
            cells.push(Cell::new(zone_col0, mid0 + v_off + i, row.clone()));
        }
        // The feed: the most recent lines in the zone's fixed bottom
        // slice, wrapped to the clear region so it never reaches
        // under the side strips or an overflow column.
        let start = self.feed.len().saturating_sub(feed_n);
        for (i, line) in self.feed[start..].iter().enumerate() {
            let first = tiles::wrap_cells(line, zone_avail, 0)
                .into_iter()
                .next()
                .unwrap_or_default();
            let fw = tiles::cells(&first);
            let col = cs + ovl_zone + zone_avail.saturating_sub(fw) / 2;
            cells.push(Cell::new(col, mid0 + t + i, first.dim().to_string()));
        }
        // Your seat, pinned to the bottom of the content zone: the
        // label, then the river and melds top-anchored in their
        // fixed bands — your river does not move as the opposite
        // seat's grows.
        let mut you_label = self.seat_label(&obs, you, true, obs.scores[you.index()]);
        if on_turn == Some(you) {
            you_label = you_label.bold().to_string();
        }
        // Constrained to the clear region (the center minus the rare
        // overflow columns beside the strips), exactly like the zone
        // block and the feed — a full-window centering would spill the
        // unbounded label into the side strips at a narrow window, and
        // the river rows into an overflow column in an exhausted game.
        cells.push(cell_centered_in(
            you_label0, you_label, clear_col0, zone_avail,
        ));
        for (i, row) in you_river.iter().enumerate() {
            cells.push(cell_centered_in(
                you_river0 + i,
                row.clone(),
                clear_col0,
                zone_avail,
            ));
        }
        for (i, row) in m_you.iter().enumerate() {
            cells.push(cell_centered_in(
                meld0 + i,
                row.clone(),
                clear_col0,
                zone_avail,
            ));
        }
        // The side strips: the labels in a fixed two-row block below
        // the opposite label row, the melds top-anchored at row 4,
        // and the vertical wall top-anchored below them (one row of
        // space between the meld band's bottom and the wall's top).
        for (i, line) in label_l.iter().take(2).enumerate() {
            cells.push(Cell::new(2, 2 + i, line.clone()));
        }
        let ids_l = &obs.rivers[left.index()][obs.rivers[left.index()].len() - show_l..];
        let main_l = ids_l.len().min(strip_cols * per_col);
        // The river's newest tile sits in the overflow column when
        // there is one — the emphasis rides that slice, not the main
        // wall.
        let tail_l = tail_of(left);
        let tail_main_l = tail_l.filter(|_| ids_l.len() <= main_l);
        let (l_wall, _) = if card_rivers {
            tiles::river_tile_wall(&ids_l[..main_l], scheme, per_col, tail_main_l)
        } else {
            tiles::river_chip_wall(&ids_l[..main_l], per_col, tail_main_l)
        };
        for (i, row) in l_wall.iter().enumerate() {
            cells.push(Cell::new(2, side_wall0 + i, row.clone()));
        }
        // The bounded overflow: the wall's most recent tiles beyond the
        // strip's capacity take one extra column beside the strip,
        // top-anchored in the wall band — the feed's slice and the zone
        // block stay clear (the fit check reserved their rows and
        // cells). A zero budget shows no wall tiles at all — the
        // overflow included (its `per_col` would clamp back to one and
        // render the whole river into the clear region).
        if per_col > 0 && main_l < ids_l.len() {
            let (extra, _) = if card_rivers {
                tiles::river_tile_wall(&ids_l[main_l..], scheme, per_col, tail_l)
            } else {
                tiles::river_chip_wall(&ids_l[main_l..], per_col, tail_l)
            };
            for (i, row) in extra.iter().enumerate() {
                cells.push(Cell::new(
                    2 + strip_cols * wall_stride,
                    side_wall0 + i,
                    row.clone(),
                ));
            }
        }
        // Top-anchored at row 4 (below the side seats' two label
        // rows): the wall's first row (`5 + sm`) starts one row
        // below the band's bottom, so the space stays clear of both.
        for (i, row) in m_l.iter().enumerate() {
            cells.push(Cell::new(2, 4 + i, row.clone()));
        }
        for (i, line) in label_r.iter().take(2).enumerate() {
            cells.push(cell_right(2 + i, line, w));
        }
        let ids_r = &obs.rivers[right.index()][obs.rivers[right.index()].len() - show_r..];
        let main_r = ids_r.len().min(strip_cols * per_col);
        // The tail emphasis rides the overflow column when there is
        // one (the newest tile is the river's last, past the main
        // wall's capacity) — the same split as the left wall.
        let tail_r = tail_of(right);
        let tail_main_r = tail_r.filter(|_| ids_r.len() <= main_r);
        let (r_wall, _) = if card_rivers {
            tiles::river_tile_wall(&ids_r[..main_r], scheme, per_col, tail_main_r)
        } else {
            tiles::river_chip_wall(&ids_r[..main_r], per_col, tail_main_r)
        };
        for (i, row) in r_wall.iter().enumerate() {
            cells.push(cell_right(side_wall0 + i, row, w));
        }
        if per_col > 0 && main_r < ids_r.len() {
            let (extra, _) = if card_rivers {
                tiles::river_tile_wall(&ids_r[main_r..], scheme, per_col, tail_r)
            } else {
                tiles::river_chip_wall(&ids_r[main_r..], per_col, tail_r)
            };
            for (i, row) in extra.iter().enumerate() {
                cells.push(Cell::new(
                    w - 2 - strip_w - ov_cols_r * wall_stride,
                    side_wall0 + i,
                    row.clone(),
                ));
            }
        }
        for (i, row) in m_r.iter().enumerate() {
            cells.push(cell_right(4 + i, row, w));
        }
        // The table's box always spans the full terminal height: the
        // vertical borders run through every row below the header
        // (the action area sits inside them, placed by the frame
        // renderers), and the bottom border is the last row.
        for row in 1..=h.saturating_sub(2) {
            cells.push(Cell::new(0, row, "│"));
            cells.push(Cell::new(w - 1, row, "│"));
        }
        cells.push(Cell::new(
            0,
            h - 1,
            format!("└{}┘", "─".repeat(w.saturating_sub(2))),
        ));
        // The middle zone's height: the wall block's top part plus
        // the feed's slice (the fit keeps `t + feed_n == cm`).
        Ok(PassOut {
            cells,
            h,
            zone: t + feed_n,
        })
    }

    /// The human's prompt frame: the card table (the three
    /// opponents relative to you — opposite across the top, the side
    /// seats' rivers as vertical tile walls — your seat across the
    /// bottom; the wall back with its count and the last discard
    /// beneath it in the middle), its box spanning the full terminal
    /// height, and the
    /// action area drawn inside the box above the bottom border: a
    /// flashed error, the note (two wrapped lines — a third is cut
    /// with a "…"), the hand (claims phase only — on your turn the
    /// selector *is* the hand, and its compact form marks a
    /// truncation the same way), the selector, and the key help.
    ///
    /// The table's bands are budgeted for the reserved action area
    /// (the worst-case height of the play frames — backlog II #4),
    /// so the bottom band stays put when the phase changes; the
    /// frame's own (shorter) content is drawn bottom-pinned in the
    /// reserved area, leaving the spare rows empty. Returns the
    /// frame's cells (the caller draws them), or the resize notice
    /// when no reservation — and not the frame's own height — fits.
    #[allow(clippy::too_many_arguments)] // a full-frame renderer: each input is distinct
    fn select_frame(
        &mut self,
        engine: &Engine,
        note: &str,
        sel: &mut Selector,
        buffer: &str,
        error: &Option<String>,
        hand_is_selector: bool,
        claim_flash: Option<bool>,
        confirming: bool,
    ) -> Vec<Cell> {
        let w = self.term_w;
        let h = self.term_h;

        // Measure the action area (below the table) before placing it.
        let wrap = w.saturating_sub(4);
        // The hand's tile mode follows the current width (a live
        // resize can make the big tiles no longer fit, or fit again).
        sel.refresh_mode(wrap);
        let (sel_rows, caret) = sel.layout(wrap);
        let mut note_wrap = tiles::wrap_cells(note, wrap, 0);
        let note_rows = note_wrap.len().min(2);
        // Mark a silent truncation (backlog #7): a third wrapped
        // line would cost a row the bands may not have, so the last
        // kept line carries a "…" when more follows.
        if note_wrap.len() > 2 {
            note_wrap[1].push_str(" …");
        }
        let (hand_rows, hand_big) = if hand_is_selector {
            (Vec::new(), false)
        } else {
            self.hand_rows(engine, wrap)
        };
        // The tenpai readout: between turns (the human's 13-tile
        // state) the waits are a green note line above the hand. The
        // engine's query is defined only for the 13-tile state — a
        // 14-tile in-turn seat (the selector frame) returns [] — so
        // it is computed unconditionally and shows up exactly when
        // the human is one draw from a win. Scheme-aware, wrapped.
        let mut tenpai_wrap: Vec<String> = {
            let waits = engine.tenpai(self.viewer());
            if waits.is_empty() {
                Vec::new()
            } else {
                let tiles = waits
                    .iter()
                    .map(|k| tiles::feed_tile(*k, self.glyphs))
                    .collect::<Vec<_>>()
                    .join(" ");
                tiles::wrap_cells(
                    &format!("{} — waits {}", "tenpai".green().bold(), tiles),
                    wrap,
                    0,
                )
            }
        };
        let actual = usize::from(error.is_some())
            + note_rows
            + hand_rows.len()
            + sel_rows.len()
            + usize::from(caret.is_some())
            + tenpai_wrap.len()
            + 1; // the status row
        let (mut cells, _) = match self.card_table_reserved(engine, actual, false) {
            Ok(t) => t,
            Err((rw, rh)) if tenpai_wrap.is_empty() => {
                return self.notice_req_cells(rw, rh);
            }
            Err(_) => {
                // The tenpai line pushed the table past its fit: drop
                // the readout and retry, so it degrades rather than
                // the frame failing on a tight window.
                let dropped = tenpai_wrap.len();
                tenpai_wrap.clear();
                match self.card_table_reserved(engine, actual - dropped, false) {
                    Ok(t) => t,
                    Err((rw, rh)) => return self.notice_req_cells(rw, rh),
                }
            }
        };
        if w < MIN_W {
            return self.notice_req_cells(MIN_W, MIN_H);
        }
        // The table's box spans the full terminal height; the action
        // area is drawn inside it, directly above the bottom border,
        // bottom-pinned in the reserved area (the status row on
        // row `h - 2`, the table's bands above the reservation's
        // top).
        let action_top = h.saturating_sub(1 + actual);
        let mut r = action_top;
        if let Some(err) = error {
            cells.push(Cell::new(2, r, err.as_str().red().to_string()));
            r += 1;
        }
        for nline in note_wrap.iter().take(note_rows) {
            // The claim flash: the prompt pulses bold (on) ↔ dim (off)
            // to draw the eye; a still prompt (no flash) keeps the
            // note's own colors.
            let styled = match claim_flash {
                Some(true) => nline.as_str().bold().to_string(),
                Some(false) => nline.as_str().dim().to_string(),
                None => nline.clone(),
            };
            cells.push(Cell::new(2, r, styled));
            r += 1;
        }
        for tline in &tenpai_wrap {
            cells.push(Cell::new(2, r, tline.clone()));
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
        // The status row: the key help, phase-aware (backlog II #14),
        // or the typed command. The row serves three phases with
        // different keys — the in-turn discard, the claims window,
        // and the tsumo/win confirm (whose esc/q go BACK, not quit).
        let status = if buffer.is_empty() {
            select_status(confirming, hand_is_selector, w)
                .dim()
                .to_string()
        } else {
            // A soft (reversed) caret marks the insertion point —
            // the real cursor is hidden for the whole TUI. It sits
            // where the trailing spaces used to be, so the line's
            // total width is unchanged.
            format!(
                "{prefix} {caret} {hint}",
                prefix = format!("> {}", buffer).bold(),
                caret = " ".reverse(),
                hint = "  ⏎ submit · esc clear".dim()
            )
        };
        cells.push(Cell::new(1, h - 2, status));
        cells
    }

    /// The board between prompts: the card table, the last action as
    /// a dim note above the bottom border, and the hurry hint as the
    /// status row (the pacing frame shown while the AIs move).
    /// `status` overrides the status row (the terminal pause shows
    /// the final table with its own prompt), and `pulse` is the on
    /// phase of the short-wall count pulse (backlog #15) — `None` or
    /// `false` is the dim phase.
    fn board_frame(
        &mut self,
        engine: &Engine,
        note: &str,
        status: Option<&str>,
        pulse: Option<bool>,
    ) -> Vec<Cell> {
        let w = self.term_w;
        let h = self.term_h;
        if w < MIN_W {
            return self.notice_req_cells(MIN_W, MIN_H);
        }
        // The pacing frame's action area (note + status) is far
        // shorter than the play frames' worst case — the table
        // budgets the reservation anyway (backlog II #4), so the
        // bottom band stays put between the pacing beats and your
        // turn.
        let action_h = usize::from(!note.is_empty()) + 1; // note + status
        let (mut cells, _) = match self.card_table_reserved(engine, action_h, pulse == Some(true)) {
            Ok(t) => t,
            Err((rw, rh)) => return self.notice_req_cells(rw, rh),
        };
        let top = h.saturating_sub(1 + action_h);
        if !note.is_empty() {
            cells.push(Cell::new(2, top, note.to_string().dim().to_string()));
        }
        let status = status.unwrap_or(if w >= 54 {
            "any key to hurry the AIs · f the log · q quit"
        } else {
            "key hurry · f log · q quit"
        });
        cells.push(Cell::new(1, h - 2, status.dim().to_string()));
        cells
    }

    /// One beat of pacing after an AI move (the AIs otherwise play
    /// back-to-back and the human misses the hand — the default beat
    /// is 200 ms, zero with `--instant`): the board frame with the
    /// last action as the note. Any key hurries (skips the rest of
    /// the beat), `f` the log, `q` quits.
    ///
    /// While the wall is short (backlog #15), the beat also pulses
    /// the wall count bold ↔ dim on a 500 ms timer (the claim
    /// flash's period). A pulse timeout is NOT a hurry: the beat's
    /// remaining time runs on, and only a key (or the beat's end)
    /// leaves the loop — treating a pulse as a hurry would end the
    /// beat at the first pulse.
    fn pace(&mut self, engine: &Engine) {
        if self.ai_pace == Duration::ZERO {
            return;
        }
        let note = self.feed.last().cloned().unwrap_or_default();
        let wall_short = engine.observe(self.viewer()).wall.live_remaining <= 10;
        // The pulses are off by default: the count keeps its "!" mark
        // but stays still — `--flash` is what brings the pulse back
        // (the marker stays either way).
        let pulse_ok = wall_short && self.flash;
        let deadline = std::time::Instant::now() + self.ai_pace;
        let mut pulse_on = false;
        loop {
            let cells = self.board_frame(engine, &note, None, Some(pulse_ok && pulse_on));
            self.draw(&cells);
            let now = std::time::Instant::now();
            let beat_left = deadline.saturating_duration_since(now);
            let wait = if pulse_ok {
                Duration::from_millis(500).min(beat_left)
            } else {
                beat_left
            };
            match self.wait_key_timed(wait, None) {
                Waited::Key(Key::Q) | Waited::Key(Key::CtrlC) | Waited::End => {
                    self.quit = true;
                    return;
                }
                Waited::Key(Key::Log) => self.show_log(),
                Waited::Key(_) => return, // any other key hurries (incl. a stray P)
                Waited::Timeout => {
                    if pulse_ok && beat_left > Duration::ZERO {
                        pulse_on = !pulse_on;
                    }
                    if std::time::Instant::now() >= deadline {
                        return;
                    }
                }
            }
        }
    }

    /// The event log overlay (`f`): the whole feed, newest at the
    /// bottom, ↑/↓ to scroll, any other key closes. The feed keeps
    /// the whole match (the board frame shows the most recent three).
    fn show_log(&mut self) {
        let w = self.term_w;
        let h = self.term_h;
        // The header, a blank, the lines, the status: rows 1, 2,
        // 3..3+take-1, h-2 — the block fits strictly inside the box.
        let avail = h.saturating_sub(5);
        let total = self.feed.len();
        let take = avail.min(total);
        let max_back = total.saturating_sub(take);
        let mut back = 0usize; // lines back from the newest
        loop {
            let start = total - take - back;
            let mut cells = self.outer_box();
            let shown = if back == 0 && take == total {
                format!("event log — {total} lines (all)")
            } else {
                format!(
                    "event log — {}–{} of {} (newest at the bottom)",
                    start + 1,
                    start + take,
                    total
                )
            };
            cells.push(cell_centered(1, shown.bold().to_string(), w));
            for (i, line) in self.feed[start..start + take].iter().enumerate() {
                cells.push(Cell::new(2, 3 + i, line.clone().dim().to_string()));
            }
            cells.push(Cell::new(
                1,
                h - 2,
                "↑/↓ scroll · any other key to close".dim().to_string(),
            ));
            self.draw(&cells);
            let Some(key) = self.wait_key(None) else {
                return;
            };
            match key {
                Key::Up => back = (back + 1).min(max_back),
                Key::Down => back = back.saturating_sub(1),
                _ => return,
            }
        }
    }

    /// The fan glossary overlay (`?` on the result frame): every fan
    /// the engine can score, with its faan and a one-line gloss —
    /// the names the result frame prints (the Debug names, as
    /// rendered). Read top-down; ↑/↓ to scroll, any other key
    /// closes.
    fn show_fans(&mut self) {
        let w = self.term_w;
        let h = self.term_h;
        let wrap = w.saturating_sub(4);
        let mut lines: Vec<String> = Vec::new();
        for (name, faan, gloss) in FAN_GLOSSARY.iter() {
            lines.extend(styled_wrap(
                format!("{name:?} ({faan}) — {gloss}"),
                wrap,
                2,
                |s| s.dim().to_string(),
            ));
        }
        let avail = h.saturating_sub(5);
        let total = lines.len();
        let take = avail.min(total);
        let max_front = total.saturating_sub(take);
        let mut front = 0usize; // lines forward from the first
        loop {
            let shown = if front == 0 && take == total {
                format!("fan reference — {total} lines (all)")
            } else {
                format!(
                    "fan reference — lines {}–{} of {total}",
                    front + 1,
                    front + take
                )
            };
            let mut cells = self.outer_box();
            cells.push(cell_centered(1, shown.bold().to_string(), w));
            for (i, line) in lines[front..front + take].iter().enumerate() {
                cells.push(Cell::new(2, 3 + i, line.clone()));
            }
            cells.push(Cell::new(
                1,
                h - 2,
                "↑/↓ scroll · any other key to close".dim().to_string(),
            ));
            self.draw(&cells);
            let Some(key) = self.wait_key(None) else {
                return;
            };
            match key {
                Key::Down => front = (front + 1).min(max_front),
                Key::Up => front = front.saturating_sub(1),
                _ => return,
            }
        }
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
            // Mark a silent truncation (backlog #7): a third line
            // would cost a row the action area may not have, so the
            // last kept line carries a "…" when more follows.
            let truncated = rows.len() > 2;
            rows.truncate(2);
            if truncated {
                rows.last_mut().expect("two lines were kept").push_str(" …");
            }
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

    /// The classic terminal frame: the card table (your seat across
    /// the bottom, the wall back and the last discard in the middle)
    /// and the bottom-anchored reveal + next-hand prompt. Serves as
    /// the fallback when the hand-result frame's content does not
    /// fit the window.
    fn draw_terminal_frame(&mut self, engine: &Engine, outcome: &Outcome) {
        let w = self.term_w;
        let h = self.term_h;
        let reveal = self.terminal_lines(engine, outcome);
        let action_h = reveal.len() + 1; // the status row
        let (mut cells, _) = match self.card_table(engine, action_h, false) {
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
            "⏎ next hand · ? fans · q end the match".dim().to_string(),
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

    /// The hand-result frame (the terminal pause): every seat's
    /// concealed hand revealed as bordered board tiles (like the
    /// hand row on the card table), the outcome line, and the point
    /// transfers. A dedicated full-bleed frame rather than the card
    /// table — the table's job is done, and the review is a vertical
    /// list. The tiers degrade by fit (every hand as tiles → only
    /// the winner's hand as tiles → every hand in compact codes);
    /// when none fits the window, the classic terminal frame (the
    /// card table with the reveal lines) serves instead. Returns
    /// `true` when the rich frame was drawn (the table is hidden —
    /// the pause's `b` toggle can restore it), `false` when the
    /// classic terminal frame served (the table is already on
    /// screen).
    fn draw_result_frame(&mut self, engine: &Engine, outcome: &Outcome) -> bool {
        let w = self.term_w;
        let h = self.term_h;
        if w < MIN_W || h < 4 {
            self.draw_notice();
            return false;
        }
        let obs = engine.observe(self.viewer());
        // The prompt is pinned to the row above the bottom border;
        // the block gets the inner rows that remain.
        let avail = h.saturating_sub(3);
        let wrap = w.saturating_sub(4);
        let tiers = [ResultTier::All, ResultTier::Winner, ResultTier::Codes];
        let mut cells = None;
        for tier in tiers {
            if let Some(c) = self.result_cells(engine, outcome, &obs, wrap, avail, tier) {
                cells = Some(c);
                break;
            }
        }
        let Some(cells) = cells else {
            // The classic terminal frame is the card table itself —
            // the river and the last discard are already on screen,
            // so the `b` toggle has nothing to restore.
            self.draw_terminal_frame(engine, outcome);
            return false;
        };
        let mut all = self.outer_box();
        all.push(self.header_border(&obs, w));
        all.extend(cells);
        // The status row advertises the frame's own keys (`b` the
        // final table, `?` the fan glossary) — and degrades on narrow
        // windows like the other status rows.
        let status = if w >= 56 {
            "⏎ next hand · b final table · ? fans · q end the match"
        } else {
            "⏎ next hand · b table · ? fans · q end"
        };
        all.push(Cell::new(1, h - 2, status.dim().to_string()));
        self.draw(&all);
        true
    }

    /// The hand-result frame's content as positioned cells — the
    /// rows centered in the `avail_h` rows that start at row 1 — or
    /// `None` when it does not fit. The tier decides how the
    /// concealed hands are rendered (see [`ResultTier`]).
    fn result_cells(
        &self,
        engine: &Engine,
        outcome: &Outcome,
        obs: &sikwu::observation::Observation,
        wrap: usize,
        avail_h: usize,
        tier: ResultTier,
    ) -> Option<Vec<Cell>> {
        let state = engine.state();
        let wrap = wrap.max(8);
        // The post-hand scores: the entering scores plus this hand's
        // transfers. The match layer records them only after the
        // pause, so the observation still carries the entering
        // values (the card table shows those during play).
        let transfers: Option<[Points; 4]> = match outcome {
            Outcome::Win { transfers, .. } => Some(*transfers),
            Outcome::FalseWin { penalty, .. } => Some(*penalty),
            Outcome::Draw => None,
        };
        let scores: [Points; 4] = transfers
            .map(|t| [0usize, 1, 2, 3].map(|i| obs.scores[i] + t[i]))
            .unwrap_or(obs.scores);
        // The (false) winners come from the public terminal reveal
        // (the canonical hand and melds); everyone else's concealed
        // hand comes from the full state — a local-REPL convenience:
        // a networked client would never see the non-winners' tiles.
        let mut winner_seats: Vec<Seat> = Vec::new();
        if let Some(hands) = &obs.winner_hands {
            winner_seats = hands.iter().map(|h| h.winner).collect();
        }
        let hand_of = |seat: Seat| -> Vec<TileId> {
            if let Some(hand) = obs
                .winner_hands
                .as_ref()
                .and_then(|hands| hands.iter().find(|h| h.winner == seat))
            {
                return hand.hand.clone();
            }
            state.players[seat.index()]
                .hand
                .iter()
                .flat_map(|(kind, count)| {
                    (0..count).map(move |copy| TileId(kind_base(kind) + copy as u16))
                })
                .collect()
        };
        let melds_of = |seat: Seat| -> Vec<MeldView> {
            if let Some(hand) = obs
                .winner_hands
                .as_ref()
                .and_then(|hands| hands.iter().find(|h| h.winner == seat))
            {
                return hand.melds.clone();
            }
            state.players[seat.index()]
                .melds
                .iter()
                .map(|m| MeldView {
                    by: seat,
                    kind: m.kind,
                    tile: Some(m.tile),
                    source: m.source,
                })
                .collect()
        };
        // One seat's block: the label line, the hand line(s), and
        // the meld line (when the seat has melds). `board` renders
        // the hand as bordered board tiles.
        let block = |seat: Seat, board: bool| -> Vec<String> {
            let is_winner = winner_seats.contains(&seat);
            let mut label =
                self.seat_label(obs, seat, Some(seat) == self.human, scores[seat.index()]);
            if is_winner {
                label = format!("★ {label}");
            }
            let ids = hand_of(seat);
            let hand_rows = if board {
                // A revealed hand is not a river — no tail emphasis.
                tiles::river_tile_rows(&ids, self.glyphs, wrap, None)
            } else {
                tiles::tile_lines(&ids, self.glyphs, wrap)
            };
            let melds = melds_of(seat);
            let mut rows = vec![if is_winner {
                label.bold().to_string()
            } else {
                label.dim().to_string()
            }];
            rows.extend(hand_rows);
            if !melds.is_empty() {
                let text = melds
                    .iter()
                    .map(|m| tiles::meld_str(m, self.glyphs))
                    .collect::<Vec<_>>()
                    .join("  ");
                rows.extend(
                    tiles::wrap_cells(&text, wrap, 0)
                        .into_iter()
                        .map(|line| line.dim().to_string()),
                );
            }
            rows
        };
        let mut rows: Vec<String> = Vec::new();
        match outcome {
            Outcome::Win { winners, .. } => {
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
                    rows.extend(styled_wrap(
                        format!(
                            "★ {:?} WINS — {} faan ({}) — {} points",
                            winner.winner,
                            winner.total,
                            fans,
                            winner.points.to_json()
                        ),
                        wrap,
                        0,
                        |s| s.red().bold().to_string(),
                    ));
                }
            }
            Outcome::FalseWin { by, .. } => {
                rows.extend(styled_wrap(
                    format!(
                        "✗ {:?} declared a FALSE WIN (no winning shape, or below the minimum faan)",
                        by
                    ),
                    wrap,
                    0,
                    |s| s.yellow().to_string(),
                ));
            }
            Outcome::Draw => {
                rows.extend(styled_wrap(
                    "— draw — the wall ran out, no score change".to_string(),
                    wrap,
                    0,
                    |s| s.dim().to_string(),
                ));
            }
        }
        // The non-winners first (in seat order), then the (false)
        // winners' blocks — the frame is centered as a whole, so the
        // winner's block lands in the middle of the frame. The tier
        // decides who gets the bordered board tiles: every hand in
        // the `All` tier, only the winner in the `Winner` tier,
        // none in the `Codes` tier.
        for index in 0..4 {
            let seat = Seat::from_index(index).expect("a seat index is in 0..4");
            if winner_seats.contains(&seat) {
                continue;
            }
            rows.extend(block(seat, tier == ResultTier::All));
        }
        for seat in &winner_seats {
            rows.extend(block(*seat, tier != ResultTier::Codes));
        }
        match outcome {
            Outcome::Win { transfers, .. } => {
                rows.extend(styled_wrap(
                    format!(
                        "transfers: E {:+}  S {:+}  W {:+}  N {:+}",
                        transfers[0].to_json(),
                        transfers[1].to_json(),
                        transfers[2].to_json(),
                        transfers[3].to_json()
                    ),
                    wrap,
                    0,
                    |s| s.dim().to_string(),
                ));
            }
            Outcome::FalseWin { penalty, .. } => {
                rows.extend(styled_wrap(
                    format!(
                        "penalty: E {:+}  S {:+}  W {:+}  N {:+}",
                        penalty[0].to_json(),
                        penalty[1].to_json(),
                        penalty[2].to_json(),
                        penalty[3].to_json()
                    ),
                    wrap,
                    0,
                    |s| s.dim().to_string(),
                ));
                rows.push(
                    "(the false hand is replayed on the same wall — FR-M4)"
                        .dim()
                        .to_string(),
                );
            }
            Outcome::Draw => {}
        }
        if rows.len() > avail_h {
            return None;
        }
        let top = 1 + avail_h.saturating_sub(rows.len()) / 2;
        Some(
            rows.iter()
                .enumerate()
                .map(|(i, row)| cell_centered(top + i, row.clone(), self.term_w))
                .collect(),
        )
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
    ///
    /// A `tsumo` or `win` declaration asks for a second ⏎: a false
    /// win is the costliest slip (penalty + replay on the same wall),
    /// and the selection starts on the drawn tile, so one stray ⏎
    /// would declare. Any key but ⏎/`y` goes back to the selection;
    /// a *typed* tsumo/win skips the confirm (it is deliberate).
    fn selector_loop(
        &mut self,
        engine: &Engine,
        note: &str,
        sel: &mut Selector,
        hand_is_selector: bool,
    ) -> Option<Command> {
        let mut buffer = String::new();
        let mut error = self.last_error.take();
        // The pending tsumo/win declaration (see the function docs).
        let mut confirm: Option<Command> = None;
        // A claim/rob window is a decision: the discard is marked red
        // (see the middle zone) and — with `--flash` — the prompt
        // pulses bold ↔ dim on a timer to draw the eye. The pulses
        // are off by default: the prompt stays still in its own
        // colors (the red discard stays the marker either way). The
        // in-turn hand selector is left still — there is no window
        // to answer there.
        let flash =
            !hand_is_selector && !engine.observe(self.viewer()).my_claims.is_empty() && self.flash;
        let mut on = true;
        loop {
            let claim_flash = if flash { Some(on) } else { None };
            // A pending declaration replaces the note (it is the
            // decision being made).
            let note: String = match confirm {
                Some(Command::Tsumo { .. }) => {
                    "declare a tsumo? ⏎ again to confirm · esc to go back".to_string()
                }
                Some(Command::Win { .. }) => {
                    "take that win? ⏎ again to confirm · esc to go back".to_string()
                }
                _ => note.to_string(),
            };
            let cells = self.select_frame(
                engine,
                &note,
                sel,
                &buffer,
                &error,
                hand_is_selector,
                claim_flash,
                confirm.is_some(),
            );
            self.draw(&cells);
            // The input buffer is the paste sink: a bracketed paste
            // lands in it whole (whitespace folded to single spaces).
            let waited = if flash {
                self.wait_key_timed(Duration::from_millis(500), Some(&mut buffer))
            } else {
                match self.wait_key(Some(&mut buffer)) {
                    Some(k) => Waited::Key(k),
                    None => Waited::End,
                }
            };
            if let Waited::Timeout = waited {
                on = !on; // the pulse
                continue;
            }
            if let Waited::End = waited {
                return None;
            }
            let key = match waited {
                Waited::Key(k) => k,
                _ => unreachable!("a timed wait resolves to a key or an end here"),
            };
            // A pending declaration consumes the key: ⏎/y declares,
            // any other key cancels and goes back to the selection.
            // Esc, q, and Ctrl-C do NOT fall through to the normal
            // handling — with the buffer empty they would quit the
            // game, but the confirm note promises "esc to go back".
            // Other keys keep their normal effect (an arrow moves the
            // selection, a typed character lands in the buffer, …).
            if let Some(cmd) = confirm {
                if matches!(key, Key::Enter | Key::Char('y') | Key::Char('Y')) {
                    return Some(cmd);
                }
                confirm = None;
                if matches!(key, Key::Esc | Key::Q | Key::CtrlC) {
                    continue;
                }
            }
            match key {
                Key::Left => {
                    sel.move_left();
                    error = None;
                }
                Key::Char('1') | Key::Char('2') | Key::Char('3') => {
                    // A claim option by position (backlog #9): in a
                    // claims window the selector is short and
                    // numbered, so a digit picks the n-th entry
                    // (⏎ plays it). A digit typed into the buffer is
                    // never a command token — the parser takes
                    // letter verbs and tile codes — so a bare digit
                    // here always means the selector. A digit past
                    // the last entry stays a typed character.
                    let ch = match key {
                        Key::Char('1') => '1',
                        Key::Char('2') => '2',
                        _ => '3',
                    };
                    let n = ch as usize - '1' as usize;
                    if n < sel.items.len() && buffer.is_empty() {
                        sel.selected = n;
                        return Some(sel.items[sel.selected].cmd);
                    }
                    buffer.push(ch);
                }
                Key::Right => {
                    sel.move_right();
                    error = None;
                }
                Key::Enter => {
                    if buffer.is_empty() {
                        let cmd = sel.items[sel.selected].cmd;
                        // A tsumo or a win asks for the second ⏎
                        // (above); the other moves play at once.
                        if matches!(cmd, Command::Tsumo { .. } | Command::Win { .. }) {
                            confirm = Some(cmd);
                        } else {
                            return Some(cmd);
                        }
                    } else {
                        match repl::parse_free_form(&buffer, &sel.commands()) {
                            Ok(cmd) => return Some(cmd),
                            // The error names the specific slip
                            // (unknown verb, the expected form, the
                            // tile not held, the command not legal
                            // now).
                            Err(e) => error = Some(e.to_string()),
                        }
                        buffer.clear();
                    }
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
                Key::CtrlC => {
                    // The abort signal: exactly Esc's contract —
                    // clear the typed text, quit when it is empty.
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
                Key::Log => {
                    if buffer.is_empty() {
                        self.show_log();
                    } else {
                        buffer.push('f');
                    }
                }
                Key::H => {
                    if buffer.is_empty() {
                        self.draw_help();
                        let _ = self.wait_key(None);
                    } else {
                        buffer.push('h');
                    }
                }
                Key::WallPulse => {
                    // The pulse is driven by `pace`'s timer — the key
                    // exists so a stray `P` is not typed into the
                    // buffer (lowercase `p` starts `pass`).
                }
                Key::Tiles => {
                    if buffer.is_empty() {
                        self.cycle_scheme();
                        // The selector renders with the scheme it
                        // was built under — follow the new one (the
                        // tile mode re-derives from it on the next
                        // draw, as does the sticky pass choice).
                        sel.scheme = self.glyphs;
                    } else {
                        buffer.push('T');
                    }
                }
                Key::Up | Key::Down => {} // the selector moves horizontally only
                Key::Resize => {}         // the loop redraws at the new size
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
            TurnSource::Claim => "a claimed discard",
        };
        // One line at 76 cells or fewer — the note's height is part
        // of the table's fixed action area, and a wrapped note costs
        // a row the bands may not have. The drawn tile is carried by
        // its cyan border (and the preselection), not by the note.
        format!("it's your turn — {label} · discard one of your {n} tiles")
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
    /// hand fits on one row; otherwise as a single line. The mode is
    /// re-derived on every draw from the current width
    /// ([`Selector::refresh_mode`]), so a live resize switches it.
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

    /// The terminal pause: the hand-result frame (every hand
    /// revealed, the winner's in the center), ⏎/y for the next hand,
    /// q/n/Esc to end the match, and `b` to toggle the final card
    /// table (the river and the winning discard — the result frame
    /// hides the table, and the toggle restores it). Sets `quit`
    /// when the match ends.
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
        let mut show_table = false;
        loop {
            // The rich result frame hides the table; when it is up
            // and `b` was pressed, the final table is on screen
            // instead. (The classic terminal frame *is* the table,
            // so there is nothing to restore there.)
            let rich = self.draw_result_frame(engine, outcome);
            if show_table && rich {
                let cells = self.board_frame(
                    engine,
                    "the final table — b back to the result",
                    Some("b the result · ⏎ next hand · f the log · q end the match"),
                    None, // no pulse at the terminal pause
                );
                self.draw(&cells);
            }
            match self.wait_key(None) {
                Some(Key::Enter) | Some(Key::Char('y')) | Some(Key::Char('Y')) => return,
                Some(Key::Log) => self.show_log(),
                Some(Key::Q) | Some(Key::Char('n')) | Some(Key::Esc) | Some(Key::CtrlC) | None => {
                    self.quit = true;
                    return;
                }
                Some(Key::Char('b')) | Some(Key::Char('B')) => show_table = !show_table,
                // The fan glossary: the names the frame prints, with
                // their faan and a one-line gloss each.
                Some(Key::Char('?')) => self.show_fans(),
                Some(_) => {}
            }
        }
    }

    /// Drive one hand to its terminal outcome through the TUI.
    /// `None` if the user left mid-hand (`quit` and `quit_mid_hand`
    /// are set).
    fn play_hand_tui(&mut self, engine: &mut Engine) -> Option<Outcome> {
        loop {
            // A quit from a pause (q / a failed key read) ends the
            // hand without pretending it was played.
            if self.quit {
                self.quit_mid_hand = true;
                return None;
            }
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
                        self.pace(engine);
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
                            self.pace(engine);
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
            let dealer = setup.dealer;
            let (mut engine, deal) = Engine::begin_hand(setup)
                .unwrap_or_else(|e| panic!("the match's setup must always be valid: {e}"));
            // A fresh hand: the previous drawn-tile baseline and the
            // previous hand's last discard are gone.
            self.prev_hand.clear();
            self.last_drawn = None;
            self.last_discard = None;
            // The hand's banner in the event log (the board frame's
            // note and the `f` log both show it).
            self.feed_push(format!("══ hand {} — dealer {dealer:?} ══", self.hand_no));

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
    /// The welcome frame: ⏎ (or y) starts the match, q/Esc leaves.
    fn welcome(&mut self) -> bool {
        let seat = self.human.expect("the seat is chosen before the welcome");
        let scheme_note = match self.glyphs {
            Scheme::Box => "tile glyphs: box (compact codes 5m, E, Rd — T switches to english)",
            Scheme::English => "tile glyphs: english labels (T switches to compact box codes)",
        };
        loop {
            let w = self.term_w;
            let h = self.term_h;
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
                "h at any time: keys, tile colors, and the table layout"
                    .dim()
                    .to_string(),
                "⏎ start · q quit".dim().to_string(),
            ];
            // The block height depends on how the paragraphs wrap at
            // this width, so measure the real cells before centering.
            let paras_cells = paragraph_cells(0, w, &paras);
            let block_h = 1 + 1 + paras_cells.last().map(|c| c.row + 1).unwrap_or(0);
            let inner = h.saturating_sub(2);
            if w < MIN_W || block_h > inner {
                self.draw_notice();
                match self.wait_key(None) {
                    Some(Key::Q) | Some(Key::Esc) | Some(Key::CtrlC) | None => return false,
                    Some(_) => {}
                }
                continue;
            }
            // The block sits strictly inside the outer box: the
            // title, a blank, then the paragraphs (the player's
            // state first).
            let top = 1 + (inner - block_h) / 2;
            let mut cells = self.outer_box();
            // (The title is 41 cells: it must fit the inner width
            // of a 44-column window, the smallest supported one.)
            cells.push(cell_centered(
                top,
                "s i k w u  — Hong Kong mahjong (144 tiles)"
                    .bold()
                    .to_string(),
                w,
            ));
            // Shift the paragraph cells down to the block.
            for c in paras_cells {
                cells.push(Cell::new(c.col, c.row + top + 2, c.text));
            }
            self.draw(&cells);
            match self.wait_key(None) {
                Some(Key::Enter) | Some(Key::Char('y')) | Some(Key::Char('Y')) => return true,
                Some(Key::Q) | Some(Key::Esc) | Some(Key::CtrlC) | None => return false,
                Some(_) => {}
            }
        }
    }

    /// The key reference (press any key to continue). Strictly
    /// inside the outer box; the block is sized to fit a 24-line
    /// window, and on a too-short one it simply stops at the bottom
    /// border.
    fn draw_help(&self) {
        let w = self.term_w;
        let h = self.term_h;
        let mut content: Vec<(usize, usize, String)> = Vec::new();
        let mut r = 2usize;
        // The block is sized to fit a 24-line window at 80 columns
        // (the lines below are each one row wide at that width); on
        // a too-short or narrower window the block stops at the
        // bottom border, as before.
        content.push((2, r, "keys".bold().to_string()));
        r += 1;
        for plain in [
            "← / →      move the underbracket",
            "1 / 2 / 3  pick the n-th option (claims window)",
            "⏎          play the selected move · submit a typed command",
            "esc / ^c   clear the typed text (quit when the text is empty)",
            "f          the event log (any key closes it)",
            "T          switch the tile style (box ↔ english)",
            "h          this help · q leave the table",
        ] {
            for line in tiles::wrap_cells(plain, w.saturating_sub(6), 4) {
                content.push((1, r, line));
                r += 1;
            }
        }
        r += 1;
        content.push((
            2,
            r,
            "type a command directly (the engine stays the arbiter)"
                .bold()
                .to_string(),
        ));
        r += 1;
        for plain in [
            "d 5m · tsumo · win · pung · chow 6d 7d 8d · kong c|a|o 4s · pass",
            "the code you read works (5m, 8p, E, Rd) — the wire names (5d, Red) too",
            "pasting a command works too — it lands in the line whole",
        ] {
            for line in tiles::wrap_cells(plain, w.saturating_sub(6), 4) {
                content.push((1, r, line));
                r += 1;
            }
        }
        r += 1;
        content.push((2, r, "tiles".bold().to_string()));
        r += 1;
        for plain in [
            "cyan border — the tile you just drew (shown last, preselected)",
            "bold white border — that seat's most recent discard",
            "yellow border — your selection · red, bold — the discard under claim",
            "a green tenpai line — one draw from a win",
            "the claim prompt — bold red; pulsing bold ↔ dim with --flash",
            "the wall count — × N, plain dim; × N ! when ≤ 10 tiles remain",
            "pulses are off by default — --flash brings them back (the marks stay either way)",
        ] {
            for line in tiles::wrap_cells(plain, w.saturating_sub(6), 4) {
                content.push((1, r, line));
                r += 1;
            }
        }
        r += 1;
        content.push((
            2,
            r,
            "a tsumo or a win asks for a second ⏎ (any other key goes back)".to_string(),
        ));
        r += 1;
        content.push((2, r, "the result frame".bold().to_string()));
        r += 1;
        for plain in [
            "reveals every hand; b toggles the final card table (the river, the winning discard)",
            "? the fan glossary — every fan the frame can print, with its faan",
            "⏎ (or y) the next hand · q / n / esc end the match",
            "1/2/3 pick the n-th claim option in a claims window",
        ] {
            for line in tiles::wrap_cells(plain, w.saturating_sub(6), 4) {
                content.push((1, r, line));
                r += 1;
            }
        }
        r += 1;
        content.push((2, r, "the table".bold().to_string()));
        r += 1;
        for plain in [
            "opposite across the top; your left-hand seat left, right-hand seat right",
            "play runs counter-clockwise — the right-hand seat plays before you",
        ] {
            for line in tiles::wrap_cells(plain, w.saturating_sub(6), 4) {
                content.push((1, r, line));
                r += 1;
            }
        }
        r += 1;
        content.push((2, r, "any key to continue".dim().to_string()));
        // A block that overflows the window used to lose its tail —
        // including the "any key to continue" hint — with no sign
        // that more exists. The marker takes the last row instead,
        // telling the reader both that the help continues and how to
        // close the frame (one content row gives way to it).
        let (limit, truncated) = help_fit(&content, h);
        let mut cells = self.outer_box();
        for (col, row, text) in content.iter().filter(|&&(_, r, _)| r < limit) {
            cells.push(Cell::new(*col, *row, text.clone()));
        }
        if truncated {
            let marker = if w >= 65 {
                "… more help — resize taller to see it all · any key to continue"
            } else {
                "… more help · any key to continue"
            };
            cells.push(Cell::new(1, h - 2, marker.yellow().to_string()));
        }
        self.draw(&cells);
    }

    /// The final standing line: the seats ranked by score (backlog
    /// #14) — ties share a rank, the next rank skips (1, 1, 3) —
    /// with the human's seat marked "you" (bold) and the others in
    /// the wind-blue direction word. Pure formatting over the match
    /// layer's own bookkeeping; the closing frame bolds it.
    pub(crate) fn ranked_scores(&self) -> String {
        let s = &self.match_.scores;
        let mut ranking: Vec<(usize, Points)> = (0..4).map(|i| (i, s[i])).collect();
        ranking.sort_by(|a, b| b.1.to_json().total_cmp(&a.1.to_json()).then(a.0.cmp(&b.0)));
        let mut rank_of = [0u8; 4];
        let mut rank: u8 = 0;
        for (pos, &(i, p)) in ranking.iter().enumerate() {
            if pos > 0 && p != ranking[pos - 1].1 {
                rank = (pos + 1) as u8;
            }
            rank_of[i] = rank.max(1); // the top rank is 1, never 0
        }
        (0..4)
            .map(|i| {
                let seat = Seat::from_index(i).expect("a seat index is in 0..4");
                let name = if self.human == Some(seat) {
                    "you".bold().to_string()
                } else {
                    format!("{:?}", seat).to_lowercase().blue().to_string()
                };
                format!("{}\u{2029}. {name} {}", rank_of[i], s[i].to_json())
            })
            .collect::<Vec<_>>()
            .join("  ")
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
        // The final standing: the seats ranked by score (backlog
        // #14) — ties share a rank, the next rank skips (1, 1, 3).
        // The human's seat is marked "you".
        body.push(self.ranked_scores().bold().to_string());
        body.push(format!("hands played: {}", self.match_.hands_played()));
        body.push("thanks for playing — press any key".dim().to_string());

        // A vertically centered block strictly inside the outer box:
        // the title, a blank, then the paragraphs (the final scores
        // — the player's state — included).
        let paras_cells = paragraph_cells(0, w, &body);
        let block_h = 1 + 1 + paras_cells.last().map(|c| c.row + 1).unwrap_or(0);
        let inner = h.saturating_sub(2);
        if w < MIN_W || block_h > inner {
            self.draw_notice();
            let _ = self.wait_key(None);
            return;
        }
        let top = 1 + (inner - block_h) / 2;
        let mut cells = self.outer_box();
        cells.push(cell_centered(
            top,
            "s i k w u  —  Hong Kong mahjong".bold().to_string(),
            w,
        ));
        // Shift the paragraph cells down to the block.
        for c in paras_cells {
            cells.push(Cell::new(c.col, c.row + top + 2, c.text));
        }
        self.draw(&cells);
        let _ = self.wait_key(None);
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

// ---------------------------------------------------------------------
// Layout regression tests (#12): the card table's geometry, driven
// headlessly with a fixed seed across a grid of terminal sizes. No
// process is spawned (a live-pty golden test could hang `cargo test`,
// which the no-unbounded-processes rule forbids); instead the pure
// renderer is exercised directly and its invariants asserted —
// including the #11 wall/meld separation, which is exactly a
// same-row, overlapping-column cell collision.
// ---------------------------------------------------------------------
#[cfg(test)]
mod layout_tests {
    use super::*;
    use sikwu::rules::Ruleset;
    use sikwu::session::Match;
    use sikwu::tile::Honor;
    use std::collections::{BTreeMap, BTreeSet};

    /// Pasted chunks are folded into the single-line buffer (#8):
    /// every whitespace run (pasted text often carries newlines)
    /// becomes one space, and a paste never leads with a space.
    #[test]
    fn paste_into_folds_whitespace() {
        let mut buffer = String::new();
        paste_into(&mut buffer, "  tsumo\n");
        assert_eq!(buffer, "tsumo ");
        paste_into(&mut buffer, "  kong   c 4s");
        assert_eq!(buffer, "tsumo kong c 4s");

        // A paste of nothing but whitespace leaves an empty buffer
        // empty.
        let mut empty = String::new();
        paste_into(&mut empty, " \n ");
        assert!(empty.is_empty());
    }

    /// Ctrl-C is the abort key, not a typed character: raw mode
    /// delivers it as the control character `\u{3}`, and it must map
    /// to `Key::CtrlC` — pushing it into the command buffer would type
    /// an invisible cell that only fails at submit time. Every other
    /// C0 control (Ctrl-D, Ctrl-L, …) is dropped, too.
    #[test]
    fn ctrl_c_maps_to_the_abort_key_and_controls_are_dropped() {
        use crossterm::event::{KeyEvent, KeyModifiers};
        let ctrl_c = KeyEvent::new(KeyCode::Char('\u{3}'), KeyModifiers::CONTROL);
        assert_eq!(to_key(&ctrl_c), Some(Key::CtrlC));
        for c in ['\u{1}', '\u{4}', '\u{8}', '\u{1b}'] {
            let ev = KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
            assert_eq!(to_key(&ev), None, "control char {c:?} is dropped");
        }
    }

    /// The compact tier's code rows mark the newest code (the last)
    /// bold — red+bold while it is the discard under claim (the zone
    /// block's claim line does the same) — and plain otherwise.
    #[test]
    fn code_rows_mark_the_newest_code() {
        let all = TileId::all();
        let ids: Vec<TileId> = [0, 4, 8].map(|i| all[i]).to_vec(); // 1p 2p 3p
        let r = test_repl(Seat::East, 80, 24, Scheme::Box);
        let rows = r.river_code_rows(&ids, 100, Some(Emphasis::Latest));
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0].ends_with(&tiles::code_styled(ids[2].kind()).bold().to_string()),
            "{:?}",
            rows[0]
        );
        let claim = r.river_code_rows(&ids, 100, Some(Emphasis::Claim));
        assert!(
            claim[0].ends_with(&tiles::code_styled(ids[2].kind()).red().bold().to_string()),
            "{:?}",
            claim[0]
        );
        let plain = r.river_code_rows(&ids, 100, None);
        assert!(plain[0].ends_with(&tiles::code_styled(ids[2].kind())));
        assert!(!plain[0].contains("\x1b[1m"), "no bold on a plain river");
    }

    /// A test-only Repl: a fixed-seed wall, a human at `human`, a
    /// `w × h` window, the given glyph scheme, no pacing.
    fn test_repl(human: Seat, w: usize, h: usize, scheme: Scheme) -> Repl {
        Repl {
            rng: repl::SplitMix64::new(0xC0FFEE),
            human: Some(human),
            match_: Match::new(
                Ruleset::default(),
                Seat::East,
                Honor::East,
                [Points::new(0); 4],
            ),
            last_wall: TileId::all(),
            hand_no: 1,
            prev_hand: Vec::new(),
            last_drawn: None,
            last_discard: None,
            glyphs: scheme,
            seed: 0xC0FFEE,
            feed: Vec::new(),
            quit: false,
            quit_mid_hand: false,
            last_error: None,
            term_w: w,
            term_h: h,
            sticky_pass: None,
            ai_pace: Duration::ZERO,
            flash: false,
        }
    }

    /// The layout invariants every card-table frame must satisfy:
    /// (1) every cell is inside the frame, and (2) no two cells claim
    /// an overlapping (column, row) region — the #11 wall-over-meld
    /// collision is exactly such a same-row overlap.
    fn assert_layout(cells: &[Cell], w: usize, h: usize) {
        for (i, c) in cells.iter().enumerate() {
            assert!(c.col < w, "cell {i} at col {col} ≥ width {w}", col = c.col);
            assert!(c.row < h, "cell {i} at row {row} ≥ height {h}", row = c.row);
        }
        // Group by row; within a row the column ranges must be disjoint.
        let mut by_row: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for c in cells {
            by_row
                .entry(c.row)
                .or_default()
                .push((c.col, tiles::cells(&c.text)));
        }
        for (row, spans) in by_row {
            let mut spans = spans;
            spans.sort_by_key(|&(col, _)| col);
            for pair in spans.windows(2) {
                let (a0, aw) = pair[0];
                let (b0, bw) = pair[1];
                let a1 = a0 + aw;
                let b1 = b0 + bw;
                assert!(
                    a1 <= b0,
                    "overlapping cells at row {row}: [{}:{}) and [{}:{})",
                    a0,
                    a1,
                    b0,
                    b1
                );
            }
        }
    }

    /// The plain text of a styled cell (its SGR escapes stripped —
    /// styled cells carry ANSI resets, so a styled substring check
    /// must run on the plain form).
    fn strip_ansi(s: &str) -> String {
        let mut out = String::new();
        let mut ch = s.chars().peekable();
        while let Some(c) = ch.next() {
            if c == '\x1b' {
                for c2 in ch.by_ref() {
                    if c2 == '[' {
                        continue; // CSI introducer, not a terminator
                    }
                    if ('@'..='~').contains(&c2) {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    /// Drive one hand headlessly to its terminal outcome (the AIs pick
    /// from `legal_commands` with the fixed-seed RNG), rendering the
    /// card table at every in-game state and asserting the layout
    /// invariants on each frame that fits.
    fn drive_hand(repl: &mut Repl, max_steps: usize) {
        let mut wall = TileId::all();
        repl.rng.shuffle(&mut wall);
        repl.last_wall = wall;
        let setup = repl.match_.next_setup(wall);
        let (mut engine, _deal) = Engine::begin_hand(setup)
            .unwrap_or_else(|e| panic!("the test's setup must be valid: {e}"));
        // The action area the selector frame reserves (note + status).
        let action_h = 2;
        let mut steps = 0usize;
        loop {
            steps += 1;
            assert!(
                steps <= max_steps,
                "hand did not terminate in {max_steps} steps"
            );
            match &engine.state().phase {
                Phase::InTurn { seat, .. } => {
                    if let Ok((cells, _)) = repl.card_table(&engine, action_h, false) {
                        assert_layout(&cells, repl.term_w, repl.term_h);
                    }
                    let commands = engine.legal_commands(*seat);
                    assert!(!commands.is_empty(), "a discard is always legal");
                    let cmd = repl.rng.pick(&commands);
                    let events = engine.apply(cmd).expect("legal_commands is never rejected");
                    if let Some(last) = events.iter().find_map(|e| match &e.kind {
                        EventKind::Discard { by, tile } => Some((*by, *tile)),
                        _ => None,
                    }) {
                        repl.last_discard = Some(last);
                    }
                }
                Phase::ClaimsOpen { .. } | Phase::RobKongClaims { .. } => {
                    if let Ok((cells, _)) = repl.card_table(&engine, action_h, false) {
                        assert_layout(&cells, repl.term_w, repl.term_h);
                    }
                    for index in 0..4 {
                        let seat = Seat::from_index(index).expect("a seat index is in 0..4");
                        if matches!(engine.state().phase, Phase::Terminal(_)) {
                            break;
                        }
                        let commands = engine.legal_commands(seat);
                        if commands.is_empty() {
                            continue;
                        }
                        let cmd = repl.rng.pick(&commands);
                        engine.apply(cmd).expect("legal_commands is never rejected");
                    }
                }
                Phase::Terminal(outcome) => {
                    // The final table (the result frame's `b` toggle,
                    // #5) is drawn on this phase too — it must hold
                    // the same invariants.
                    if let Ok((cells, _)) = repl.card_table(&engine, action_h, false) {
                        assert_layout(&cells, repl.term_w, repl.term_h);
                    }
                    repl.match_.record(outcome);
                    return;
                }
                _ => unreachable!("the engine's phase has exactly four forms"),
            }
        }
    }

    /// The side seats' exposed melds render in their strips: always
    /// on, as bordered board tiles in the card tier (the meld word
    /// over the group's tiles, wrapped to the strip's width) — the
    /// compact tier keeps the compact text. (The guard before that
    /// hid them whenever the strip was too narrow for a whole group
    /// line — which, at the strip's natural width, was always: the
    /// side strips showed walls and labels, but never melds.)
    #[test]
    fn side_melds_render_in_the_strips() {
        let mut repl = test_repl(Seat::East, 120, 40, Scheme::Box);
        let w = repl.term_w;
        let mut wall = TileId::all();
        let mut found = false;
        for _hand in 0..12 {
            repl.rng.shuffle(&mut wall);
            repl.last_wall = wall;
            let setup = repl.match_.next_setup(wall);
            let (mut engine, _deal) = Engine::begin_hand(setup)
                .unwrap_or_else(|e| panic!("the test's setup must be valid: {e}"));
            loop {
                // A side seat (for the East viewer: left is South,
                // right is North) with an exposed meld?
                let side = engine
                    .observe(Seat::East)
                    .melds
                    .iter()
                    .find(|m| matches!(m.by, Seat::South | Seat::North))
                    .cloned();
                if let Some(meld) = side {
                    if let Ok((cells, _)) = repl.card_table(&engine, 2, false) {
                        // The meld's tokens: the word (the first
                        // token of the compact string, minus its
                        // bracket) and the tile codes (a concealed
                        // kong's hidden tile is `??`).
                        let plain = strip_ansi(&tiles::meld_str(&meld, Scheme::Box));
                        let tokens: Vec<&str> =
                            plain.split(' ').filter(|tok| !tok.is_empty()).collect();
                        let word = tokens[0].trim_start_matches('[');
                        // The side strips' columns: the left strip
                        // starts at col 2 behind the border, the
                        // right ends at col w-2 — every cell whose
                        // column sits in either strip (a generous
                        // bound: the center's clear region starts a
                        // couple of columns past the strips).
                        let strip_text: String = cells
                            .iter()
                            .filter(|c| c.col < 22 || c.col >= w - 22)
                            .map(|c| strip_ansi(&c.text))
                            .collect::<Vec<_>>()
                            .join(" ");
                        assert!(
                            strip_text.contains(word),
                            "the side meld's {word:?} word is missing from the strips:\n{strip_text}"
                        );
                        for code in &tokens[1..] {
                            let code = code.trim_end_matches(']');
                            assert!(
                                strip_text.contains(code),
                                "the side meld's {code:?} tile is missing from the strips:\n{strip_text}"
                            );
                        }
                        // The card tier renders the meld as bordered
                        // board tiles (the compact tier would not
                        // carry a border at all).
                        assert!(
                            strip_text.contains('┌'),
                            "no bordered tile in the strips — the meld is not tile-rendered:\n{strip_text}"
                        );
                        found = true;
                        break;
                    }
                    // The table did not fit this state: keep stepping
                    // (the next frame may fit — the golden sweep
                    // covers the not-fit frames).
                }
                match &engine.state().phase {
                    Phase::Terminal(outcome) => {
                        repl.match_.record(outcome);
                        break; // no side meld this hand: the next one
                    }
                    Phase::InTurn { seat, .. } => {
                        let commands = engine.legal_commands(*seat);
                        let cmd = repl.rng.pick(&commands);
                        let events = engine.apply(cmd).expect("legal_commands is never rejected");
                        if let Some(last) = events.iter().find_map(|e| match &e.kind {
                            EventKind::Discard { by, tile } => Some((*by, *tile)),
                            _ => None,
                        }) {
                            repl.last_discard = Some(last);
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
                            let cmd = repl.rng.pick(&commands);
                            engine.apply(cmd).expect("legal_commands is never rejected");
                        }
                    }
                    _ => unreachable!("the engine's phase has exactly four forms"),
                }
            }
            if found {
                break;
            }
        }
        assert!(
            found,
            "no side meld appeared in 12 hands — the test's seed needs a different one"
        );
    }

    /// The side wall starts one row of space below the side meld
    /// band: the band is top-anchored at row 4 (rows `4..=3 + sm`),
    /// row `4 + sm` is always clear, and the wall's top-anchored
    /// block starts at row `5 + sm`. Pinned from the cells: in the
    /// left strip, column 2 carries the band's first tile row (row
    /// 5), the space row (clear), and the wall's first row.
    /// (The card tier's floor keeps every box group on one row, so
    /// the band's height is exactly `4 × the meld count`.)
    #[test]
    fn side_wall_starts_one_row_below_the_side_melds() {
        let mut repl = test_repl(Seat::East, 120, 40, Scheme::Box);
        let mut wall = TileId::all();
        let mut found = false;
        for _hand in 0..12 {
            repl.rng.shuffle(&mut wall);
            repl.last_wall = wall;
            let setup = repl.match_.next_setup(wall);
            let (mut engine, _deal) = Engine::begin_hand(setup)
                .unwrap_or_else(|e| panic!("the test's setup must be valid: {e}"));
            loop {
                let obs = engine.observe(Seat::East);
                // The left seat (South for the East viewer): a
                // discard (the wall is non-empty) and a meld (the
                // band is non-empty)?
                let has_discard = !obs.rivers[Seat::South.index()].is_empty();
                let left_melds = obs.melds.iter().filter(|m| m.by == Seat::South).count();
                let right_melds = obs.melds.iter().filter(|m| m.by == Seat::North).count();
                if has_discard && left_melds > 0 {
                    if let Ok((cells, _)) = repl.card_table(&engine, 2, false) {
                        let col2: BTreeSet<usize> =
                            cells.iter().filter(|c| c.col == 2).map(|c| c.row).collect();
                        // The card tier renders bordered tiles (the
                        // compact tier's chips carry no `┌` at all).
                        let card_tier = cells.iter().any(|c| strip_ansi(&c.text).contains('┌'));
                        if card_tier {
                            // The band's height: four rows per meld
                            // (word row + one tile row of three),
                            // the worse side seat's count.
                            let sm = 4 * left_melds.max(right_melds);
                            assert!(
                                col2.contains(&5),
                                "the meld band's first tile row (row 5) is missing at column 2"
                            );
                            assert!(
                                !col2.contains(&(4 + sm)),
                                "the space row (row {}) is not clear of the wall",
                                4 + sm
                            );
                            if col2.contains(&(5 + sm)) {
                                // The wall is present on screen,
                                // starting one row below the space.
                                found = true;
                                break;
                            }
                            // The wall's budget showed no tiles this
                            // frame: keep stepping for one where it
                            // does.
                        }
                    }
                    // The compact tier served this frame: keep
                    // stepping for a card-tier one.
                }
                if matches!(engine.state().phase, Phase::Terminal(_)) {
                    if let Phase::Terminal(outcome) = &engine.state().phase {
                        repl.match_.record(outcome);
                    }
                    break; // the hand is over: the next one
                }
                match &engine.state().phase {
                    Phase::InTurn { seat, .. } => {
                        let commands = engine.legal_commands(*seat);
                        let cmd = repl.rng.pick(&commands);
                        let events = engine.apply(cmd).expect("legal_commands is never rejected");
                        if let Some(last) = events.iter().find_map(|e| match &e.kind {
                            EventKind::Discard { by, tile } => Some((*by, *tile)),
                            _ => None,
                        }) {
                            repl.last_discard = Some(last);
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
                            let cmd = repl.rng.pick(&commands);
                            engine.apply(cmd).expect("legal_commands is never rejected");
                        }
                    }
                    _ => unreachable!("the engine's phase has exactly four forms"),
                }
            }
            if found {
                break;
            }
        }
        assert!(
            found,
            "no frame with a left-side wall and meld appeared in 12 hands — the test's seed needs a different one"
        );
    }

    /// The card tier's side meld tiles render on one row: the strip
    /// is forced wide enough to hold the widest group's full row of
    /// tiles (three, four for a kong), so a chow never renders as
    /// two tiles with one below (the wrap at the strip's natural
    /// two-column width, before the floor). Pinned by the exact
    /// bordered shape — the top border row plus the middle row
    /// carrying the chow's three tile codes.
    #[test]
    fn side_meld_tiles_render_on_one_row() {
        let mut repl = test_repl(Seat::East, 120, 40, Scheme::Box);
        let mut wall = TileId::all();
        let mut found = false;
        for _hand in 0..12 {
            repl.rng.shuffle(&mut wall);
            repl.last_wall = wall;
            let setup = repl.match_.next_setup(wall);
            let (mut engine, _deal) = Engine::begin_hand(setup)
                .unwrap_or_else(|e| panic!("the test's setup must be valid: {e}"));
            loop {
                // The left seat (South for the East viewer) with a
                // chow?
                let chow = engine
                    .observe(Seat::East)
                    .melds
                    .iter()
                    .find(|m| {
                        m.by == Seat::South && matches!(m.kind, sikwu::meld::MeldKind::Chow(_))
                    })
                    .cloned();
                if let Some(meld) = chow {
                    if let Ok((cells, _)) = repl.card_table(&engine, 2, false) {
                        // The cells' texts, placed at their columns,
                        // one string per row.
                        let mut grid: BTreeMap<usize, Vec<char>> = BTreeMap::new();
                        for c in &cells {
                            let text: Vec<char> = strip_ansi(&c.text).chars().collect();
                            let row = grid.entry(c.row).or_default();
                            if c.col + text.len() > row.len() {
                                row.resize(c.col + text.len(), ' ');
                            }
                            for (i, ch) in text.iter().enumerate() {
                                row[c.col + i] = *ch;
                            }
                        }
                        let rows: Vec<String> =
                            grid.into_values().map(|v| v.iter().collect()).collect();
                        // The card tier renders bordered tiles (the
                        // compact tier's chips carry no `┌` at all).
                        if rows.iter().any(|r| r.contains('┌')) {
                            let sikwu::meld::MeldKind::Chow(c) = &meld.kind else {
                                unreachable!("the frame's chow meld")
                            };
                            let [a, b, d] = c.tiles();
                            // The box tile is three rows tall: the
                            // top border, the code row, the bottom
                            // border — the chow's one row is the
                            // top border's row plus the code row
                            // beneath it.
                            let top = "┌──┐ ┌──┐ ┌──┐";
                            let mid = format!(
                                "│{}│ │{}│ │{}│",
                                tiles::code(a),
                                tiles::code(b),
                                tiles::code(d)
                            );
                            assert!(
                                rows.windows(2)
                                    .any(|w| w[0].contains(top) && w[1].contains(&mid)),
                                "no strip row holds the chow's three tiles on one line — the group is split:\n{}",
                                rows.join("\n")
                            );
                            found = true;
                            break;
                        }
                    }
                    // The compact tier served this frame: keep
                    // stepping for a card-tier one.
                }
                if matches!(engine.state().phase, Phase::Terminal(_)) {
                    if let Phase::Terminal(outcome) = &engine.state().phase {
                        repl.match_.record(outcome);
                    }
                    break; // the hand is over: the next one
                }
                match &engine.state().phase {
                    Phase::InTurn { seat, .. } => {
                        let commands = engine.legal_commands(*seat);
                        let cmd = repl.rng.pick(&commands);
                        let events = engine.apply(cmd).expect("legal_commands is never rejected");
                        if let Some(last) = events.iter().find_map(|e| match &e.kind {
                            EventKind::Discard { by, tile } => Some((*by, *tile)),
                            _ => None,
                        }) {
                            repl.last_discard = Some(last);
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
                            let cmd = repl.rng.pick(&commands);
                            engine.apply(cmd).expect("legal_commands is never rejected");
                        }
                    }
                    _ => unreachable!("the engine's phase has exactly four forms"),
                }
            }
            if found {
                break;
            }
        }
        assert!(
            found,
            "no card-tier frame with a left-side chow appeared in 12 hands — the test's seed needs a different one"
        );
    }

    /// The golden sweep: every seat × a grid of terminal sizes × a few
    /// hands (so the rivers grow and the side walls reach their
    /// boundary heights). Fixed seed ⇒ deterministic.
    #[test]
    fn card_table_layout_invariants_across_windows() {
        let sizes: [(usize, usize); 8] = [
            (44, 12),
            (44, 20),
            (52, 16),
            (60, 20),
            (80, 24),
            (80, 30),
            (100, 24),
            (120, 40),
        ];
        let seats = [Seat::East, Seat::South, Seat::West, Seat::North];
        let hands = 2;
        // Both glyph schemes: `T` switches between them at runtime
        // (backlog #13), so the english layout must hold the same
        // invariants — its tiles are far wider and take different
        // pass/wrap paths.
        for &scheme in [Scheme::Box, Scheme::English].iter() {
            for &seat in &seats {
                for &(w, h) in &sizes {
                    let mut repl = test_repl(seat, w, h, scheme);
                    for _ in 0..hands {
                        repl.hand_no += 1;
                        drive_hand(&mut repl, 400);
                    }
                }
            }
        }
    }

    /// The bottom band never moves when the phase changes (backlog
    /// II #4): a claims frame is a row or two taller than a discard
    /// frame (it shows the hand plus the claim selector), and the
    /// table budgets the action area's worst case, so the band's
    /// anchor is a function of the window and the pass alone. Drive
    /// hands until the human gets both frames — the your-turn
    /// discard frame and a claims frame on the same board (no meld
    /// exposed between the captures — a meld grows the band in
    /// place, its anchor staying put while the label rides up over
    /// the new rows) — and assert the "you" label sits on the same
    /// row in both. The window is the tightest width: there the
    /// two frames' heights differ the most (the english-width
    /// frames would be the same height, and the test would pass
    /// without the reservation).
    #[test]
    fn the_bottom_band_stays_put_across_phases() {
        let mut repl = test_repl(Seat::East, 44, 30, Scheme::Box);
        let viewer = repl.viewer();
        let label_row = |cells: &[Cell]| -> Option<usize> {
            cells
                .iter()
                .find(|c| strip_ansi(&c.text).starts_with("you (east)"))
                .map(|c| c.row)
        };
        for _hand in 0..50 {
            let mut wall = TileId::all();
            repl.rng.shuffle(&mut wall);
            let setup = repl.match_.next_setup(wall);
            let (mut engine, _deal) = Engine::begin_hand(setup)
                .unwrap_or_else(|e| panic!("the test's setup must be valid: {e}"));
            let mut your_turn_row: Option<usize> = None;
            let mut your_turn_melds: Option<usize> = None;
            let mut claims_row: Option<usize> = None;
            let mut steps = 0usize;
            loop {
                steps += 1;
                assert!(steps <= 300, "the hand must terminate");
                match &engine.state().phase {
                    Phase::InTurn { seat, source } => {
                        if Some(*seat) == repl.human && your_turn_row.is_none() {
                            let note = repl.in_turn_note(&engine, *seat, source);
                            let mut sel = repl.build_hand_selector(&engine, *seat);
                            let cells = repl.select_frame(
                                &engine, &note, &mut sel, "", &None,
                                true, // the selector is the hand
                                None, false,
                            );
                            your_turn_row = label_row(&cells);
                            assert!(your_turn_row.is_some(), "the you label renders");
                            your_turn_melds = Some(engine.observe(viewer).melds.len());
                        }
                        let commands = engine.legal_commands(*seat);
                        assert!(!commands.is_empty(), "a discard is always legal");
                        let cmd = repl.rng.pick(&commands);
                        engine
                            .apply(cmd)
                            .expect("a legal command is never rejected");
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
                            // The claims frame: the hand plus the
                            // claim selector — the frame a row or
                            // two taller than the discard frame.
                            if Some(seat) == repl.human
                                && claims_row.is_none()
                                && your_turn_row.is_some()
                                && Some(engine.observe(viewer).melds.len()) == your_turn_melds
                            {
                                let note = repl.claims_note(&engine);
                                let mut sel =
                                    Selector::new(commands.clone(), repl.glyphs, TileMode::Mini);
                                let cells = repl.select_frame(
                                    &engine, &note, &mut sel, "", &None,
                                    false, // the hand is shown separately
                                    None, false,
                                );
                                claims_row = label_row(&cells);
                                assert!(claims_row.is_some(), "the you label renders");
                            }
                            // The seat's answer. The human passes
                            // (the window stays closest to the
                            // captured board); the AIs take a random
                            // legal command — re-derived per seat,
                            // as the play loop does: the window may
                            // have closed on an earlier pass, and the
                            // legal set of the new phase (an InTurn
                            // discard) is what applies.
                            let cmd = if Some(seat) == repl.human {
                                commands
                                    .into_iter()
                                    .find(|c| matches!(c, Command::Pass { .. }))
                                    .expect("an eligible seat's claims include a pass")
                            } else {
                                repl.rng.pick(&commands)
                            };
                            engine
                                .apply(cmd)
                                .expect("a legal command is never rejected");
                        }
                    }
                    Phase::Terminal(_) => break,
                    _ => unreachable!("the engine's phase has exactly four forms"),
                }
            }
            if let (Some(you), Some(claims)) = (your_turn_row, claims_row) {
                assert_eq!(
                    you, claims,
                    "the bottom band's anchor moved between the discard frame \
                     (you label at row {you}) and the claims frame (row {claims})"
                );
                return;
            }
        }
        panic!("no hand offered a your-turn frame and a same-board claims frame");
    }

    /// The action-area reservation's components (backlog II #4):
    /// `(full, common)` — the worst-case play-frame height with and
    /// without the transient rows (the flashed error, the tenpai
    /// readout). Box: note 2 + hand 3 + selector 2 + caret 1 +
    /// status 1 = 9 common, 12 full. English: the hand is two
    /// truncated lines; the hand-as-selector is the greedy wrap of
    /// 14 fifteen-cell labels — `k` per row while `16k − 1 ≤ wrap`
    /// (two at the minimum width → 7 rows → 16/13; four at 76 →
    /// 13/10; seven at 116 → 11/8).
    #[test]
    fn the_action_reservation_covers_the_worst_case_frames() {
        assert_eq!(Repl::reserved_action_h(Scheme::Box, 40), (12, 9));
        assert_eq!(Repl::reserved_action_h(Scheme::Box, 200), (12, 9));
        assert_eq!(Repl::reserved_action_h(Scheme::English, 40), (16, 13));
        assert_eq!(Repl::reserved_action_h(Scheme::English, 76), (13, 10));
        assert_eq!(Repl::reserved_action_h(Scheme::English, 116), (11, 8));
    }

    /// A side river whose budget cannot hold a single column is not
    /// a table: the pass fails (the resize notice) rather than
    /// rendering a board whose side rivers are invisible — the fit
    /// predicate the action-area reservation (backlog II #4) makes
    /// reachable on tight windows. At the required height the table
    /// serves again and the layout invariants hold.
    ///
    /// The geometry: an 80×20 window, the box tier's full
    /// reservation (12 rows) as the action area. The band budget
    /// fits (the compact tier's river band is one line at the wide
    /// center), but the side wall's budget (`hi − 5 − sm` = 1 row)
    /// holds fewer rows than one column needs (2 compact, 3 card).
    /// The deal shows nothing in the strips — an empty river needs
    /// no column — so the pass serves; with non-empty side rivers
    /// it must fail.
    #[test]
    fn a_side_river_without_a_column_fails_the_pass() {
        let mut repl = test_repl(Seat::East, 80, 20, Scheme::Box);
        let mut wall = TileId::all();
        repl.rng.shuffle(&mut wall);
        let (mut engine0, _d0) =
            Engine::begin_hand(repl.match_.next_setup(wall)).expect("a valid setup");
        repl.card_table(&engine0, 12, false)
            .expect("the deal serves — the empty side rivers show nothing");
        // Drive (first legal discard, everyone passes the claims —
        // no melds, `sm` stays 0) until both side seats have
        // discarded. For the East human the side seats are South
        // (left) and North (right).
        let mut steps = 0usize;
        loop {
            steps += 1;
            assert!(steps <= 300, "the side rivers fill early in the hand");
            match &engine0.state().phase {
                Phase::InTurn { seat, .. } => {
                    let cmds = engine0.legal_commands(*seat);
                    engine0.apply(cmds[0]).expect("the first legal command");
                }
                Phase::ClaimsOpen { .. } | Phase::RobKongClaims { .. } => {
                    for index in 0..4 {
                        let seat = Seat::from_index(index).expect("a seat index is in 0..4");
                        if matches!(engine0.state().phase, Phase::Terminal(_)) {
                            break;
                        }
                        let cmds = engine0.legal_commands(seat);
                        if cmds.is_empty() {
                            continue;
                        }
                        engine0
                            .apply(*cmds.last().expect("pass is last in a claims window"))
                            .expect("pass is legal in a claims window");
                    }
                }
                Phase::Terminal(_) => {
                    panic!("the hand ended before the side rivers filled");
                }
                _ => unreachable!("the engine's phase has exactly four forms"),
            }
            let obs = engine0.observe(Seat::East);
            if !obs.rivers[1].is_empty() && !obs.rivers[3].is_empty() {
                // The side rivers are non-empty: the columnless pass
                // must fail now.
                let err = match repl.card_table(&engine0, 12, false) {
                    Ok(_) => panic!("the columnless pass must fail with non-empty side rivers"),
                    Err(e) => e,
                };
                assert_eq!(err.0, 80, "the width is unchanged: {err:?}");
                assert!(
                    err.1 > 20,
                    "the required height must be taller than the failing window: {err:?}"
                );
                // At the required height the table serves again and
                // the invariants hold.
                let mut tall = test_repl(Seat::East, 80, err.1, Scheme::Box);
                let (cells, _) = tall
                    .card_table(&engine0, 12, false)
                    .expect("the required height fits");
                assert_layout(&cells, 80, err.1);
                return;
            }
        }
    }
    // scratch probe — appended to layout_tests temporarily

    /// The wall count's short-wall marker (backlog #15): ≤ 10 live
    /// tiles (one seat's draw cycle) get the "!" — red+bold while a
    /// discard is under claim, yellow otherwise, bold on the pulse's
    /// on phase — and the full count's plain dim form beyond that.
    /// Driven headlessly through the real `zone_rows` path (the same
    /// one the board frame renders): the count rides the tile back's
    /// middle row, so the assertion reads row 1 of the `Back` block.
    #[test]
    fn wall_count_marks_the_short_wall() {
        // The plain-cell projection (ANSI stripped) for text checks;
        // the styled row itself is read for the bold-SGR checks.
        let plain = |s: &str| -> String {
            let mut out = String::new();
            let mut ch = s.chars().peekable();
            while let Some(c) = ch.next() {
                if c == '\x1b' {
                    for c2 in ch.by_ref() {
                        if c2 == '[' {
                            continue; // CSI introducer, not a terminator
                        }
                        if ('@'..='~').contains(&c2) {
                            break;
                        }
                    }
                } else {
                    out.push(c);
                }
            }
            out
        };
        let zone = |wall_n: usize, emphasize: bool, pulse: bool| -> Vec<String> {
            test_repl(Seat::East, 80, 24, Scheme::Box).zone_rows(
                wall_n,
                None,
                Scheme::Box,
                ZoneVariant::Back,
                emphasize,
                pulse,
            )
        };
        // Short (≤ 10): the "!" marker is present, in every phase.
        for (emphasize, pulse) in [(false, false), (false, true), (true, false), (true, true)] {
            let count_row = zone(10, emphasize, pulse)[1].clone();
            assert!(
                plain(&count_row).contains("× 10 !"),
                "the short wall (10) carries the marker: {count_row:?}"
            );
        }
        // The pulse adds bold: the on phase carries a bold SGR (1)
        // that the off phase's count does not — checked in the
        // non-emphasize form (emphasize already carries bold, so it
        // would confound the check).
        let off = zone(10, false, false)[1].clone();
        let on = zone(10, false, true)[1].clone();
        assert!(on.contains("\u{1b}[1m"), "the pulse's on phase is bold");
        assert!(
            !off.contains("\u{1b}[1m"),
            "the pulse's off phase is not bold"
        );
        // Long (> 10): the plain dim count, no marker, and the pulse
        // is a no-op.
        let long_off = zone(11, false, false)[1].clone();
        let long_on = zone(11, false, true)[1].clone();
        assert_eq!(long_off, long_on, "the pulse does not touch a long wall");
        let p = plain(&long_off);
        assert!(
            p.contains("× 11") && !p.contains("× 11 !"),
            "no marker on a long wall"
        );
    }

    /// The wall back renders intact (backlog #15): the count hangs
    /// to the back's middle row's right, so the back's three rows
    /// must share their left edge — centering the block on its
    /// widest row used to slide the middle row left of the border
    /// rows and break the tile.
    #[test]
    fn wall_back_keeps_its_rows_aligned() {
        let zone = test_repl(Seat::East, 80, 24, Scheme::Box).zone_rows(
            4,
            None,
            Scheme::Box,
            ZoneVariant::Back,
            false,
            false,
        );
        let top = strip_ansi(&zone[0]);
        let mid = strip_ansi(&zone[1]);
        let bot = strip_ansi(&zone[2]);
        assert!(
            top.starts_with("┌──┐") && mid.starts_with("│  │") && bot.starts_with("└──┘"),
            "the back's rows start at the block's column 0: {zone:?}"
        );
        // The count rides the middle row, to the back's right.
        assert!(
            mid.contains("× 4 !"),
            "the count rides the middle row: {zone:?}"
        );

        // The full variant's discard tile sits in the same column
        // (left-aligned on the back's left edge too) — the label
        // row hangs to the right of it.
        use sikwu::tile::Suit;

        let full = test_repl(Seat::East, 80, 24, Scheme::Box).zone_rows(
            4,
            Some((Seat::West, TileKind::Suited(Suit::Bamboo, 9))),
            Scheme::Box,
            ZoneVariant::Full,
            false,
            false,
        );
        for (i, start) in [
            (0, "┌──┐"),
            (1, "│  │"),
            (2, "└──┘"),
            (4, "┌──┐"),
            (5, "│"),
            (6, "└──┘"),
        ] {
            let row = strip_ansi(&full[i]);
            assert!(
                row.starts_with(start),
                "full block row {i} starts at column 0: {row:?}"
            );
        }
        let label = strip_ansi(&full[3]);
        assert!(
            label.starts_with("west · discards"),
            "the label row sits on the back's column: {label:?}"
        );
    }

    /// The closing frame's ranking (backlog #14): 1st-to-4th by
    /// score, ties share a rank (1, 1, 3 — the next rank skips),
    /// and the human's seat is marked "you". The match bookkeeping
    /// is irrelevant (the ranking is pure over `match_.scores`), so
    /// the scores are set directly. The line carries a U+2029 after
    /// each rank (so the frame can break it on a narrow window);
    /// the test collapses it and checks the plain string.
    #[test]
    fn ranked_scores_orders_and_marks_the_human() {
        use sikwu::scoring::payout::Points;
        let plain = |s: &str| -> String {
            let mut out = String::new();
            let mut ch = s.chars().peekable();
            while let Some(c) = ch.next() {
                if c == '\x1b' {
                    for c2 in ch.by_ref() {
                        if c2 == '[' {
                            continue; // CSI introducer, not a terminator
                        }
                        if ('@'..='~').contains(&c2) {
                            break;
                        }
                    }
                } else {
                    out.push(c);
                }
            }
            out
        };
        // E leads; S and W tie for second (the seat-order tie-break
        // puts S in the earlier slot); N last. The "you" mark follows
        // the human's seat. (Quarter points: 400 = 100 points.)
        for human in [Seat::East, Seat::South, Seat::West, Seat::North] {
            let mut repl = test_repl(human, 80, 24, Scheme::Box);
            repl.match_.scores = [
                Points::new(400),
                Points::new(200),
                Points::new(200),
                Points::new(0),
            ];
            let mut line = plain(&repl.ranked_scores());
            line = line.replace('\u{2029}', "");
            let expect = format!(
                "1. {e} 100  2. {s} 50  2. {w} 50  4. {n} 0",
                e = if human == Seat::East { "you" } else { "east" },
                s = if human == Seat::South { "you" } else { "south" },
                n = if human == Seat::North { "you" } else { "north" },
                w = if human == Seat::West { "you" } else { "west" },
            );
            assert_eq!(line, expect, "human = {human:?}");
        }
        // An all-tie match: everyone is 1st.
        let mut repl = test_repl(Seat::North, 80, 24, Scheme::Box);
        repl.match_.scores = [Points::new(0); 4];
        let line = plain(&repl.ranked_scores()).replace('\u{2029}', "");
        assert_eq!(line, "1. east 0  1. south 0  1. west 0  1. you 0");
    }

    /// The `T` key cycles the scheme and clears the sticky card-table
    /// pass (the english tiles are far wider, so a pass chosen under
    /// the old scheme may no longer fit — the same reset a resize
    /// performs).
    #[test]
    fn cycle_scheme_toggles_and_clears_sticky() {
        let mut repl = test_repl(Seat::East, 80, 24, Scheme::Box);
        assert_eq!(repl.glyphs, Scheme::Box);
        repl.sticky_pass = Some(0);
        repl.cycle_scheme();
        assert_eq!(repl.glyphs, Scheme::English);
        assert!(repl.sticky_pass.is_none(), "the sticky pass is reset");
        repl.cycle_scheme();
        assert_eq!(repl.glyphs, Scheme::Box);
    }

    /// The minimum playable window must serve the deal state (the
    /// table fits before the first move) — the frame's advertised
    /// floor (in the default box scheme; the wider english labels
    /// may report their own required size instead — the window floor
    /// is defined for the scheme the window was sized for).
    #[test]
    fn card_table_fits_the_minimum_window_at_deal() {
        for seat in [Seat::East, Seat::South, Seat::West, Seat::North] {
            let mut repl = test_repl(seat, 44, 20, Scheme::Box);
            let mut wall = TileId::all();
            repl.rng.shuffle(&mut wall);
            let setup = repl.match_.next_setup(wall);
            let (engine, _deal) = Engine::begin_hand(setup).expect("valid setup");
            let Ok((cells, _)) = repl.card_table(&engine, 2, false) else {
                panic!("the deal state must fit a 44×20 window (seat {seat:?})");
            };
            assert_layout(&cells, 44, 20);
        }
    }

    /// The dealer mark sits on exactly one seat label, no matter
    /// which seat the human holds (backlog #10 — the table used to
    /// mark the dealer only on the human's seat; the result frame
    /// marked every seat, and the table now agrees with it). The
    /// header names the dealer absolutely ("dealer East") — a
    /// different string, not counted here.
    #[test]
    fn exactly_one_seat_label_marks_the_dealer() {
        for &seat in [Seat::East, Seat::South, Seat::West, Seat::North].iter() {
            let mut repl = test_repl(seat, 100, 30, Scheme::Box);
            let mut wall = TileId::all();
            repl.rng.shuffle(&mut wall);
            repl.last_wall = wall;
            let setup = repl.match_.next_setup(wall);
            let (engine, _deal) = Engine::begin_hand(setup).expect("valid setup");
            let (cells, _) = repl
                .card_table(&engine, 2, false)
                .expect("the deal fits 100×30");
            // The header names the dealer absolutely ("hand 1 · round
            // East · dealer East"), so the bare marker substring
            // matches it too; the per-seat mark is the label that
            // ENDS with it (styled cells carry ANSI resets).
            let marks = cells
                .iter()
                .filter(|c| strip_ansi(&c.text).trim_end().ends_with("· dealer"))
                .count();
            assert_eq!(
                marks, 1,
                "exactly one seat label marks the dealer (human = {seat:?})"
            );
        }
    }

    /// The header carries the wind's place in the full game —
    /// `round East (1/4)` … `round North (4/4)` — the match's
    /// progress (there is no fixed hand total: the dealer stays on a
    /// win and false hands replay, so a "hand N of M" would lie). The
    /// full header is chosen while it fits the border; the short form
    /// keeps the progress (the dealer name drops first).
    #[test]
    fn header_shows_the_wind_progress() {
        use sikwu::tile::Honor;
        assert_eq!(wind_number(Honor::East), 1);
        assert_eq!(wind_number(Honor::South), 2);
        assert_eq!(wind_number(Honor::West), 3);
        assert_eq!(wind_number(Honor::North), 4);
        let mut repl = test_repl(Seat::East, 80, 24, Scheme::Box);
        repl.hand_no = 5;
        let mut wall = TileId::all();
        repl.rng.shuffle(&mut wall);
        let setup = repl.match_.next_setup(wall);
        let (engine, _deal) = Engine::begin_hand(setup).expect("valid setup");
        let obs = engine.observe(Seat::East);
        // A fresh match is in its East round: the full header carries
        // the progress and the dealer name.
        let full = strip_ansi(&repl.header_border(&obs, 80).text);
        assert!(full.contains("(1/4)"), "progress: {full:?}");
        assert!(full.contains("dealer"), "full form: {full:?}");
        // A narrow window degrades to the short form: the progress
        // stays, the dealer name drops.
        let short = strip_ansi(&repl.header_border(&obs, 30).text);
        assert!(short.contains("(1/4)"), "progress: {short:?}");
        assert!(!short.contains("dealer"), "short form: {short:?}");
    }

    /// The help block's fit rule (#12): a block that fits renders
    /// its last row (the "any key to continue" hint) and carries no
    /// marker; a block that overflows loses its tail — and one
    /// extra row, kept clear as the marker's spacer — so the marker
    /// can take the last row without overlapping a content row.
    #[test]
    fn help_fit_marks_the_truncation() {
        let fits: Vec<(usize, usize, String)> =
            (0..12).map(|i| (1, 2 + i, "line".to_string())).collect();
        // Last row 13: 13 + 1 < 20 — the block fits; every row
        // renders (rows below 19).
        assert_eq!(help_fit(&fits, 20), (19, false));
        let over: Vec<(usize, usize, String)> =
            (0..30).map(|i| (1, 2 + i, "line".to_string())).collect();
        // Last row 31: 31 + 1 >= 20 — the block overflows; rows
        // render below 17 (17 stays clear, 18 is the marker's).
        assert_eq!(help_fit(&over, 20), (17, true));
    }

    /// The selector status row is phase-aware (#14): the in-turn
    /// discard, the claims window, and the tsumo/win confirm each
    /// carry their own keys — a confirm's esc/q go back (no quit
    /// hint), a claims window advertises `⏎ claim` and `1/2/3 pick`,
    /// and every variant fits the usable width of the tier that
    /// shows it (the window minus the 2-cell border margin — the row
    /// is drawn at col 1), so nothing is clipped at the border.
    #[test]
    fn select_status_is_phase_aware() {
        // In-turn: the discard keys.
        assert_eq!(
            select_status(false, true, 80),
            "←/→ choose · ⏎ play · type a command · h help · q quit"
        );
        assert_eq!(
            select_status(false, true, 44),
            "←/→ move · ⏎ play · h help · q quit"
        );
        // Claims: the claim keys (the row the discard prompt used to share).
        assert_eq!(
            select_status(false, false, 80),
            "←/→ choose · ⏎ claim · 1/2/3 pick · h help · q quit"
        );
        assert_eq!(
            select_status(false, false, 44),
            "←/→ move · ⏎ claim · h help · q quit"
        );
        // Confirm: the declaration keys — no quit hint (esc/q go
        // back), one line (28 cells) that fits every accepted window.
        assert_eq!(
            select_status(true, true, 80),
            "⏎ confirm · esc or q go back"
        );
        assert_eq!(
            select_status(true, false, 44),
            "⏎ confirm · esc or q go back"
        );
        // The width tiers: the full in-turn line (54 cells) starts at
        // w >= 56, the claims line (51 cells) at w >= 54.
        assert_eq!(
            select_status(false, true, 56),
            "←/→ choose · ⏎ play · type a command · h help · q quit"
        );
        assert_eq!(
            select_status(false, true, 55),
            "←/→ move · ⏎ play · h help · q quit"
        );
        assert_eq!(
            select_status(false, false, 54),
            "←/→ choose · ⏎ claim · 1/2/3 pick · h help · q quit"
        );
        assert_eq!(
            select_status(false, false, 53),
            "←/→ move · ⏎ claim · h help · q quit"
        );
        // Every variant fits its tier's usable width — checked across
        // a spread of window sizes, not just the tier edges.
        for (confirming, in_turn) in [(false, true), (false, false), (true, false), (true, true)] {
            for w in [44usize, 53, 54, 55, 56, 80, 120] {
                let usable = w.saturating_sub(2);
                let line = select_status(confirming, in_turn, w);
                assert!(
                    tiles::cells(line) <= usable,
                    "{} ({} cells) overflows a {}-cell window ({} usable)",
                    line,
                    tiles::cells(line),
                    w,
                    usable
                );
            }
        }
    }

    /// The fan glossary (#13) covers every `FanName` the engine can
    /// score — the names the result frame prints — so every reveal
    /// is readable. The engine is frozen, so its variant list is
    /// spelled out here: a fan the engine can emit but the glossary
    /// misses (or a ghost the engine cannot score) fails this test.
    #[test]
    fn fan_glossary_covers_every_fan() {
        let engine_fans: [FanName; 34] = [
            FanName::AllChows,
            FanName::AllPungs,
            FanName::MixedOneSuit,
            FanName::FullFlush,
            FanName::MixedOrphans,
            FanName::SmallDragons,
            FanName::GreatDragons,
            FanName::SmallWinds,
            FanName::SevenPairs,
            FanName::AllHonors,
            FanName::FourConcealedPungs,
            FanName::AllOrphans,
            FanName::NineGates,
            FanName::GreatWinds,
            FanName::FourKongs,
            FanName::ThirteenOrphans,
            FanName::SeatWind,
            FanName::PrevailingWind,
            FanName::RedDragon,
            FanName::GreenDragon,
            FanName::WhiteDragon,
            FanName::NoFlowers,
            FanName::OwnWindFlower,
            FanName::OwnWindSeason,
            FanName::AllFourFlowers,
            FanName::AllFourSeasons,
            FanName::SelfPick,
            FanName::ConcealedHand,
            FanName::RobTheKong,
            FanName::LastCatch,
            FanName::WinOnKong,
            FanName::KongOnKong,
            FanName::Heavenly,
            FanName::Earthly,
        ];
        let glossed: Vec<String> = FAN_GLOSSARY
            .iter()
            .map(|(name, _, _)| format!("{name:?}"))
            .collect();
        assert_eq!(
            glossed.len(),
            glossed
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            "the glossary names a fan twice"
        );
        for fan in engine_fans {
            assert!(
                glossed.contains(&format!("{fan:?}")),
                "the glossary misses {fan:?}"
            );
        }
        assert_eq!(
            glossed.len(),
            engine_fans.len(),
            "the glossary names a fan the engine cannot score"
        );
    }
}
