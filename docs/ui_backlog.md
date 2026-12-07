# Repl UI backlog

Improvement areas identified on 2026-12-07 from a full read of
`examples/repl/` (`main.rs`, `repl.rs`, `tui.rs`, `tiles.rs`). Example-only
work — the engine in `src/` stays frozen (the TUI is a pure presentation
layer over the public observation; F1 is unchanged).

**Status legend:** `done` = landed (see git log) · `pending` = not started.
The 2026-12-07 implementation run goes in the order marked:
**#3 → #4 → #6 → #1+#2 → #11 → #12** (the rest stay pending).

## High value — followability

1. `pending` — **AI moves are instant; the human cannot follow a hand.**
   `play_hand_tui` applies all three AIs back-to-back with no render between
   moves and no pacing; the only trace of a hand is the feed's last ≤3 lines
   (buffer capped at 8). Fix: a short beat between AI moves (default 200 ms,
   `--instant` to disable) with a redraw per move, plus a bold "on-turn" seat
   label so the eye can track play; any key hurries, `q` quits.
2. `pending` — **No event log.** An `f` key opens a scrollable full-log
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
5. `pending` — **The result frame loses the river.** The hand-result frame
   replaces the card table; the winning discard and discard sequence are
   invisible at hand end. Fix: a key toggling back to the final card-table
   state, or a compact last-N-discards strip in the result frame.

## Medium value — polish

6. `done` — **Help screen lagged the feature set.** `h` now covers the seat
   orientation (opposite/left/right, counter-clockwise play), the tile
   border colors (cyan drawn / yellow selected / red under claim), the
   tenpai line, the claim pulse, and the tsumo/win confirm. The welcome
   frame points at `h`.
7. `pending` — **Silent truncations.** The action-area note is hard-capped
   at 2 wrapped lines (a third line vanishes); the claims-phase hand in mini
   mode does `truncate(2)` with no ellipsis. Add a "…" marker or size to fit.
8. `pending` — **Input buffer has no caret.** The cursor is hidden globally;
   the typed command shows as `> 5m` with no insertion point. A soft
   (inverted) cursor cell at the buffer end. Related: crossterm paste events
   are swallowed (`Ok(_) => {}`) — enable bracketed paste.
9. `pending` — **Numbered selection in claims.** `1`/`2`/`3` for the n-th
   selector item (today: arrow or type the full chow run).
10. `pending` — **Dealer marker only on your seat** in the card table (the
    header names the dealer absolutely on a relative table; the result frame
    marks every seat — inconsistent).

## Robustness

11. `pending` — **Suspected off-by-one: side-wall fit vs. render.** In
    `card_table_pass` the fit loop reserves `per_col = (hi - 3 - mo) /
    side_rows_per`, but the render recomputes `(hi - 2 - mo) / side_rows_per`
    — one row more. When `(hi - 2 - mo) % side_rows_per == 0` and a late
    river fills ≥2 columns, the rendered wall lands one row into the bottom
    meld band (and the wall is drawn after the melds, so it overwrites).
    Verify with the no-overlap harness (#12); unify the expressions if
    confirmed.
12. `pending` — **No TUI regression tests.** Verification is manual pty.
    Plan: split the frame renderers into pure `*_frame(...) -> Vec<Cell>`
    functions (draw wrappers keep behavior), then a unit-test harness that
    builds seeded mid-hand/late-hand/terminal states and asserts, across a
    window-size sweep and all schemes, that (a) every cell is inside the
    window and (b) no later cell prints over an earlier cell's non-empty
    range (the invariant that would have caught #11).

## Minor

13. `pending` — Runtime glyph-scheme toggle (`t` cycles box/emoji/english);
    today restart-only.
14. `pending` — Closing frame ranks the seats (1st–4th) instead of raw scores.
15. `pending` — Low-wall indicator (the wall count pulses when short —
    exhaustion is a strategic signal).
16. `pending` — Cosmetics: seat-choice labels are white-bold but in-game
    seat labels are wind-blue; the status-row string concat
    (`.to_string().as_str()`) is clunky; the `feed` doc comments say the
    frame shows "the most recent four" lines but the code shows three.

## Verification bar (unchanged)

`cargo build` · `cargo test` · `cargo clippy --all-targets` (zero warnings,
both feature modes) · `cargo fmt --check` · `cargo doc --no-deps` — plus the
new frame invariant harness for UI work.
