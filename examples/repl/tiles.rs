//! Tile glyphs and colors for the REPL — client-side presentation only.
//!
//! The engine's stable names (`1d`, `5s`, `E`, …) are the wire format
//! and stay untouched (NFR-4). This module renders a *picture* of each
//! tile instead: the authentic CJK face (the physical tiles are
//! literally 一萬, 三条, 五筒, 東, 中, 發), colored by suit, so a hand
//! reads like the tiles on the table:
//!
//! ```text
//!   二筒 三筒 四筒  六筒 八筒 九筒  …  東  中
//! ```
//!
//! Suit colors: dots (筒) blue, bamboo (条) green, characters (萬)
//! with a red 萬, dragons in their traditional colors (中 red, 發
//! green, 白 dim), flowers magenta. The rendering is pure — the same
//! `TileKind` always yields the same string.
//!
//! Requires a CJK-capable terminal font; if the glyphs print as boxes
//! the scheme is a table swap in this one file.

use crossterm::style::{Color, Stylize};
use sikwu::tile::{Flower, Honor, Suit, TileId, TileKind};

/// The CJK rank character for a suited rank 1–9 (一万, 三条, …).
const RANK: [char; 9] = ['一', '二', '三', '四', '五', '六', '七', '八', '九'];

/// One tile kind as a styled (ANSI-colored) string.
pub fn tile(kind: TileKind) -> String {
    match kind {
        TileKind::Suited(Suit::Dots, rank) => rank_suit(rank, '筒', Color::Blue),
        TileKind::Suited(Suit::Bamboo, rank) => rank_suit(rank, '条', Color::Green),
        TileKind::Suited(Suit::Characters, rank) => {
            let face = RANK[(rank - 1) as usize];
            // The characters suit is black rank over a red 萬 —
            // two colors in one tile.
            format!("{}{}", face.white(), "萬".red())
        }
        TileKind::Honor(honor) => match honor {
            Honor::East => "東".white().bold().to_string(),
            Honor::South => "南".white().bold().to_string(),
            Honor::West => "西".white().bold().to_string(),
            Honor::North => "北".white().bold().to_string(),
            Honor::Red => "中".red().bold().to_string(),
            Honor::Green => "發".green().bold().to_string(),
            Honor::White => "白".dark_grey().to_string(),
        },
        TileKind::Flower(flower) => {
            let face = match flower {
                Flower::Spring => "春",
                Flower::Summer => "夏",
                Flower::Autumn => "秋",
                Flower::Winter => "冬",
                Flower::Plum => "梅",
                Flower::Orchid => "兰",
                Flower::Chrysanthemum => "菊",
                Flower::Bamboo => "竹",
            };
            face.magenta().to_string()
        }
    }
}

/// A run of tile IDs as styled tiles (`二筒 三筒 …`).
pub fn tiles(ids: &[TileId]) -> String {
    ids.iter()
        .map(|id| tile(id.kind()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn rank_suit(rank: u8, suit: char, color: Color) -> String {
    let face = format!("{}{suit}", RANK[(rank - 1) as usize]);
    face.with(color).to_string()
}
