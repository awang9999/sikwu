//! Tile glyphs and colors for the REPL — client-side presentation only.
//!
//! Two selectable schemes (`--tiles <scheme>`):
//!
//! - `box` (default): box-drawn tiles. The concealed hand renders as a
//!   row of 3×4-cell tiles (`┌──┐ / │5m│ / └──┘`); rivers, melds, and
//!   the feed use compact two-cell codes (`5m`, `E`, `Rd`, `Sp`).
//!   Every glyph is ASCII or box-drawing, so the cell widths are exact
//!   on every terminal — no font-dependent width, no caret drift.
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
    /// Bracketed English labels: `[5 char]`, `[2 bamboo]`, `[3 dots]`.
    English,
}

/// One tile kind as a presentation string under the scheme (the
/// box scheme yields its compact code).
pub fn tile(kind: TileKind, scheme: Scheme) -> String {
    match scheme {
        Scheme::Box => code(kind),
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

/// The tile the feed shows for a step, under the scheme (both
/// schemes use the compact codes, colored like a real tile).
pub fn feed_tile(kind: TileKind, scheme: Scheme) -> String {
    let _ = scheme; // the feed is scheme-independent
    code_styled(kind)
}

/// One exposed meld as a compact bracketed string under the scheme
/// (`[chow 4m 5m 6m]`, `[pung 8s]`, `[kong 4p]`, `[ckong 4p]` — a
/// concealed kong's tile as `??` when it is hidden from the viewer).
pub fn meld_str(meld: &sikwu::observation::MeldView, scheme: Scheme) -> String {
    let t = |k: TileKind| {
        let _ = scheme; // melds always use the compact codes
        code_styled(k)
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
    /// A live claim's discarded tile — bold red: the tile you can take.
    Claim,
    /// That seat's most recent discard (bold white border, bold code).
    Latest,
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
        Emphasis::Claim => {
            // The discard under claim: a strong red, distinct from the
            // selection (yellow) and the draw (cyan).
            (
                "┌──┐".red().bold().to_string(),
                "└──┘".red().bold().to_string(),
                "│".red().bold().to_string(),
                colorize(kind, inner).bold().to_string(),
            )
        }
        Emphasis::Latest => {
            // A seat's most recent discard: a bold white border —
            // strong but neutral, distinct from the draw (cyan), the
            // selection (yellow), and the claim (red).
            (
                "┌──┐".white().bold().to_string(),
                "└──┘".white().bold().to_string(),
                "│".white().bold().to_string(),
                colorize(kind, inner).bold().to_string(),
            )
        }
    };
    vec![top, format!("{side}{label}{side}"), bottom]
}

/// The width of one box tile (4 cells) — the hand's big-tile width.
pub const BOX_TILE_W: usize = 4;

/// One *board* tile for a river or a meld under the scheme — exactly
/// the in-hand tile's rendering: the box scheme gets the 3-row ×
/// 4-cell bordered tile, the English scheme the bracketed label.
/// `kind` is `None` for a
/// concealed kong the viewer cannot see — a blank `??` tile (the
/// public observation carries no hidden kind, FR-K4).
/// One board tile with an explicit emphasis — the claim highlight is
/// the only non-plain emphasis the board (river/meld) ever uses; the
/// hand's `Drawn`/`Selected` tiles go through [`box_tile`] directly.
pub fn board_tile_em(kind: Option<TileKind>, scheme: Scheme, emphasis: Emphasis) -> Vec<String> {
    let Some(kind) = kind else {
        return match scheme {
            Scheme::Box => vec![
                "┌──┐".dim().to_string(),
                "│??│".dim().to_string(),
                "└──┘".dim().to_string(),
            ],
            _ => vec!["??".dim().to_string()],
        };
    };
    match scheme {
        Scheme::Box => box_tile(kind, emphasis),
        // The English label is one line: the claim highlight is a bold
        // red, the newest tile a bold label, every other emphasis stays
        // plain.
        Scheme::English => {
            let line = tile(kind, scheme);
            match emphasis {
                Emphasis::Claim => vec![line.red().bold().to_string()],
                Emphasis::Latest => vec![line.bold().to_string()],
                _ => vec![line],
            }
        }
    }
}

pub fn board_tile(kind: Option<TileKind>, scheme: Scheme) -> Vec<String> {
    board_tile_em(kind, scheme, Emphasis::Plain)
}

/// The display rows one board tile occupies under the scheme (the box
/// tile is 3 rows, the English label one).
pub fn board_tile_rows(scheme: Scheme) -> usize {
    match scheme {
        Scheme::Box => 3,
        Scheme::English => 1,
    }
}

/// The display width of one board tile under the scheme (the box tile
/// is fixed at 4, the English label its own length, the `??` placeholder
/// its scheme's minimum).
pub fn board_tile_width(kind: Option<TileKind>, scheme: Scheme) -> usize {
    match kind {
        Some(k) => tile_width(k, scheme),
        None => match scheme {
            Scheme::Box => BOX_TILE_W,
            _ => 2,
        },
    }
}

/// A river as rows of board tiles under the scheme: the tiles are
/// space-joined and greedily wrapped to at most `wrap` display cells.
/// Each tile row yields [`board_tile_rows`] display rows (3 for the
/// box scheme). An empty river yields no rows.
///
/// `tail` is the emphasis of the river's newest tile (its last
/// element) — `None` keeps every tile plain.
pub fn river_tile_rows(
    ids: &[TileId],
    scheme: Scheme,
    wrap: usize,
    tail: Option<Emphasis>,
) -> Vec<String> {
    let rows_per = board_tile_rows(scheme);
    let mut out: Vec<String> = Vec::new();
    let mut rows: Vec<String> = vec![String::new(); rows_per];
    let mut used = 0usize;
    let mut any = false;
    let last = ids.len().saturating_sub(1);
    for (i, id) in ids.iter().enumerate() {
        let em = tail.filter(|_| i == last).unwrap_or(Emphasis::Plain);
        let t = board_tile_em(Some(id.kind()), scheme, em);
        let tw = board_tile_width(Some(id.kind()), scheme);
        let next = if any { used + 1 + tw } else { tw };
        if next > wrap && any {
            out.extend(std::mem::take(&mut rows));
            rows = vec![String::new(); rows_per];
            used = 0;
            any = false;
        }
        for r in 0..rows_per {
            if any {
                rows[r].push(' ');
            }
            rows[r].push_str(&t[r]);
        }
        used = if any { used + 1 + tw } else { tw };
        any = true;
    }
    if any {
        out.extend(rows);
    }
    out
}

/// A river as a *vertical* wall of board tiles: columns of
/// `per_col` tiles each, filled down then right (column 0 holds the
/// first discards). The wall is `per_col` × [`board_tile_rows`] display
/// rows tall; each column occupies `width + 1` cells, where `width` is
/// the widest board tile in the wall (tiles are left-aligned in their
/// column). Returns the display rows and the wall's total width in
/// cells; an empty river yields no rows and zero width.
///
/// `tail` is the emphasis of the river's newest tile (its last
/// element) — `None` keeps every tile plain.
pub fn river_tile_wall(
    ids: &[TileId],
    scheme: Scheme,
    per_col: usize,
    tail: Option<Emphasis>,
) -> (Vec<String>, usize) {
    if ids.is_empty() {
        return (Vec::new(), 0);
    }
    let per_col = per_col.max(1);
    let rows_per = board_tile_rows(scheme);
    let width = ids
        .iter()
        .map(|id| board_tile_width(Some(id.kind()), scheme))
        .max()
        .unwrap_or(2)
        .max(2);
    // The wall's last tile is the river's newest — it wears the tail
    // emphasis.
    let last = ids.len() - 1;
    let tiles: Vec<Vec<String>> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let em = tail.filter(|_| i == last).unwrap_or(Emphasis::Plain);
            board_tile_em(Some(id.kind()), scheme, em)
        })
        .collect();
    // A single column is only as tall as its tiles; multiple
    // columns are as tall as a full column (the first ones are
    // always full).
    let cols = tiles.len().div_ceil(per_col);
    let height = (if cols <= 1 { tiles.len() } else { per_col }) * rows_per;
    let mut out: Vec<String> = vec![String::new(); height];
    for (c, col) in tiles.chunks(per_col).enumerate() {
        let slot = c * (width + 1);
        for (i, t) in col.iter().enumerate() {
            let layer = i * rows_per;
            for r in 0..rows_per {
                let row = &mut out[layer + r];
                let cur = cells(row);
                if cur < slot {
                    row.push_str(&" ".repeat(slot - cur));
                }
                let w = cells(&t[r]);
                if w < width {
                    row.push_str(&" ".repeat(width - w));
                }
                row.push_str(&t[r]);
            }
        }
    }
    let total_w = (tiles.len().div_ceil(per_col).saturating_sub(1)) * (width + 1) + width;
    (out, total_w)
}

