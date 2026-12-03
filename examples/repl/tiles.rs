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
