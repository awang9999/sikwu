# Repl UI backlog

Improvement areas identified on 2026-12-07 from a full read of the
repl (then `examples/repl/`; since the workspace split it lives in the
`repl/` crate — `main.rs`, `repl.rs`, `tui.rs`, `tiles.rs`). The repl
is its own crate now (a standalone binary with `crossterm`), so the
engine in `src/` stays frozen and terminal-free (the TUI is a pure
presentation layer over the public observation; F1 is unchanged).

**Status legend:** `done` = landed (see git log) · `pending` = not started.
The 2026-12-07 implementation run — **#3 → #4+#6 → #1+#2 → #11+#12 → #17 → #5+#8 → #13 → #10** —
is complete. A 2026-12-08 run landed **#7 → #9 → #14 → #16 → #15**; the backlog is now fully done.

## High value — followability

1. `done` — **AI moves are instant; the human cannot follow a hand.**
   `play_hand_tui` applies all three AIs back-to-back with no render between
   moves and no pacing; the only trace of a hand is the feed's last ≤3 lines
   (buffer capped at 8). Fix: a short beat between AI moves (default 200 ms,
   `--instant` to disable) with a redraw per move, plus a bold "on-turn" seat
   label so the eye can track play; any key hurries, `q` quits.
2. `done` — **No event log.** An `f` key opens a scrollable full-log
   overlay (the feed buffer is raised to 200 lines; hand separators
   `══ hand N — dealer X ══` are pushed to the feed).

## High value — decisions

3. `done` — **Opaque free-form errors.** A parse failure flashed one generic
   message. `parse_free_form` now returns `Result<Command, ParseError>` with
   user-facing reasons: unknown verb, malformed shape (with the expected
   form), not-a-tile, "you don't hold X" (provably: discards are always
   legal), or "you can't <verb> right now". Found while landing it:
   **the parser rejected the display codes the table prints** (dots as
   `5p`, the dragons `Rd`/`Gd`/`Wd`, the two-letter flowers — the engine's
   wire names only), so typing what you read failed; `parse_tile` now
   accepts both (client-side mapping; engine/wire untouched).
4. `done` — **No confirm on tsumo/ron.** A false win is the costliest
   mistake (penalty + replay on the same wall) and was one ⏎ from a
   preselected hand. The selector now asks for a second ⏎ (or `y`) on
   `tsumo`/`win`; any other key goes back to the selection. Typed commands
   skip the confirm (they are deliberate).
5. `done` — **The result frame loses the river.** The hand-result frame
   replaces the card table; the winning discard and discard sequence are
   invisible at hand end. Fix landed: on the result frame, `b`/`B` toggles
   the final card table (the river, the side walls, and the last discard —
   the winning discard when the hand ended on one). `draw_result_frame`
   reports whether the rich frame is on screen (the classic terminal frame
   fallback *is* the card table, so there is nothing to restore there), and
   the toggle draws `board_frame` with its own prompt. The layout harness
   now drives the hand through the terminal phase too, so the final-table
   rendering holds the same window/overlap invariants.

## Medium value — polish

6. `done` — **Help screen lagged the feature set.** `h` now covers the seat
   orientation (opposite/left/right, counter-clockwise play), the tile
   border colors (cyan drawn / yellow selected / red under claim), the
   tenpai line, the claim pulse, and the tsumo/win confirm. The welcome
   frame points at `h`.
7. `done` — **Silent truncations.** The action-area note is hard-capped
   at 2 wrapped lines and the claims-phase hand in mini mode truncates to 2
   lines; both now mark the cut with a trailing "…" on the last kept line
   (a third line would cost a row the bands may not have, so the content
   stays cut — only the silence is gone).
8. `done` — **Input buffer has no caret.** The cursor is hidden globally;
   the typed command shows as `> 5m` with no insertion point. A soft
   (inverted) cursor cell at the buffer end. Related: crossterm paste events
   are swallowed (`Ok(_) => {}`) — enable bracketed paste. Both landed: the
   status line carries a reversed-space caret at the buffer end (the real
   cursor stays hidden; `clip_cells` is ANSI-aware, so a clipped line never
   splits the escape), and `TermGuard` enables/disables bracketed paste.
   `wait_key`/`wait_key_timed` take a `paste_sink: Option<&mut String>`;
   only the input buffer registers one, and `paste_into` folds a pasted
   chunk into the single-line buffer (every whitespace run — pasted text
   often carries newlines — becomes one space; a paste never leads with a
   space). Pinned by `paste_into_folds_whitespace`.
