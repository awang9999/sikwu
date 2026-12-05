//! Tile glyphs and colors for the REPL — client-side presentation only.
//!
//! Three selectable schemes (`--tiles <scheme>`):
//!
//! - `box` (default): box-drawn tiles. The concealed hand renders as a
//!   row of 3×4-cell tiles (`┌──┐ / │5m│ / └──┘`); rivers, melds, and
//!   the feed use compact two-cell codes (`5m`, `E`, `Rd`, `Sp`).
//!   Every glyph is ASCII or box-drawing, so the cell widths are exact
//!   on every terminal — no font-dependent width, no caret drift.
//! - `emoji`: the Unicode Mahjong Tiles block (🀀–🀩) — the
//!   *real tile pictures*, with the proper mahjong coloring baked into
//!   each glyph. Requires a terminal whose font covers the block; the
//!   block's cell width is font-dependent (1 or 2 cells), so the
//!   selector caret is guaranteed aligned only under `box`.
//! - `english`: bracketed labels in plain English — `[5 char]`,
//!   `[2 bamboo]`, `[3 dots]`, `[east]`, `[red dragon]` — which render
//!   in any terminal, colored by suit: characters red, bamboo green,
//!   dots blue (honors and flowers as on a real tile set: 中 red, 發
//!   green, 白 dim, winds bold, flowers magenta).
//!
//! The engine's stable names (`1d`, `5s`, `E`, …) are the wire format
//! and stay untouched (NFR-4) — the schemes are pure presentation.

use crossterm::style::Stylize;
use sikwu::tile::{Flower, Honor, Suit, TileId, TileKind};

/// A tile presentation scheme (client-side only — the wire format is
/// never affected).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    /// Box-drawn tiles (the default): a 3×4-cell tile for the hand,
    /// compact codes elsewhere. Exact widths on every terminal.
    Box,
    /// The Unicode Mahjong Tiles block — the real tile pictures.
    Emoji,
    /// Bracketed English labels: `[5 char]`, `[2 bamboo]`, `[3 dots]`.
    English,
}

/// One tile kind as a presentation string under the scheme (the
/// box scheme yields its compact code).
pub fn tile(kind: TileKind, scheme: Scheme) -> String {
    match scheme {
        Scheme::Box => code(kind),
        Scheme::Emoji => emoji(kind).to_string(),
        Scheme::English => english(kind),
    }
}

/// The compact display code of a tile kind — the box scheme's mini
/// tiles and the feed: suited tiles ride the wire suit letters
/// (`m`/`s`/`p`), winds their letter, dragons `Rd`/`Gd`/`Wd`,
/// flowers two-letter names. Distinct for every kind.
pub fn code(kind: TileKind) -> String {
    match kind {
        TileKind::Suited(s, rank) => format!(
            "{}{}",
            rank,
            match s {
                Suit::Characters => 'm',
                Suit::Bamboo => 's',
                Suit::Dots => 'p',
            }
        ),
        TileKind::Honor(honor) => match honor {
            Honor::East => "E".into(),
            Honor::South => "S".into(),
            Honor::West => "W".into(),
            Honor::North => "N".into(),
            Honor::Red => "Rd".into(),
            Honor::Green => "Gd".into(),
            Honor::White => "Wd".into(),
        },
        TileKind::Flower(f) => flower_code(f).to_string(),
    }
}

/// The compact code of a flower (two letters, in exposure-table
/// order).
pub fn flower_code(f: Flower) -> &'static str {
    match f {
        Flower::Spring => "Sp",
        Flower::Summer => "Su",
        Flower::Autumn => "Au",
        Flower::Winter => "Wi",
        Flower::Plum => "Pl",
        Flower::Orchid => "Or",
        Flower::Chrysanthemum => "Ch",
        Flower::Bamboo => "Ba",
    }
}

/// A compact code colored like a real tile (the mini tile of the box
/// scheme and the feed tile of every scheme): characters red, bamboo
/// green, dots blue, 中 red-bold / 發 green-bold / 白 dim, winds bold,
/// flowers magenta.
pub fn code_styled(kind: TileKind) -> String {
    colorize(kind, code(kind))
}