/// The remaining wall as a square grid of tile marks (`▯`): the side
/// is `ceil(sqrt(n))` and the grid fills row-major, so the square
/// loses exactly one tile each time a draw shrinks the wall. The
/// marks are plain characters — the caller styles them (dim). An
/// empty wall yields no rows.
/// One river chip: a 2-row × 4-cell bordered tile carrying the
/// suit-colored compact code, top row `╭4p╮`, bottom row `╰──╯`.
/// The compact tier's side walls stack these vertically. `tail` is
/// the chip's emphasis — the wall's newest tile wears a bold white
/// frame, the discard under claim a bold red one (the box tile's
/// border-color signal in chip form); the default chip is dim.
fn river_chip(kind: TileKind, tail: Option<Emphasis>) -> [String; 2] {
    let (top_c, bot_c, bottom, code) = match tail {
        Some(Emphasis::Claim) => (
            "╭".red().bold().to_string(),
            "╮".red().bold().to_string(),
            format!(
                "{}{}{}",
                "╰".red().bold(),
                "──".red().bold(),
                "╯".red().bold()
            ),
            code_styled(kind).bold().to_string(),
        ),
        Some(Emphasis::Latest) => (
            "╭".white().bold().to_string(),
            "╮".white().bold().to_string(),
            format!(
                "{}{}{}",
                "╰".white().bold(),
                "──".white().bold(),
                "╯".white().bold()
            ),
            code_styled(kind).bold().to_string(),
        ),
        _ => (
            "╭".dim().to_string(),
            "╮".dim().to_string(),
            format!("{}{}{}", "╰".dim(), "──".dim(), "╯".dim()),
            code_styled(kind),
        ),
    };
    let cw = cells(&code);
    let pad_l = (4 - 2 - cw) / 2;
    let pad_r = 4 - 2 - cw - pad_l;
    let top = format!(
        "{}{}{}{}{}",
        top_c,
        " ".repeat(pad_l),
        code,
        " ".repeat(pad_r),
        bot_c
    );
    [top, bottom]
}