9. `done` — **Numbered selection in claims.** `1`/`2`/`3` picks the n-th
   selector item and plays it (⏎ plays the selection, so the digit is the
   whole interaction). A digit past the last entry falls back to a typed
   character, and a digit typed into a non-empty buffer stays in the buffer
   (digits are never command tokens — the parser takes letter verbs and tile
   codes) — so the shortcut only fires on a bare digit at an empty buffer,
   which in a claims window is exactly the claim pick. Documented in the
   help screen.
10. `done` — **Dealer marker inconsistent** (the card table marked only your
    seat; the result frame marked every seat). The marker now rides
    `seat_label` itself, so all four card-table labels and the result frame
    agree; the header still names the dealer absolutely. Pinned by
    `exactly_one_seat_label_marks_the_dealer` (every human seat; the header's
    "dealer East" is a different string and is excluded via
    ends-with-after-ANSI-strip).

## Robustness

11. `done` — **Off-by-one: side-wall fit vs. render (confirmed).** The fit
    loop reserved `per_col = (hi - 3 - mo) / side_rows_per` but the render
    anchored the wall at `side_wall0 = 4` with `per_col * side_rows_per`
    rows — a one-row mismatch. Unified on the render's row budget (rows
    `4 ..= hi - mo`). The #12 harness also surfaced three more real layout
    bugs at small windows, all fixed here: (a) the you-label was centered
    on the full window and spilled into the side strips at narrow widths —
    now constrained to the center region; (b) the inter-column separator in
    `river_chip_wall` keyed on `in_col > 0` instead of `col > 0`, so chip
    rows overflowed into the next column; (c) the side walls' overflow was
    unbounded — a deep game's 20-tile wall needed 3 overflow columns per
    side at the minimum window, eating the whole center (`zone_avail`
    collapsed to 1–2). The overflow is now bounded to one column per side
    (the wall shows its most recent `strip + 1 column` tiles; older ones
    stay in the feed), and every center-region element (opposite river/melds,
    zone block, feed, your label/river/melds) is constrained to the clear
    region so none can spill into an overflow column. The top/bottom rivers
    are also trimmed to their band's `ro` lines (most recent kept) so an
    exhausted game's river no longer overflows into the meld band.
12. `done` — **TUI regression tests.** `tui::layout_tests` drives a seeded
    hand to completion through the real `card_table` path and asserts, at
    every frame and across a window sweep (minimum `44×20` up through
    larger, all tile schemes), that (a) every cell is inside the window and
    (b) no two cells on a row overlap (the invariant that catches #11 and
    the overflow/river bugs it surfaced). Deterministic — no live pty, no
    process spawning, so it cannot hang `cargo test`.

## Minor

13. `done` — Runtime glyph-scheme toggle. `T` (uppercase — lowercase
   `t` stays in the buffer, it starts `tsumo`) cycles box ↔ english
   mid-game. `cycle_scheme` also clears the sticky card-table pass
   (english tiles are far wider, so a pass chosen under the old scheme
   may no longer fit — the same reset a resize performs); the selector
   follows the new scheme and its tile mode re-derives on the next
   draw. `--tiles` now only picks the starting style. The layout
   harness now sweeps the english scheme too (it had never been
   layout-tested — `test_repl` takes a scheme), so the runtime style
   holds the same in-window/no-overlap invariants. Pinned by
   `cycle_scheme_toggles_and_clears_sticky`; the help screen, the
   welcome note, the `--tiles` reference, and the crate docs all point
   at the toggle.
14. `done` — Closing frame ranks the seats (1st–4th) instead of raw scores.
    The `ranked_scores` line (pure over `match_.scores`, so the closing
    frame bolds it and the test drives it directly) orders the seats by
    score, ties share a rank (1, 1, 3), and the human's seat is marked
    "you" (bold, like in-game). Pinned by
    `ranked_scores_orders_and_marks_the_human` (every human seat; an
    all-tie match is all 1st).