/// A colored flower code.
pub fn flower_styled(f: &Flower) -> String {
    flower_code(*f).to_string().magenta().to_string()
}

/// The tile the feed shows for a step, under the scheme (box and
/// english use the compact codes; emoji uses the glyph).
pub fn feed_tile(kind: TileKind, scheme: Scheme) -> String {
    match scheme {
        Scheme::Emoji => emoji(kind).to_string(),
        Scheme::Box | Scheme::English => code_styled(kind),
    }
}

/// One exposed meld as a compact bracketed string under the scheme
/// (`[chow 4m 5m 6m]`, `[pung 8s]`, `[kong 4p]`, `[ckong 4p]` — a
/// concealed kong's tile as `??` when it is hidden from the viewer).
pub fn meld_str(meld: &sikwu::observation::MeldView, scheme: Scheme) -> String {
    let t = |k: TileKind| match scheme {
        Scheme::Emoji => emoji(k).to_string(),
        _ => code_styled(k),
    };
    match meld.kind {
        sikwu::meld::MeldKind::Chow(chow) => {
            let [a, b, c] = chow.tiles();
            format!("[chow {} {} {}]", t(a), t(b), t(c))
        }
        sikwu::meld::MeldKind::Pung => {
            let t = meld.tile.map(t).unwrap_or_else(|| "??".to_string());
            format!("[pung {}]", t)
        }
        sikwu::meld::MeldKind::Kong { concealed } => {
            let t = meld.tile.map(t).unwrap_or_else(|| "??".to_string());
            format!("[{}kong {}]", if concealed { "c" } else { "" }, t)
        }
    }
}

// -------------------------------------------------------------------
// The box scheme
// -------------------------------------------------------------------

/// How a box tile is emphasized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emphasis {
    /// A plain tile (dim border, colored code).
    Plain,
    /// The tile just drawn (bold border).
    Drawn,
    /// The tile under the selector (bold border, underlined code).
    Selected,
}

/// A box-drawn hand tile: exactly 3 rows × 4 cells, ASCII +
/// box-drawing only (exact width on every terminal).
/// The suit/honor color of a tile's code, applied to a plain string
/// (so the padded inner of a box tile keeps the right color).
fn colorize(kind: TileKind, s: String) -> String {
    match kind {
        TileKind::Suited(Suit::Characters, _) => s.red().to_string(),
        TileKind::Suited(Suit::Bamboo, _) => s.green().to_string(),
        TileKind::Suited(Suit::Dots, _) => s.blue().to_string(),
        TileKind::Honor(honor) => match honor {
            Honor::Red => s.red().bold().to_string(),
            Honor::Green => s.green().bold().to_string(),
            Honor::White => s.grey().to_string(),
            _ => s.white().bold().to_string(),
        },
        TileKind::Flower(_) => s.magenta().to_string(),
    }
}

pub fn box_tile(kind: TileKind, emphasis: Emphasis) -> Vec<String> {
    // The inner is padded to the tile's 2 cells (a 1-letter code like
    // `E` gets a leading space so it sits centered).
    let c = code(kind);
    let inner = if c.len() == 1 { format!(" {c}") } else { c };
    let (top, bottom, side, label) = match emphasis {
        Emphasis::Plain => (
            "┌──┐".dim().to_string(),
            "└──┘".dim().to_string(),
            "│".dim().to_string(),
            colorize(kind, inner),
        ),
        Emphasis::Drawn => {
            // A clearly different color from the selection (yellow):
            // the drawn tile is cyan.
            (
                "┌──┐".cyan().bold().to_string(),
                "└──┘".cyan().bold().to_string(),
                "│".cyan().bold().to_string(),
                colorize(kind, inner).bold().to_string(),
            )
        }
        Emphasis::Selected => (
            "┌──┐".yellow().bold().to_string(),
            "└──┘".yellow().bold().to_string(),
            "│".yellow().bold().to_string(),
            colorize(kind, inner).underlined().to_string(),
        ),
    };
    vec![top, format!("{side}{label}{side}"), bottom]
}

