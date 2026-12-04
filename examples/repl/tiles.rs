//! Tile glyphs and colors for the REPL — client-side presentation only.
//!
//! Two selectable schemes (`--tiles <scheme>`):
//!
//! - `emoji` (default): the Unicode Mahjong Tiles block (🀀–🀩) — the
//!   *real tile pictures*, with the proper mahjong coloring baked into
//!   each glyph (🀇 is the actual 1-of-characters tile, 🀄 the red
//!   dragon). Requires a terminal whose font covers the block (most
//!   desktop fonts do via Noto Color Emoji); if the tiles print as
//!   boxes, switch schemes with `--tiles english`.
//! - `english`: bracketed labels in plain English — `[5 char]`,
//!   `[2 bamboo]`, `[3 dots]`, `[east]`, `[red dragon]` — which render
//!   in any terminal, colored by suit: characters red, bamboo green,
//!   dots blue (honors and flowers as on a real tile set: 中 red, 發
//!   green, 白 dim, winds bold, flowers magenta).
//!
//! The engine's stable names (`1d`, `5s`, `E`, …) are the wire format
//! and stay untouched (NFR-4) — both schemes are pure presentation.

use crossterm::style::Stylize;
use sikwu::tile::{Flower, Honor, Suit, TileId, TileKind};

/// A tile presentation scheme (client-side only — the wire format is
/// never affected).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    /// The Unicode Mahjong Tiles block — the real tile pictures.
    Emoji,
    /// Bracketed English labels: `[5 char]`, `[2 bamboo]`, `[3 dots]`.
    English,
}

/// One tile kind as a presentation string under the scheme.
pub fn tile(kind: TileKind, scheme: Scheme) -> String {
    match scheme {
        Scheme::Emoji => emoji(kind).to_string(),
        Scheme::English => english(kind),
    }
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
/// mahjong emoji are full-width (2 cells) in most terminals; the
/// English labels are their own length.
pub fn tile_width(kind: TileKind, scheme: Scheme) -> usize {
    match scheme {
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
}