/// A river as a *vertical wall of bordered chips*: columns of
/// `per_col` chips each, filled down then right (column 0 holds the
/// first discards). Each chip is the 2-row [`river_chip`]
/// (`╭4p╮` / `╰──╯`), so the wall is `2 × per_col` display rows
/// tall (a single partial column is only as tall as its chips); each
/// column occupies 5 cells. Returns the display rows and the wall's
/// total width in cells; an empty river returns `(Vec::new(), 0)`.
/// The compact card tier's side walls use this half-height wall.
///
/// `tail` is the emphasis of the river's newest chip (its last
/// element) — `None` keeps every chip dim.
pub fn river_chip_wall(
    ids: &[TileId],
    per_col: usize,
    tail: Option<Emphasis>,
) -> (Vec<String>, usize) {
    if ids.is_empty() {
        return (Vec::new(), 0);
    }
    let per_col = per_col.max(1);
    let cols = ids.len().div_ceil(per_col);
    let height = (if cols <= 1 { ids.len() } else { per_col }) * 2;
    let last = ids.len() - 1;
    let mut out: Vec<String> = vec![String::new(); height];
    for (i, id) in ids.iter().enumerate() {
        let chip = river_chip(id.kind(), tail.filter(|_| i == last));
        let col = i / per_col;
        let in_col = i % per_col;
        for (r, c) in chip.iter().enumerate() {
            let row = in_col * 2 + r;
            // The separator is one space *between columns* (a chip is
            // 4 cells, so a column stride of 5): key it on `col`, not
            // `in_col` — keying it on the row-within-column left a
            // spurious leading space on the first column's lower chips
            // (5 cells wide in a 4-wide strip, overflowing into the
            // center) and left adjacent columns touching.
            if col > 0 {
                out[row].push(' ');
            }
            out[row].push_str(c);
        }
    }
    (out, cols * 5 - 1)
}

/// The remaining wall's back: one blank board tile — no character
/// inside (the face is hidden; the wall's size is read from the count
/// the table prints beside it). The box scheme gets the 3×4-cell
/// bordered tile like every other board tile; the English label gets
/// one blank mark.
pub fn tile_back(scheme: Scheme) -> Vec<String> {
    match scheme {
        Scheme::Box => vec![
            "┌──┐".dim().to_string(),
            "│  │".dim().to_string(),
            "└──┘".dim().to_string(),
        ],
        _ => vec!["▯".dim().to_string()],
    }
}

/// The meld's dim word and the board kinds of its tiles (a chow's
/// three tiles, a pung's three, a kong's four — a concealed kong
/// the viewer cannot see is a run of `None`, the `??` tiles, FR-K4).
fn meld_word_kinds(meld: &sikwu::observation::MeldView) -> (String, Vec<Option<TileKind>>) {
    match &meld.kind {
        sikwu::meld::MeldKind::Chow(chow) => {
            let [a, b, c] = chow.tiles();
            ("chow".to_string(), vec![Some(a), Some(b), Some(c)])
        }
        sikwu::meld::MeldKind::Pung => ("pung".to_string(), vec![meld.tile; 3]),
        sikwu::meld::MeldKind::Kong { concealed } => {
            let word = if *concealed { "ckong" } else { "kong" };
            (word.to_string(), vec![meld.tile; 4])
        }
    }
}

/// One exposed meld as board tiles: the dim meld word plus the
/// tiles' display rows and the group's width in cells (the tiles
/// space-joined). A concealed kong the viewer cannot see renders
/// `??` tiles (FR-K4).
pub fn meld_group(
    meld: &sikwu::observation::MeldView,
    scheme: Scheme,
) -> (String, Vec<String>, usize) {
    let (word, kinds) = meld_word_kinds(meld);
    let rows_per = board_tile_rows(scheme);
    let tiles: Vec<Vec<String>> = kinds.iter().map(|k| board_tile(*k, scheme)).collect();
    let width = tiles.iter().map(|t| cells(&t[0])).sum::<usize>() + (kinds.len() - 1);
    let mut rows = Vec::with_capacity(rows_per);
    for r in 0..rows_per {
        let mut line = String::new();
        for (i, t) in tiles.iter().enumerate() {
            if i > 0 {
                line.push(' ');
            }
            line.push_str(&t[r]);
        }
        rows.push(line);
    }
    (word.to_string(), rows, width)
}