15. `done` — Low-wall indicator. The wall count in the middle zone
    (`× N` beside the tile back) is the strategic signal: when ≤ 10
    live tiles remain (one seat's draw cycle — exhaustion, and the
    draw hands random AIs lean on, are within reach) it carries a
    "!" marker — red+bold while a discard is under claim, yellow
    otherwise — and, on the pacing frame between AI moves, pulses
    bold ↔ dim on a 500 ms timer (the claim flash's period). A pulse
    timeout is not a hurry: the beat's remaining time runs on, and
    only a key or the beat's end leaves the loop (treating a pulse as
    a hurry would end the beat at the first pulse). The threshold and
    the marker live in `zone_rows` (pure over the wall count —
    pinned by `wall_count_marks_the_short_wall`: marker present in
    every phase at 10, absent at 11, pulse bold only on the on
    phase, no effect on a long wall), and the help screen's tile
    legend documents the count's forms. The block's rows are
    left-aligned on the tile back's left edge — the back renders
    intact (the count hangs to the middle row's right; centering the
    block on its widest row used to slide the middle row left of the
    border rows) — and the placement anchors on the back, centering
    it in the clear region (pinned by
    `wall_back_keeps_its_rows_aligned`).
16. `done` — Cosmetics: the seat-choice labels now wear the same wind-blue
    as the in-game seat labels (the seat chosen wears the color it wears at
    the table); the status-row's `.to_string().as_str()` concat is a named
    `format!`; the `feed` doc comments were already consistent ("the most
    recent three") — re-checked and left as-is.
17. `done` — **Launcher: `--help` lists every option.** `--help` was
    unhandled (it fell into the parse-error path and exited 2). `-h`/
    `--help` now print a full option reference (stdout, exit 0): the
    no-options default (interactive TUI, seat asked at the welcome
    screen), `--auto`, `--seat` (E/S/W/N, full names, 1..4; ignored with
    `--auto`), `--seed` (decimal or 0x-hex, default 0xC0FFEE,
    determinism), `--stay`, `--instant` (TUI-only pacing), `--tiles`
    (box/english, client-side only), plus run examples. Parse
    slips now name the offending flag/value specifically (stderr, exit
    2) with a pointer to `--help`. `repl::tests::help_lists_every_option`
    pins the contract: every flag the parser accepts must appear in the
    help text.

## Verification bar

`cargo build` · `cargo test` · `cargo clippy --all-targets` (zero
warnings) · `cargo fmt --check` · `cargo doc --no-deps` — plus the frame
invariant harness for UI work. Since the workspace split there is no
feature-mode split: the root `Cargo.toml` sets `default-members = [".",
"repl"]`, so a bare workspace command covers the engine *and* the repl
(before the fix a bare `cargo test`/`clippy` at the root silently tested
the engine alone).

---

## Backlog II — 2026-12-07 (fresh survey after #1–#17 landed)

A second full read of the current `repl/` crate: the first backlog is
fully in, the following is still open. Same verification bar.

### Input handling

1. `done` — **Ctrl-C is unhandled and leaks into the command
   buffer.** Raw-mode ^C arrived as `Char('\u{3}')` and landed in the
   input buffer as an invisible control character (submitting it
   yielded a cryptic "no such command"); in the other frames it was a
   silent no-op. `to_key` now maps it to a dedicated `Key::CtrlC` and
   drops the other C0 control characters (they are never command
   text); every frame treats Ctrl-C as the abort key — it clears a
   pending input buffer, cancels a selector/confirm, and leaves the
   match from the other frames (the closing frame still prints). Fix
   found while landing it: during a pending tsumo/win confirm, Esc/`q`
   quit the whole game instead of honoring the confirm's own "any
   other key goes back" promise — now both return to the selection.
   The help screen shows `esc / ^c` for the abort. Pinned by
   `ctrl_c_maps_to_the_abort_key_and_controls_are_dropped`.
2. `pending` — **No ↑/↓ anywhere it helps.** `Key::Up | Key::Down`
   are no-ops in `selector_loop` (row-wise selection or history
   recall); the log overlay scrolls one line per press, no
   PageUp/PageDown or top/bottom jump.
3. `pending` — **Long typed input hides its own caret.** The status
   line is clipped at the window edge, pushing the soft caret and the
   tail of the buffer off-screen (cap or scrolled view).

### Documented layout limits

4. `done` — **The bottom band moved one row when the action area's
   height changed between phases** (a claims frame is a row taller
   than a discard frame) — the "fixed bands" promise broke at the
   moment a claim opened. Closed by the action-area reservation:
   `Repl::reserved_action_h` bounds the play frames' action area at
   its worst case across the phases (note, tenpai, hand, selector,
   caret, status — plus the transient error row for `full`), and
   `card_table_reserved` budgets the table for the richest
   reservation that fits the window and covers the frame's actual
   height (full → common → the frame's own height). The bottom
   band's anchor is now a function of the window and the pass alone,
   so the band stays put when the phase changes; on a window too
   small for the reservation (or once the board has grown past it —
   a meld band eats the side wall's budget) the frame's own height
   serves, as before. A side river whose budget cannot hold a single
   column now fails the pass (the resize notice) instead of rendering
   a board with invisible side rivers — the reservation made that
   geometry reachable. Pinned by
   `the_bottom_band_stays_put_across_phases` (the you label's row is
   identical in the discard and the claims frame),
   `the_action_reservation_covers_the_worst_case_frames` (the bound
   components), and `a_side_river_without_a_column_fails_the_pass`
   (the fit predicate).
5. `done` — **A side seat with four exposed melds on a very tight
   window spilled its fourth meld line onto the note row.** Closed
   by #17: the side melds live in their own bottom-anchored band in
   the strips (not the shared note-row-adjacent band), and a pass
   whose band would not fit degrades to the compact tier or the
   resize notice instead of spilling.
16. `done` — **The side seats' melds were invisible.** The left/right
   strips showed their labels and river walls, but an exposed meld
   only rendered when the strip was wide enough to hold the widest
   group line whole (19 cells in the box scheme, 35 in English) —
   and the strip's natural width is 1–2 columns, so the condition
   never held and the left/right seats' pungs, kongs and chows
   simply vanished from the table. They now render always, as
   compact text (the bracketed meld strings joined with two spaces
   and wrapped to the strip's width — the same language and wrap as
   the center's compact meld band, so a word wider than the strip is
   hard-split rather than spilling into the center), and the meld
   band's height accounts for the actual wrap line count of the
   worse side seat, so the side walls' budget clears the melds the
   way it clears the center's band. Pinned by
   `side_melds_render_in_the_strips`; the golden layout sweep
   re-asserts the in-window/no-overlap invariants with side melds
   on. (Superseded in the card tier by #17 — the text form remains
   the compact tier's rendering.)
17. `done` — **The side melds were cramped text under the river.**
   #16's compact text shared the bottom band with your melds, and
   a long wall grew right up against it. The side strips are
   restructured: the melds sit right below the seat labels,
   top-anchored at row 4, and the wall is top-anchored below them,
   one row of space in between — in the card tier each meld is a
   row band of bordered board tiles (the dim meld word over the
   group's tiles; the strip starts at the wall-column count that
   fits the widest side group's full tile row — three, four for a
   kong — so a group never splits across two lines, two tiles over
   one; up to the game's four-meld limit), the compact tier keeps
   the compact text. The band's height is the worse side seat's
   actual row count (`sm`, independent of the center's `mo`); the
   band plus the space row must fit the content zone (`sm <= hi -
   5`, the wall's rows are `5 + sm..=hi`), and a pass whose band
   would not fit degrades instead of spilling. A zero budget
   (`per_col == 0`, the space too small for one tile) shows no wall
   tiles at all — the overflow column included — so a tile can
   never render into the space or the band. Pinned by the updated
   `side_melds_render_in_the_strips` (word + tile codes + borders in
   the strips), `side_wall_starts_one_row_below_the_side_melds`
   (the guaranteed space row, from the cells alone),
   `side_meld_tiles_render_on_one_row` (the exact bordered shape of
   a chow's one line), and
   `side_meld_tile_rows_stack_groups_and_wrap`; the golden layout
   sweep re-asserts the in-window/no-overlap invariants.

### Followability

6. `done` — **The newest river tile isn't emphasized.** The last
   discard was only visible in the middle zone's block, which
   degrades away first on tight windows — and the side rivers are
   vertical walls where recency is easy to lose. Every river now
   marks its newest tile: `Emphasis::Latest` — a bold white border in
   the box scheme (strong but neutral: distinct from the dim plain
   border, the cyan draw, the yellow selection, and the red claim) and
   a bold label in the English scheme; the claim's bold red mark stays
   while the discard is under claim. Covers the card-tier rows and
   side walls (the bounded overflow column included — the mark rides
   when the newest tile sits past the main wall) and the compact
   tier's code lines and chips; the result frame's revealed hands stay
   plain (a hand is not a river). The help legend names the mark.
   Pinned by `latest_emphasis_is_a_bold_white_tile`,
   `river_rows_mark_the_newest_tile`,
   `river_walls_mark_the_newest_tile`,
   `code_rows_mark_the_newest_code`; the layout sweep re-asserts the
   in-window/no-overlap invariants with the marks on.
7. `done` — **No match progress in the header.** A "hand N of M"
   total would lie — the dealer keeps the deal on their own win and
   false hands replay, so the hand count is open-ended even under the
   default rules. The always-true signal is the prevailing wind (the
   game runs all four winds, FR-M3): the header now reads
   `hand 5 · round East (1/4)`, and the short degraded form keeps the
   progress (the dealer name drops first). Pinned by
   `header_shows_the_wind_progress`.
8. `pending` — **Scores jump without context.** The seat labels show
   the new absolute score with no per-seat Δ since the last hand.
9. `pending` — **The event log is flat.** Hand separators are
   unstyled; no jump-to-hand or search over the 200-line feed.

### Polish / accessibility

10. `pending` — **No colorless mode** (`--no-color` / `NO_COLOR`)
    for monochrome terminals.
11. `done` — **The flashing is on by default and obnoxious** (the
    claim prompt and the short-wall count pulse bold ↔ dim on a 500
    ms timer). First shipped as an opt-out (`--no-flash`, the pulses
    on by default); the default flipped the same day: the pulses are
    now OFF by default and `--flash` is the opt-in. The marks stay
    either way — the claim prompt keeps its own colors, the wall
    count keeps its ! at ≤ 10 tiles; only the blink is gated. The
    help screen's pulse lines advertise the flag.
12. `done` — **Help silently truncates on short windows** (no
    "… more" marker, no pagination). A truncated help block now ends
    in a yellow marker on the last row — `… more help — resize taller
    to see it all · any key to continue` (narrow windows get a
    shortened form). The fit rule is a pure helper (`help_fit`) with
    a test: a block that overflows loses its tail *and* one row kept
    clear as the marker's spacer, so the marker never overlaps a
    content row.
13. `done` — **Fan names are unexplained** in the result frame
    (no glossary or reference). `?` on the result/terminal pause
    opens a read-only overlay: every `FanName` the engine can score
    (34), each with its faan and a one-line gloss — the names the
    frame prints (the Debug names, as rendered). The engine is
    frozen, so a coverage test pins the glossary against the engine's
    full variant list: a fan the engine can emit but the glossary
    misses (or a ghost the engine cannot score) fails the build.
    Scrolls like the log; the help screen and the result-frame status
    rows advertise the key.
14. `done` — **Context-sensitive status line** (the key help is
    width-adaptive but phase-static). The selector frame's status
    row now serves its three phases with their own keys: the in-turn
    discard (`⏎` plays a tile, a command may be typed), the claims
    window (`⏎` takes the preselected claim, 1/2/3 pick by
    position), and the tsumo/win confirm (`⏎` confirms — its esc/q go
    BACK, not quit, so the quit hint is dropped there). The wording
    is a pure helper (`select_status`) with a test that checks the
    phase split, the width tiers, and that every variant fits its
    tier's usable width (the row is drawn at col 1 inside the 2-cell
    border margin) — which surfaced a latent clip: the full in-turn
    line is 54 cells, so it now starts at `w >= 56` instead of 54,
    where it used to be silently clipped at the border.

### Bigger / optional

15. `pending` — **Mouse support** (crossterm can deliver mouse
    events; there are none today).