/// The width of one box tile (4 cells) — the hand's big-tile width.
pub const BOX_TILE_W: usize = 4;

/// One river tile: a 2-row × 4-cell bordered chip (`╭4p╮` / `╰──╯`) —
/// the hand's 3-row box tile shrunk by a row so a whole river stays
/// compact. The border is dim; the code keeps its suit color.
pub fn river_chip(kind: TileKind) -> [String; 2] {
    let c = code(kind);
    let inner = if c.len() == 1 { format!(" {c}") } else { c };
    [
        format!("{}{}{}", "╭".dim(), colorize(kind, inner), "╮".dim()),
        format!("{}{}{}", "╰".dim(), "──".dim(), "╯".dim()),
    ]
}

/// A river as rows of bordered chips: the chips touch (no joining
/// space — a solid wall of tiles), at most `wrap` display cells per
/// row (a chip is 4 cells wide). Each chip row yields a pair of
/// display rows (top row, bottom row).
pub fn river_chip_rows(ids: &[TileId], wrap: usize) -> Vec<(String, String)> {
    let per = (wrap / 4).max(1);
    ids.chunks(per)
        .map(|chunk| {
            let (mut top, mut bot) = (String::new(), String::new());
            for id in chunk {
                let chip = river_chip(id.kind());
                top.push_str(&chip[0]);
                bot.push_str(&chip[1]);
            }
            (top, bot)
        })
        .collect()
}

/// Pack two rivers into *shared* chip rows: the left river grows from
/// the left edge, the right river from the right edge, and the two
/// meet in the middle — like the two side seats on a physical table.
/// Each chip row holds at most `wrap / 4` chips in total, so a long
/// pair of rivers is always as short as or shorter than packing each
/// river in half the width.
///
/// Each entry is one chip row: the left part (top, bottom display
/// rows) and the right part (top, bottom display rows). Both parts
/// are in river order; either may be empty for a row.
pub fn river_chip_rows_shared(
    left: &[TileId],
    right: &[TileId],
    wrap: usize,
) -> Vec<((String, String), (String, String))> {
    let per = (wrap / 4).max(1);
    let lt: Vec<String> = left
        .iter()
        .map(|id| river_chip(id.kind())[0].clone())
        .collect();
    let lb: Vec<String> = left
        .iter()
        .map(|id| river_chip(id.kind())[1].clone())
        .collect();
    let rt: Vec<String> = right
        .iter()
        .map(|id| river_chip(id.kind())[0].clone())
        .collect();
    let rb: Vec<String> = right
        .iter()
        .map(|id| river_chip(id.kind())[1].clone())
        .collect();
    let total = lt.len() + rt.len();
    let rows = total.div_ceil(per);
    let mut out = Vec::new();
    for i in 0..rows {
        let lo = i * per;
        let hi = (lo + per).min(total);
        // Slot order is the left chips first, then the right chips, so
        // every row's left chips sit before its right chips and both
        // rivers keep their discard order.
        let l_from = lo.min(lt.len());
        let l_to = hi.min(lt.len());
        let r_from = lo.saturating_sub(lt.len());
        let r_to = hi.saturating_sub(lt.len()).min(rt.len());
        let l_top: String = lt[l_from..l_to].join("");
        let l_bot: String = lb[l_from..l_to].join("");
        let r_top: String = rt[r_from..r_to].join("");
        let r_bot: String = rb[r_from..r_to].join("");
        out.push(((l_top, l_bot), (r_top, r_bot)));
    }
    out
}