/// A side seat's exposed melds as bordered board tiles, laid out
/// vertically down the strip: each meld group occupies its own row
/// band — the dim meld word (centered on the strip's width) above
/// the group's board tiles, which are greedily wrapped to `wrap`
/// cells (a group wider than the strip wraps its tiles onto extra
/// tile rows, never spilling into the center). Each group yields
/// `1 + lines × board_tile_rows` display rows (the word row plus its
/// wrapped tile rows); the four-meld limit is the game's own (a hand
/// is four melds and a pair), so the band holds every exposed meld.
/// An empty meld list yields no rows.
pub fn side_meld_tile_rows(
    melds: &[sikwu::observation::MeldView],
    scheme: Scheme,
    wrap: usize,
) -> Vec<String> {
    if melds.is_empty() {
        return Vec::new();
    }
    let rows_per = board_tile_rows(scheme);
    let wrap = wrap.max(2);
    let mut out = Vec::new();
    for m in melds.iter() {
        let (word, kinds) = meld_word_kinds(m);
        // A group's tiles share one kind, so one width covers the
        // group (a chow's ranks differ, but the labels are
        // same-length — suited tiles of one suit are one width).
        let tile_w = board_tile_width(kinds[0], scheme);
        // A line of `k` tiles takes `k × tile_w + (k - 1)` cells.
        let per_line = ((wrap + 1) / (tile_w + 1)).max(1);
        let tiles: Vec<Vec<String>> = kinds.iter().map(|k| board_tile(*k, scheme)).collect();
        // The word row: the dim word centered on the strip.
        let wc = cells(&word);
        let pad = wrap.saturating_sub(wc) / 2;
        let mut rows = vec![format!("{}{}", " ".repeat(pad), word.dim().to_string())];
        for line in tiles.chunks(per_line) {
            for r in 0..rows_per {
                let mut row = String::new();
                for (i, t) in line.iter().enumerate() {
                    if i > 0 {
                        row.push(' ');
                    }
                    row.push_str(&t[r]);
                }
                rows.push(row);
            }
        }
        out.extend(rows);
    }
    out
}