/// A run of tile IDs, space-joined under the scheme.
pub fn tiles(ids: &[TileId], scheme: Scheme) -> String {
    ids.iter()
        .map(|id| tile(id.kind(), scheme))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Pack tile IDs into lines of at most `max` display columns (greedy).
/// Used to wrap a long hand in the `English` scheme.
pub fn tile_lines(ids: &[TileId], scheme: Scheme, max: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line: Vec<String> = Vec::new();
    let mut width = 0usize;
    for id in ids {
        let w = tile_width(id.kind(), scheme);
        let next = if line.is_empty() { w } else { width + 1 + w };
        if next > max && !line.is_empty() {
            lines.push(line.join(" "));
            line.clear();
            width = 0;
        }
        width = if line.is_empty() { w } else { width + 1 + w };
        line.push(tile(id.kind(), scheme));
    }
    if !line.is_empty() {
        lines.push(line.join(" "));
    }
    lines
}

/// The display width of one tile under the scheme (for wrapping): the
/// box tile is a fixed 4 cells, the mahjong emoji are full-width (2
/// cells) in most terminals, the English labels are their own length.
pub fn tile_width(kind: TileKind, scheme: Scheme) -> usize {
    match scheme {
        Scheme::Box => BOX_TILE_W,
        Scheme::Emoji => 2,
        Scheme::English => label(kind).len(),
    }
}

// -------------------------------------------------------------------
// Display-width measurement and wrapping (terminal-size-aware layout)
// -------------------------------------------------------------------

/// Whether a character occupies two terminal cells (full-width):
/// the mahjong block, CJK, wide punctuation, and emoji.
fn is_wide(c: char) -> bool {
    matches!(
        u32::from(c),
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F000..=0x1F02B
            | 0x1F300..=0x1FAFF
    )
}

/// The display width of a string in terminal cells: full-width
/// characters count as 2, ANSI escape sequences (SGR styling) as 0.
pub fn cells(s: &str) -> usize {
    let mut w = 0usize;
    let mut in_esc = false;
    for c in s.chars() {
        if in_esc {
            if c.is_ascii_alphabetic() || c == '\x07' {
                in_esc = false;
            }
            continue;
        }
        if c == '\u{1b}' {
            in_esc = true;
            continue;
        }
        w += if is_wide(c) { 2 } else { 1 };
    }
    w
}

/// Greedily wrap a plain line to at most `width` cells. The string is
/// expected to already carry its leading indentation (which stays on
/// the first line); `indent` is the number of spaces prefixed to each
/// continuation line (counted toward `width`). Wraps at word
/// boundaries where possible; a single word wider than the line is
/// hard-split. A line that already fits is returned as-is; the empty
/// string yields one empty line.
pub fn wrap_cells(s: &str, width: usize, indent: usize) -> Vec<String> {
    let avail = width.saturating_sub(indent);
    if cells(s) <= width {
        return vec![s.to_string()];
    }
    // Split off the leading whitespace (it stays on the first line).
    let lead_end = s
        .find(|c: char| !c.is_ascii_whitespace())
        .unwrap_or(s.len());
    let (lead, rest) = s.split_at(lead_end);

    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut w = 0usize;
    for piece in rest.split_inclusive(' ') {
        // A piece is a word, optionally followed by its space.
        let (word, _space) = match piece.strip_suffix(' ') {
            Some(word) => (word, true),
            None => (piece, false),
        };
        if word.is_empty() {
            continue;
        }
        let ww = cells(word);
        if ww > avail {
            // A word wider than the whole line: flush, then hard-split.
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                w = 0;
            }
            for c in word.chars() {
                let cw = if is_wide(c) { 2 } else { 1 };
                if w + cw > avail && !cur.is_empty() {
                    lines.push(std::mem::take(&mut cur));
                    w = 0;
                }
                cur.push(c);
                w += cw;
            }
            continue;
        }
        // The joining space counts toward the width.
        if w + 1 + ww > avail && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            w = 0;
        }
        if w == 0 {
            cur = word.to_string();
            w = ww;
        } else {
            cur.push(' ');
            cur.push_str(word);
            w += 1 + ww;
        }
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    let mut out = Vec::with_capacity(lines.len());
    for (i, line) in lines.into_iter().enumerate() {
        out.push(if i == 0 {
            format!("{lead}{line}")
        } else {
            format!("{}{line}", " ".repeat(indent))
        });
    }
    out
}

/// Clip a styled line to at most `max` display cells, keeping the ANSI
/// styling intact. Cuts happen on a character boundary (never mid-way
/// through an escape sequence or a full-width glyph), so the result is
/// safe to print with line wrap disabled.
pub fn clip_cells(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if cells(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0usize;
    let mut in_esc = false;
    for c in s.chars() {
        if in_esc {
            // Inside an escape sequence: copy it whole (zero cells).
            out.push(c);
            if c.is_ascii_alphabetic() || c == '\u{7}' {
                in_esc = false;
            }
            continue;
        }
        if c == '\u{1b}' {
            in_esc = true;
            out.push(c);
            continue;
        }
        let cw = if is_wide(c) { 2 } else { 1 };
        if w + cw > max {
            break;
        }
        out.push(c);
        w += cw;
    }
    out
}

// -------------------------------------------------------------------
// The English scheme
// -------------------------------------------------------------------

const CHARS: [&str; 9] = [
    "[1 char]", "[2 char]", "[3 char]", "[4 char]", "[5 char]", "[6 char]", "[7 char]", "[8 char]",
    "[9 char]",
];
const BAMBOO: [&str; 9] = [
    "[1 bamboo]",
    "[2 bamboo]",
    "[3 bamboo]",
    "[4 bamboo]",
    "[5 bamboo]",
    "[6 bamboo]",
    "[7 bamboo]",
    "[8 bamboo]",
    "[9 bamboo]",
];
const DOTS: [&str; 9] = [
    "[1 dots]", "[2 dots]", "[3 dots]", "[4 dots]", "[5 dots]", "[6 dots]", "[7 dots]", "[8 dots]",
    "[9 dots]",
];

/// The plain English label of a tile without its brackets (`5 char`,
/// `east`, `red dragon`) — the meld/selector labels embed it inside
/// their own brackets.
pub fn bare_label(kind: TileKind) -> &'static str {
    label(kind).trim_matches(|c| c == '[' || c == ']')
}

/// The plain label of a tile under the `English` scheme.
fn label(kind: TileKind) -> &'static str {
    match kind {
        TileKind::Suited(Suit::Dots, rank) => DOTS[(rank - 1) as usize],
        TileKind::Suited(Suit::Bamboo, rank) => BAMBOO[(rank - 1) as usize],
        TileKind::Suited(Suit::Characters, rank) => CHARS[(rank - 1) as usize],
        TileKind::Honor(honor) => match honor {
            Honor::East => "[east]",
            Honor::South => "[south]",
            Honor::West => "[west]",
            Honor::North => "[north]",
            Honor::Red => "[red dragon]",
            Honor::Green => "[green dragon]",
            Honor::White => "[white dragon]",
        },
        TileKind::Flower(flower) => match flower {
            Flower::Spring => "[spring]",
            Flower::Summer => "[summer]",
            Flower::Autumn => "[autumn]",
            Flower::Winter => "[winter]",
            Flower::Plum => "[plum]",
            Flower::Orchid => "[orchid]",
            Flower::Chrysanthemum => "[chrysanthemum]",
            Flower::Bamboo => "[bamboo]",
        },
    }
}

/// A tile under the `English` scheme, colored like a real tile:
/// characters red, bamboo green, dots blue, 中 red / 發 green / 白 dim,
/// winds bold, flowers magenta.
fn english(kind: TileKind) -> String {
    let label = label(kind);
    match kind {
        TileKind::Suited(Suit::Characters, _) => label.red().to_string(),
        TileKind::Suited(Suit::Bamboo, _) => label.green().to_string(),
        TileKind::Suited(Suit::Dots, _) => label.blue().to_string(),
        TileKind::Honor(honor) => match honor {
            Honor::Red => label.red().bold().to_string(),
            Honor::Green => label.green().bold().to_string(),
            Honor::White => label.grey().to_string(),
            _ => label.white().bold().to_string(),
        },
        TileKind::Flower(_) => label.magenta().to_string(),
    }
}

// -------------------------------------------------------------------
// The emoji scheme (Unicode Mahjong Tiles block, U+1F000–U+1F02B)
// -------------------------------------------------------------------