/// A seat's exposed melds as board tiles: the meld groups are joined
/// (two cells between groups) and greedily wrapped into group rows of
/// at most `wrap` cells. Each group row yields `board_tile_rows` + 1
/// display rows: the label row (each group's word centered in its
/// slot) above the tile rows. An empty meld list yields no rows.
pub fn meld_tile_rows(
    melds: &[sikwu::observation::MeldView],
    scheme: Scheme,
    wrap: usize,
) -> Vec<String> {
    if melds.is_empty() {
        return Vec::new();
    }
    let rows_per = board_tile_rows(scheme);
    let groups: Vec<(String, Vec<String>, usize)> =
        melds.iter().map(|m| meld_group(m, scheme)).collect();
    // Pack the group indices into group rows (two cells between groups).
    let mut group_rows: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut used = 0usize;
    for (i, g) in groups.iter().enumerate() {
        let next = if cur.is_empty() { g.2 } else { used + 2 + g.2 };
        if next > wrap && !cur.is_empty() {
            group_rows.push(std::mem::take(&mut cur));
            used = 0;
        }
        used = if cur.is_empty() { g.2 } else { used + 2 + g.2 };
        cur.push(i);
    }
    if !cur.is_empty() {
        group_rows.push(cur);
    }
    let mut out = Vec::new();
    for gr in group_rows {
        let mut rows: Vec<String> = vec![String::new(); rows_per + 1];
        for &i in &gr {
            let (word, grows, w) = &groups[i];
            let wc = cells(word);
            let pad_l = w.saturating_sub(wc) / 2;
            let pad_r = w.saturating_sub(wc) - pad_l;
            rows[0].push_str(&" ".repeat(pad_l));
            rows[0].push_str(&word.as_str().dim().to_string());
            rows[0].push_str(&" ".repeat(pad_r));
            for r in 1..=rows_per {
                if i > 0 {
                    rows[r].push_str("  ");
                }
                rows[r].push_str(&grows[r - 1]);
            }
            if i < gr.len() - 1 {
                rows[0].push_str("  ");
            }
        }
        out.extend(rows);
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
/// box tile is a fixed 4 cells, the English label its own length.
pub fn tile_width(kind: TileKind, scheme: Scheme) -> usize {
    match scheme {
        Scheme::Box => BOX_TILE_W,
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

/// Greedily wrap a styled line to at most `width` cells. The string
/// is expected to already carry its leading indentation (which stays
/// on the first line); `indent` is the number of spaces prefixed to
/// each continuation line (counted toward `width`). Wraps at word
/// boundaries where possible; a single word wider than the line is
/// hard-split. A word is a maximal run of non-space text in which ANSI
/// escape sequences stay attached to the characters they style, so
/// wrapping never strands an escape. A line that already fits is
/// returned as-is; the empty string yields one empty line.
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

    // Tokens: single spaces and words (escapes ride along with their
    // characters; a sequence is `ESC` followed by bytes up to the
    // final alphabetic one — crossterm's SGR and cursor sequences all
    // terminate that way).
    let mut tokens: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut in_esc = false;
    for c in rest.chars() {
        if in_esc {
            word.push(c);
            if c.is_ascii_alphabetic() {
                in_esc = false;
            }
            continue;
        }
        if c == '\x1b' {
            word.push(c);
            in_esc = true;
        } else if c == ' ' {
            if !word.is_empty() {
                tokens.push(std::mem::take(&mut word));
            }
            tokens.push(" ".to_string());
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        tokens.push(word);
    }

    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut w = 0usize;
    let mut pending_space = false;
    for tok in &tokens {
        if tok == " " {
            // A joining space is held back until the next word is
            // placed (a flush drops it).
            if cur.is_empty() || pending_space {
                continue;
            }
            pending_space = true;
            continue;
        }
        let tw = cells(tok);
        if tw > avail {
            // A word wider than the whole line: flush, then
            // hard-split character by character (an escape opens and
            // closes around the characters it styles).
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                w = 0;
            }
            pending_space = false;
            let mut in_esc = false;
            for c in tok.chars() {
                if in_esc {
                    cur.push(c);
                    if c.is_ascii_alphabetic() {
                        in_esc = false;
                    }
                    continue;
                }
                if c == '\x1b' {
                    in_esc = true;
                    cur.push(c);
                    continue;
                }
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
        let join = usize::from(pending_space);
        if w + join + tw > avail && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            w = 0;
        }
        if pending_space && w > 0 {
            cur.push(' ');
            w += 1;
        }
        pending_space = false;
        cur.push_str(tok);
        w += tw;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `str::find` returns a byte offset — `│` is three bytes in
    /// UTF-8 — so the character (cell) position of the first match
    /// is the number of characters before it.
    fn find_chars(hay: &str, needle: &str) -> Option<usize> {
        let b = hay.find(needle)?;
        Some(hay[..b].chars().count())
    }

    /// Strip the basic SGR escapes a styled row carries (the box
    /// tile borders are dimmed), leaving the plain glyphs.
    fn plain(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' && chars.peek() == Some(&'[') {
                for c2 in chars.by_ref() {
                    if c2.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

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

    /// The side strips' meld band: one group per row band (the dim
    /// word over the group's bordered tiles), a group wider than the
    /// strip wraps its tiles onto extra tile rows, and the row count
    /// is exactly `1 + lines × board_tile_rows` per group.
    #[test]
    fn side_meld_tile_rows_stack_groups_and_wrap() {
        use sikwu::meld::{Chow, MeldKind};
        use sikwu::observation::MeldView;
        use sikwu::tile::TileKind::Suited;
        let pung = MeldView {
            by: sikwu::hand::Seat::South,
            kind: MeldKind::Pung,
            tile: Some(Suited(Suit::Dots, 2)),
            source: Some(sikwu::hand::Seat::East),
        };
        let chow = MeldView {
            by: sikwu::hand::Seat::South,
            kind: MeldKind::Chow(
                Chow::try_new([
                    Suited(Suit::Characters, 1),
                    Suited(Suit::Characters, 2),
                    Suited(Suit::Characters, 3),
                ])
                .unwrap(),
            ),
            tile: Some(Suited(Suit::Characters, 2)),
            source: Some(sikwu::hand::Seat::West),
        };
        let kong = MeldView {
            by: sikwu::hand::Seat::North,
            kind: MeldKind::Kong { concealed: false },
            tile: Some(Suited(Suit::Bamboo, 4)),
            source: Some(sikwu::hand::Seat::East),
        };
        // Box scheme, a strip wide enough for a chow (14 cells):
        // each group is one word row plus one tile row of three (a
        // kong's four tiles fit too at 19 cells — the test's wrap).
        let rows = side_meld_tile_rows(&[chow, pung], Scheme::Box, 19);
        assert_eq!(rows.len(), 8, "two box groups = 2 × (1 + 3) rows: {rows:?}");
        for r in &rows {
            assert!(cells(r) <= 19, "row {r:?} spills the strip");
        }
        // The word rows are the dim words, centered.
        assert!(rows[0].contains("chow"), "word row: {rows:?}");
        assert!(rows[4].contains("pung"), "word row: {rows:?}");
        // The tile rows are bordered tiles.
        assert!(
            rows[1].contains('┌') && rows[3].contains('└'),
            "tiles: {rows:?}"
        );
        // A 14-cell strip (three wall columns) wraps a kong onto two
        // tile lines (3 + 1) — the group still stays in the strip.
        let rows = side_meld_tile_rows(&[kong], Scheme::Box, 14);
        assert_eq!(rows.len(), 1 + 2 * 3, "wrapped kong: {rows:?}");
        for r in &rows {
            assert!(cells(r) <= 14, "row {r:?} spills the strip");
        }
        // English: one row per tile in a one-column strip (15 cells),
        // so a chow is a word row plus three tile rows.
        let rows = side_meld_tile_rows(&[chow], Scheme::English, 15);
        assert_eq!(rows.len(), 1 + 3, "english chow: {rows:?}");
        for r in &rows {
            assert!(cells(r) <= 15, "row {r:?} spills the strip");
        }
        // A concealed kong renders `??` tiles (FR-K4).
        let ckong = MeldView {
            by: sikwu::hand::Seat::North,
            kind: MeldKind::Kong { concealed: true },
            tile: None,
            source: None,
        };
        let rows = side_meld_tile_rows(&[ckong], Scheme::Box, 19);
        assert!(rows.iter().any(|r| r.contains("??")), "ckong: {rows:?}");
        // An empty meld list yields no rows.
        assert!(side_meld_tile_rows(&[], Scheme::Box, 14).is_empty());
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
    fn wrap_cells_keeps_ansi_escapes_attached() {
        // A styled label wraps at word boundaries without stranding
        // an escape sequence.
        let styled = format!(
            "{} {} {}",
            "south".blue(),
            "· 120.75 pts".bold(),
            "Au".magenta()
        );
        let lines = wrap_cells(&styled, 14, 0);
        assert!(lines.len() >= 2, "must wrap: {lines:?}");
        for l in &lines {
            assert!(cells(l) <= 14, "{l:?} too wide");
            // a stranded escape fragment would show up as literal
            // `[Nm` text in the plain rendering
            assert!(!plain(l).contains('['), "dangling escape in {l:?}");
        }
        // the words all survive, in order
        let joined: String = lines.iter().map(|l| plain(l)).collect::<Vec<_>>().join(" ");
        assert_eq!(joined, "south · 120.75 pts Au");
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
    fn board_tile_matches_the_in_hand_tile() {
        // The box board tile is the plain in-hand tile, 3 rows × 4 cells.
        let t = board_tile(Some(TileKind::Honor(Honor::East)), Scheme::Box);
        assert_eq!(t.len(), 3);
        assert_eq!(cells(&t[0]), 4);
        assert_eq!(cells(&t[1]), 4);
        assert_eq!(cells(&t[2]), 4);
        assert!(t[1].contains("E"));
        // The English board tile is the bare label (1 row).
        let t = board_tile(Some(TileKind::Honor(Honor::East)), Scheme::English);
        assert_eq!(t.len(), 1);
        assert!(t[0].contains("east"));
        // A hidden kong is a blank ?? tile in every scheme.
        let t = board_tile(None, Scheme::Box);
        assert_eq!(t.len(), 3);
        assert!(t[1].contains("??"));
        assert_eq!(
            board_tile(None, Scheme::English),
            vec!["??".dim().to_string()]
        );
        assert_eq!(board_tile_width(None, Scheme::Box), BOX_TILE_W);
    }

    #[test]
    fn river_tile_rows_wrap_box_tiles() {
        let all = TileId::all();
        // Nine tiles with distinct codes (1p 2p 3p 4p 1s 2s 1m 2m E).
        let ids: Vec<TileId> = [0, 4, 8, 12, 36, 40, 72, 76, 108].map(|i| all[i]).to_vec();
        // 9 box tiles at 5 cells each (4 + the joining space) need 44
        // cells for 9 on one row — a 30-cell wrap holds 6 + 3.
        let rows = river_tile_rows(&ids, Scheme::Box, 30, None);
        assert_eq!(rows.len(), 6, "two tile rows of 3 display rows");
        for row in &rows {
            assert!(cells(row) <= 30, "{row:?} too wide");
        }
        // each tile row's three display rows are aligned
        assert_eq!(cells(&rows[0]), cells(&rows[1]));
        assert_eq!(cells(&rows[1]), cells(&rows[2]));
        assert_eq!(cells(&rows[3]), cells(&rows[4]));
        assert_eq!(cells(&rows[4]), cells(&rows[5]));
        // river order is kept (the first tile's box is at the left edge)
        assert!(plain(&rows[1]).starts_with(&format!("│{}│", code(ids[0].kind()))));
        assert!(river_tile_rows(&ids[0..0], Scheme::Box, 30, None).is_empty());
    }

    #[test]
    fn river_chip_wall_grows_down_then_right() {
        // Five distinct tiles, three per column: two columns (3 + 2)
        // and six display rows (3 chips × 2 rows each).
        let all = TileId::all();
        // Five distinct tiles (1p 2p 3p 1s 2s).
        let ids: Vec<TileId> = [0, 4, 8, 36, 40].map(|i| all[i]).to_vec();
        let (rows, width) = river_chip_wall(&ids, 3, None);
        assert_eq!(rows.len(), 6);
        assert_eq!(width, 2 * 5 - 1);
        // Column 0 holds the first discards: chip 0 on the top row,
        // chip 2 at row 4 of the same column.
        assert!(rows[0].contains(code(ids[0].kind()).as_str()));
        assert!(rows[4].contains(code(ids[2].kind()).as_str()));
        // Chip 3 (the fourth discard) starts column 1 on the top row.
        assert!(rows[0].contains(code(ids[3].kind()).as_str()));
        // A single partial column is only as tall as its chips.
        let (rows1, width1) = river_chip_wall(&ids[..2], 3, None);
        assert_eq!(rows1.len(), 4);
        assert_eq!(width1, 4);
        // An empty river yields nothing.
        let (rows0, width0) = river_chip_wall(&[], 3, None);
        assert!(rows0.is_empty());
        assert_eq!(width0, 0);
    }

    #[test]
    fn river_tile_wall_grows_down_then_right() {
        let all = TileId::all();
        // Seven tiles with distinct codes (1p 2p 3p 1s 2s 1m E).
        let ids: Vec<TileId> = [0, 4, 8, 36, 40, 72, 108].map(|i| all[i]).to_vec();
        // 7 tiles, 2 per column: 4 columns, 6 display rows (box).
        let (rows, width) = river_tile_wall(&ids, Scheme::Box, 2, None);
        assert_eq!(rows.len(), 6);
        assert_eq!(width, 4 * 5 - 1);
        for row in &rows {
            assert!(cells(row) <= width);
        }
        // column 0 (the first two tiles) starts at the left edge
        assert!(plain(&rows[1]).starts_with(&format!("│{}│", code(ids[0].kind()))));
        // the third tile (column 1, top) sits 5 cells right of the first
        assert_eq!(
            find_chars(&plain(&rows[1]), &format!("│{}│", code(ids[2].kind()))),
            Some(5)
        );
        // the wall keeps river order down the columns
        assert!(plain(&rows[4]).contains(&format!("│{}│", code(ids[1].kind()))));
        assert!(river_tile_wall(&ids[0..0], Scheme::Box, 2, None) == (Vec::new(), 0));
    }

    /// The `Latest` emphasis (a seat's most recent discard): a bold
    /// white border in the box scheme — strong but neutral, distinct
    /// from the dim plain border, the cyan draw, the yellow
    /// selection, and the red claim — and a bold label in the English
    /// scheme (the claim stays bold red). The SGR codes are
    /// crossterm's 256-color forms (`38;5;15` white, `38;5;9` red,
    /// `38;5;14` cyan, `38;5;3` yellow, `2` dim, `1` bold).
    #[test]
    fn latest_emphasis_is_a_bold_white_tile() {
        let k = TileKind::Honor(Honor::East);
        let t = box_tile(k, Emphasis::Latest);
        assert_eq!(t.len(), 3);
        for row in &t {
            assert_eq!(cells(row), 4);
            assert!(row.contains("\x1b[1m"), "bold: {row:?}");
            assert!(row.contains("\x1b[38;5;15m"), "white: {row:?}");
            assert!(!row.contains("\x1b[2m"), "not dim: {row:?}");
            assert!(!row.contains("\x1b[38;5;14m"), "not cyan: {row:?}");
            assert!(!row.contains("\x1b[38;5;3m"), "not yellow: {row:?}");
        }
        // The English label is bold under Latest; the claim stays
        // bold red; the plain label (a suited tile — winds are bold
        // by themselves) carries no bold.
        let suited = TileKind::Suited(Suit::Characters, 5);
        let latest = board_tile_em(Some(suited), Scheme::English, Emphasis::Latest);
        assert_eq!(latest.len(), 1);
        assert!(latest[0].contains("\x1b[1m"), "bold label: {:?}", latest[0]);
        let claim = board_tile_em(Some(suited), Scheme::English, Emphasis::Claim);
        assert!(
            claim[0].contains("\x1b[38;5;9m"),
            "red claim: {:?}",
            claim[0]
        );
        let plain_l = board_tile(Some(suited), Scheme::English);
        assert!(
            !plain_l[0].contains("\x1b[1m"),
            "plain label: {:?}",
            plain_l[0]
        );
    }

    /// The river renderers mark the river's newest tile (its last
    /// element) with the tail emphasis: the styling changes, the
    /// glyphs never do, and every other tile stays byte-identical to
    /// the plain rendering.
    #[test]
    fn river_rows_mark_the_newest_tile() {
        let all = TileId::all();
        let ids: Vec<TileId> = [0, 4, 8].map(|i| all[i]).to_vec(); // 1p 2p 3p
        let plain_rows = river_tile_rows(&ids, Scheme::Box, 100, None);
        let tail_rows = river_tile_rows(&ids, Scheme::Box, 100, Some(Emphasis::Latest));
        assert_eq!(plain_rows.len(), tail_rows.len(), "same shape");
        // The newest tile sits at the row's right end: its three
        // display rows wear the Latest emphasis (the plain
        // rendering's dim border is gone).
        let last = board_tile_em(Some(ids[2].kind()), Scheme::Box, Emphasis::Latest);
        for r in 0..3 {
            assert!(
                tail_rows[r].ends_with(&last[r]),
                "row {r}: {:?}",
                tail_rows[r]
            );
            assert!(!plain_rows[r].ends_with(&last[r]));
        }
        // The first tile is untouched.
        let first = board_tile(Some(ids[0].kind()), Scheme::Box);
        for r in 0..3 {
            assert!(
                tail_rows[r].starts_with(&first[r]),
                "row {r}: {:?}",
                tail_rows[r]
            );
        }
        // A one-tile river: the tile itself wears the mark.
        let one = river_tile_rows(&ids[2..], Scheme::Box, 100, Some(Emphasis::Latest));
        assert_eq!(one[0], last[0]);
        // An empty river yields nothing (no panic on the tail).
        assert!(river_tile_rows(&[], Scheme::Box, 100, Some(Emphasis::Latest)).is_empty());
    }

    /// The walls (box tiles and compact chips) mark the river's
    /// newest tile the same way — it is the wall's last tile, where
    /// ever that sits (a lone partial column here).
    #[test]
    fn river_walls_mark_the_newest_tile() {
        let all = TileId::all();
        let ids: Vec<TileId> = [0, 4, 8, 36, 40].map(|i| all[i]).to_vec();
        // Box wall: 2 per column — columns [0,1] [2,3] [4]; the
        // newest tile (2s) sits alone in the last column's top rows.
        let plain_w = river_tile_wall(&ids, Scheme::Box, 2, None);
        let tail_w = river_tile_wall(&ids, Scheme::Box, 2, Some(Emphasis::Latest));
        assert_eq!(plain_w.0.len(), tail_w.0.len());
        let last = board_tile_em(Some(ids[4].kind()), Scheme::Box, Emphasis::Latest);
        for r in 0..3 {
            assert!(
                tail_w.0[r].ends_with(&last[r]),
                "row {r}: {:?}",
                tail_w.0[r]
            );
            assert!(!plain_w.0[r].ends_with(&last[r]));
        }
        // Chip wall: the newest chip wears the bold white frame, the
        // claim emphasis the bold red one; the plain wall is dim.
        let plain_c = river_chip_wall(&ids, 2, None);
        let tail_c = river_chip_wall(&ids, 2, Some(Emphasis::Latest));
        let chip = river_chip(ids[4].kind(), Some(Emphasis::Latest));
        assert!(tail_c.0[0].ends_with(&chip[0]), "{:?}", tail_c.0[0]);
        assert!(tail_c.0[1].ends_with(&chip[1]));
        assert!(!plain_c.0[0].ends_with(&chip[0]));
        let claim_c = river_chip_wall(&ids, 2, Some(Emphasis::Claim));
        let claim_chip = river_chip(ids[4].kind(), Some(Emphasis::Claim));
        assert!(claim_c.0[0].ends_with(&claim_chip[0]));
    }

    #[test]
    fn tile_back_is_a_blank_board_tile() {
        let b = tile_back(Scheme::Box);
        assert_eq!(plain(&b[0]), "┌──┐");
        assert_eq!(plain(&b[1]), "│  │");
        assert_eq!(plain(&b[2]), "└──┘");
        // The English label's back is a single blank row.
        let back = tile_back(Scheme::English);
        assert_eq!(back.len(), 1);
        assert_eq!(cells(&plain(&back[0])), 1);
    }

    #[test]
    fn meld_tile_rows_render_groups_with_labels() {
        use sikwu::hand::Seat;
        use sikwu::meld::{Chow, MeldKind};
        use sikwu::observation::MeldView;
        use sikwu::tile::{Suit, TileKind::Suited};
        let chow = MeldView {
            by: Seat::East,
            kind: MeldKind::Chow(
                Chow::try_new([
                    Suited(Suit::Characters, 4),
                    Suited(Suit::Characters, 5),
                    Suited(Suit::Characters, 6),
                ])
                .unwrap(),
            ),
            tile: Some(Suited(Suit::Characters, 5)),
            source: None,
        };
        let pung = MeldView {
            by: Seat::East,
            kind: MeldKind::Pung,
            tile: Some(Suited(Suit::Dots, 8)),
            source: None,
        };
        let rows = meld_tile_rows(&[chow, pung], Scheme::Box, 40);
        assert_eq!(rows.len(), 4, "label row + 3 tile rows, one group row");
        for row in &rows {
            assert!(cells(row) <= 40, "{row:?} too wide");
        }
        // the label row carries both words, the tile rows both groups
        assert!(rows[0].contains("chow"));
        assert!(rows[0].contains("pung"));
        assert!(rows[2].contains("8p"));
        // a narrow wrap splits the groups onto their own rows
        let rows = meld_tile_rows(&[chow, pung], Scheme::Box, 15);
        assert_eq!(rows.len(), 8);
        // hidden kong: blank tiles, no panic
        let ck = MeldView {
            by: Seat::West,
            kind: MeldKind::Kong { concealed: true },
            tile: None,
            source: None,
        };
        let (word, grows, width) = meld_group(&ck, Scheme::Box);
        assert_eq!(word, "ckong");
        assert_eq!(width, 4 * 4 + 3);
        assert!(grows[1].contains("??"));
        assert!(meld_tile_rows(&[], Scheme::Box, 40).is_empty());
    }
}