/// The mahjong-block glyph of a tile kind. The block order is fixed
/// by Unicode: winds/dragons first (U+1F000–U+1F006), then characters
/// (U+1F007–U+1F00F), bamboo (U+1F010–U+1F018), dots (U+1F019–U+1F021),
/// flowers (U+1F022–U+1F029).
fn emoji(kind: TileKind) -> char {
    match kind {
        TileKind::Suited(Suit::Dots, rank) => char::from_u32(0x1F019 + (rank - 1) as u32).unwrap(),
        TileKind::Suited(Suit::Bamboo, rank) => {
            char::from_u32(0x1F010 + (rank - 1) as u32).unwrap()
        }
        TileKind::Suited(Suit::Characters, rank) => {
            char::from_u32(0x1F007 + (rank - 1) as u32).unwrap()
        }
        TileKind::Honor(honor) => match honor {
            Honor::East => '\u{1F000}',
            Honor::South => '\u{1F001}',
            Honor::West => '\u{1F002}',
            Honor::North => '\u{1F003}',
            Honor::Red => '\u{1F004}',
            Honor::Green => '\u{1F005}',
            Honor::White => '\u{1F006}',
        },
        TileKind::Flower(flower) => match flower {
            Flower::Spring => '\u{1F022}',
            Flower::Summer => '\u{1F023}',
            Flower::Autumn => '\u{1F024}',
            Flower::Winter => '\u{1F025}',
            Flower::Plum => '\u{1F026}',
            Flower::Orchid => '\u{1F027}',
            Flower::Chrysanthemum => '\u{1F028}',
            Flower::Bamboo => '\u{1F029}',
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_distinct() {
        let mut seen = std::collections::HashSet::new();
        for k in TileKind::all() {
            let c = code(k);
            assert!(seen.insert(c.clone()), "duplicate code {c:?}");
            assert!((1..=2).contains(&c.len()), "code {c:?} is 1-2 letters");
        }
    }

    #[test]
    fn box_tile_is_three_rows_of_four_cells() {
        let k = TileKind::Honor(Honor::East);
        for e in [Emphasis::Plain, Emphasis::Drawn, Emphasis::Selected] {
            let rows = box_tile(k, e);
            assert_eq!(rows.len(), 3);
            for row in &rows {
                assert_eq!(cells(row), 4, "row {row:?} must be 4 cells");
            }
        }
        // the code rides the middle row
        let rows = box_tile(k, Emphasis::Plain);
        assert!(rows[1].contains('E'));
    }

    #[test]
    fn meld_str_shapes() {
        use sikwu::meld::{Chow, MeldKind};
        use sikwu::observation::MeldView;
        use sikwu::tile::TileKind::Suited;
        let chow = MeldView {
            by: sikwu::hand::Seat::East,
            kind: MeldKind::Chow(
                Chow::try_new([
                    Suited(Suit::Characters, 4),
                    Suited(Suit::Characters, 5),
                    Suited(Suit::Characters, 6),
                ])
                .unwrap(),
            ),
            tile: Some(Suited(Suit::Characters, 5)),
            source: Some(sikwu::hand::Seat::South),
        };
        let s = meld_str(&chow, Scheme::Box);
        // styled (the codes are colored) but exactly "[chow 4m 5m 6m]"
        assert_eq!(cells(&s), 15);
        let ck = MeldView {
            by: sikwu::hand::Seat::West,
            kind: MeldKind::Kong { concealed: true },
            tile: None,
            source: None,
        };
        assert!(meld_str(&ck, Scheme::Box).contains("??"), "hidden tile");
    }

    #[test]
    fn english_labels_are_distinct() {
        let mut seen = std::collections::HashSet::new();
        for k in TileKind::all() {
            let l = label(k);
            assert!(seen.insert(l), "duplicate label {l:?}");
        }
    }

    #[test]
    fn cells_counts_wide_chars_as_two() {
        // A mahjong tile is one scalar but two terminal cells.
        assert_eq!(cells("🀐🀐🀐"), 6);
        assert_eq!(cells("ab🀐c"), 5);
        assert_eq!(cells("abc"), 3);
        assert_eq!(cells(""), 0);
        // ANSI SGR sequences carry no cells.
        assert_eq!(cells("\x1b[1mab\x1b[0m"), 2);
    }

    #[test]
    fn wrap_cells_keeps_short_lines_untouched() {
        assert_eq!(wrap_cells("  hi there", 40, 2), vec!["  hi there"]);
    }

    #[test]
    fn wrap_cells_wraps_at_word_boundaries() {
        let lines = wrap_cells("  the engine is authoritative and checked", 30, 2);
        for l in &lines {
            assert!(cells(l) <= 30, "{l:?} too wide");
        }
        assert_eq!(lines[0], "  the engine is authoritative");
        assert_eq!(lines[1], "  and checked");
        let joined: String = lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
        assert_eq!(joined, "the engine is authoritative and checked");
    }

    #[test]
    fn clip_cells_trims_to_width_keeping_style() {
        let s = "\x1b[1mhello world\x1b[0m";
        // The cut lands mid-word: the leading style survives, the
        // trailing reset does not (the renderer closes the style
        // itself after every cell).
        assert_eq!(clip_cells(s, 6), "\x1b[1mhello ");
        assert_eq!(cells(&clip_cells(s, 6)), 6);
        // a full-width glyph is never cut in half
        let wide = clip_cells("ab🀐cd", 4);
        assert_eq!(wide, "ab🀐");
        assert_eq!(clip_cells("abc", 0), "");
        assert_eq!(clip_cells("abc", 10), "abc");
    }

    #[test]
    fn wrap_cells_hard_splits_overlong_words() {
        let lines = wrap_cells(&format!("  {}", "x".repeat(50)), 20, 2);
        for l in &lines {
            assert!(cells(l) <= 20, "{l:?} too wide");
        }
        // continuation lines are indented by exactly `indent` spaces
        assert!(lines[1].starts_with("  x"));
        let total: usize = lines.iter().map(|l| l.chars().count() - 2).sum();
        assert_eq!(total, 50);
    }

    #[test]
    fn river_chip_rows_shared_meet_in_the_middle() {
        let ids = TileId::all();
        // 11 + 19 chips with room for 9 per row: 30 slots in 4 rows;
        // the second row starts after the left river is exhausted.
        let left = &ids[0..11];
        let right = &ids[40..59];
        let rows = river_chip_rows_shared(left, right, 36);
        let per = 36 / 4;
        assert_eq!(rows.len(), (11usize + 19).div_ceil(per));
        let mut l_seen = 0usize;
        let mut r_seen = 0usize;
        for ((l_top, l_bot), (r_top, r_bot)) in &rows {
            let l_n = cells(l_top) / 4;
            let r_n = cells(r_top) / 4;
            assert!(l_n + r_n <= per, "row exceeds capacity");
            assert_eq!(cells(l_bot) / 4, l_n);
            assert_eq!(cells(r_bot) / 4, r_n);
            // both parts keep river order: the left part is the next
            // `l_n` left chips, the right part the next `r_n` right chips
            for i in 0..l_n {
                assert!(l_top.contains(code(left[l_seen + i].kind()).as_str()));
            }
            l_seen += l_n;
            r_seen += r_n;
        }
        assert_eq!(l_seen, 11);
        assert_eq!(r_seen, 19);
        // every chip row is exactly 4 cells per chip, tops and bots aligned
        for ((l_top, l_bot), (r_top, r_bot)) in &rows {
            assert_eq!(cells(l_top), cells(l_bot));
            assert_eq!(cells(r_top), cells(r_bot));
        }
    }

    #[test]
    fn river_chip_rows_shared_handles_empty_sides() {
        let ids = TileId::all();
        // an empty left river leaves the right river the full width
        let rows = river_chip_rows_shared(&ids[0..0], &ids[0..7], 28);
        assert_eq!(rows.len(), 1);
        let ((l_top, _), (r_top, _)) = &rows[0];
        assert!(l_top.is_empty());
        assert_eq!(cells(r_top) / 4, 7);
    }
}
