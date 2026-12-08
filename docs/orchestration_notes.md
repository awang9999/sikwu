# Orchestration notes — carried across sessions

Context notes for the human + any agent picking up this project. The working
directory is the `sikwu` Rust Mahjong engine (MIT).

## How work flows here

- The human is the project owner; the main agent is the orchestrator.
- Four personas live in `docs/`: `planner_persona.md` (planner),
  `software_engineer_persona.md` (implementer/worker),
  `principal_persona.md` (code reviewer), and
  `mahjong_domain_expert_persona.md` (rules/scoring reviewer, domain tasks
  only).
- Every task runs through the agentic loop in `docs/agentic_loop.md`:
  determine → implement → review → decide, with a hard pause at the
  rejection cap (`MAX_REVIEW_CYCLES`) and adjustable settings
  (`QUESTION_BIAS`, `MAX_REVIEW_CYCLES`). Critical decisions percolate up
  as questions and are batched in the open-questions register below, so
  the human answers them all in one place.
- Verification bar: `cargo build`, `cargo test`, `cargo clippy
  --all-targets` (zero warnings), `cargo fmt --check`, `cargo doc
  --no-deps`. Pinned (T0.1.1): toolchain rustc >= 1.85, edition 2024;
  `src/lib.rs` carries `#![warn(missing_docs, clippy::all, clippy::perf,
  clippy::style, clippy::correctness)]` + `#![deny(unsafe_code)]` — also
  recorded in `docs/project_context.md`.
- Design decisions 1–5 (ruleset, scope, determinism, testing, crate layout)
  are resolved in `docs/architecture.md` §2; remaining open questions are
  registered above (Q1–Q11). Answer them before non-trivial implementation
  starts, and record resolutions in `docs/project_context.md` when they land.

## Loop state

The orchestrator updates this section at every checkpoint — task start,
question batch, each verdict, pause, completion — and a fresh orchestrator
session reads it first. "Open questions" is the single register the human
answers from.

- Current task (2026-12-07, after the #13 run): repl UI backlog
  item #10 — dealer-marker consistency (owner: "Let's fix the dealer
  marker inconsistency"). Marker consolidated into `seat_label` (all four
  card-table labels + result frame agree); pinned by
  `exactly_one_seat_label_marks_the_dealer`. Repl-crate-only; the engine
  in `src/` stayed frozen. Remaining: #7, #9, #14, #15, #16.
  * `T` (uppercase — lowercase `t` stays in the buffer, it starts
    `tsumo`) cycles box ↔ english mid-game. `Key::Tiles` is routed in
    `to_key`; `Repl::cycle_scheme` flips `glyphs` AND clears
    `sticky_pass` (english tiles are far wider — a pass chosen under
    the old scheme may not fit; the same reset a resize performs).
    The selector carries its own `scheme` field and is updated in the
    toggle branch (`sel.scheme = self.glyphs`); its `TileMode`
    re-derives from it on the next draw via `refresh_mode`, so no
    other state needed touching. `--tiles` now only picks the
    starting style.
  * Coverage: the layout harness now sweeps the ENGLISH scheme too
    (`test_repl` takes a scheme; it had been Box-only — english had
    never been layout-tested, and the toggle makes it a runtime
    state). New unit test `cycle_scheme_toggles_and_clears_sticky`.
    Help screen, welcome note, the `--tiles` reference, and the crate
    docs all point at the toggle.
  * Full bar green: build, 351 tests (299 engine + integration + doc
    + 24 repl), clippy 0, fmt, doc.
- Previous task (2026-12-07, after the workspace split): repl UI
  backlog items #5 + #8 (owner request: "Yes let's implement 5 and 8").
  Repl-crate-only (`repl/src/tui.rs` + `tiles.rs` tests); the engine in
  `src/` stayed frozen and terminal-free.
  * #5 (done): the result frame's `b`/`B` toggles the final card table
    (river, side walls, last discard — the winning discard when the
    hand ended on one). `draw_result_frame` now reports whether the
    rich frame is on screen (the classic terminal-frame fallback IS
    the table — nothing to restore there); the toggle draws
    `board_frame` (gained a `status` override) with its own prompt.
    The layout harness drives the hand through the terminal phase
    too, so the final table holds the same in-window/no-overlap
    invariants.
  * #8 (done): the input line has a soft reversed caret at the buffer
    end (the real cursor stays hidden; `clip_cells` is ANSI-aware, so
    a clipped line never splits the escape), and bracketed paste is
    enabled in `TermGuard` — note `EnableBracketedPaste`/
    `DisableBracketedPaste` live in `crossterm::event`, not
    `crossterm::terminal`. `wait_key`/`wait_key_timed` take
    `paste_sink: Option<&mut String>`; only the input buffer registers
    one; `paste_into` folds a pasted chunk into the single-line
    buffer (every whitespace run — pasted text often carries
    newlines — becomes one space; a paste never leads with a space).
    `paste_into_folds_whitespace` pins it.
  * Workspace fix found while verifying: a bare `cargo test` /
    `clippy` at the root was silently covering ONLY the engine — when
    the workspace root is itself a package, `default-members` defaults
    to the root package alone. Root `Cargo.toml` now sets
    `default-members = [".", "repl"]`, so every bare workspace command
    covers engine + repl. That fix surfaced two pre-existing
    `clone_on_copy` clippy warnings in `repl/src/tiles.rs` tests
    (hidden until now) — removed.
  * Help screen documents the result-frame toggle + paste; module
    docs updated. Full bar green: build, 350 tests (299 engine +
    integration + doc + 23 repl), clippy 0, fmt, doc.
- Previous task (2026-12-07, after the emoji removal): workspace split —
  the REPL is now its own crate (owner request: "Can we split the repl
  into its own crate?", so `cargo run` needs no feature flag). The
  engine in `src/` stays frozen and is now verifiably terminal-free.
  * `examples/repl/{main,repl,tui,tiles}.rs` → `repl/src/` (git mv,
    history preserved); new `repl/Cargo.toml` (package `sikwu-repl`,
    binary `sikwu-repl` — the usage line was already calling itself
    that), depending on `sikwu` by path + `crossterm` as an ordinary
    (non-optional) dependency.
  * Root `Cargo.toml`: `[workspace] members = ["repl"]` (the root
    package is implicit), `resolver = "2"`; the `crossterm` optional,
    the `repl-ui` feature, and the `[lints.cargo]` unused_dependencies
    allowance are all gone. `examples/` keeps only `demo.rs` + `sim.rs`.
  * `repl/src/main.rs`: the `#[cfg(feature = "repl-ui")]` gates and the
    no-feature stub main are gone (plain `mod` + `fn main`); crate docs
    and the `--help` examples now read `cargo run -p sikwu-repl`.
  * `justfile`: `just repl *args` → `cargo run -p sikwu-repl -- {{args}}`
    (`just` is not installed on this machine — the agent runs the
    expansion directly, still under `timeout`).
  * Docs: README quickstart + "where to look", ui_backlog header, and
    this note. Launch is now `cargo run -p sikwu-repl` (or from inside
    `repl/`, plain `cargo run`); the verification bar covers both
    crates from the root (`cargo test` = engine + repl crates; no more
    `--features repl-ui` mode split for clippy).
- Previous task (2026-12-07, after the backlog run): launcher polish
  + emoji-scheme removal (example-only, `examples/repl/`; the engine in
  `src/` stayed frozen).
  * #17 (done, commit 2d0ce0b): `--help`/`-h` prints the full option
    reference (stdout, exit 0) — previously unhandled, it fell into the
    parse-error path and exited 2. Parse slips now name the offending
    flag/value specifically (stderr, exit 2). `help_lists_every_option`
    pins the contract.
  * Emoji scheme (done, commit 8221b2c): removed `Scheme::Emoji`
    entirely (the `--tiles emoji` option, the `emoji()` glyph table,
    every match arm, the docs, and the welcome/help notes) — the user
    finds the Unicode Mahjong Tiles experience unnecessary and its width
    is font-dependent (1–2 cells) anyway, so the selector caret was
    never guaranteed aligned under it. `--tiles` now takes `box`
    (default) or `english`. The layout harness and all other code are
    scheme-generic (Box-only in the tests); `is_wide` keeps the
    mahjong-block range as a general width table.
- Previous task (2026-12-07): repl UI backlog run (example-only,
  `examples/repl/`; the engine in `src/` is frozen) — COMPLETE. The
  full list lives in `docs/ui_backlog.md` (16 items + #17); the run
  landed in order, one commit per verified checkpoint:
  * #3 specific free-form command errors — 2f28cfa (`parse_free_form`
    → `Result<Command, ParseError>`; `parse_tile` accepts display
    codes as well as wire names).
  * #4 tsumo/ron confirm + #6 help/welcome cover the features —
    b398733 (selector asks a second ⏎/y on tsumo/win; `h` covers
    keybindings, command forms, display codes, border colors, tenpai
    line, claim pulse, confirm, seat orientation).
  * #1 AI pacing + on-turn marker + #2 `f` event log — d00dae4
    (`--instant` flag, 200 ms `ai_pace`, board frame with last-action
    note + hurry line, `Key::Log` scrollable overlay, feed raised to
    200, hand separators, bold on-turn seat label).
  * #11 side-wall fit/render off-by-one + #12 layout regression
    harness — this commit. The off-by-one was real (fit reserved
    `per_col = (hi-3-mo)/side_rows_per`, the render anchored the wall
    at row 4 with `per_col*side_rows_per` rows); unified on the
    render's row budget. `tui::layout_tests` drives a seeded hand to
    completion through the real `card_table` path and asserts, at
    every frame across a window sweep (44×20 → larger, all schemes),
    that every cell is in-window and no two cells on a row overlap.
    The harness surfaced and fixed three more small-window layout
    bugs: the you-label spilled into the side strips (now constrained
    to the center/clear region), the `river_chip_wall` inter-column
    separator keyed on `in_col > 0` instead of `col > 0`, and the
    unbounded side-wall overflow ate the whole center in a deep game
    (now bounded to one column per side, most-recent tiles kept; the
    top/bottom rivers trim to their band's `ro` lines). Full bar
    green (build, 21 example tests incl. the harness, 299 lib +
    integration, clippy 0 both feature modes, fmt, doc).
  Remaining backlog items (#5 #7 #8 #9 #10 #13 #14 #15 #16) stay
  pending. Process rule held for the run: every command time-limited
  (`timeout`), no indefinite processes; the interactive TUI was never
  launched from the agent.
- Previous task (landed): TUI polish — the claim flash: highlight the
  discard under claim and pulse the claim/rob prompt. User request:
  "highlighting the discard + flash the claim prompt when a window
  opens". Landed in `tui.rs` + `tiles.rs`, presentation-only
  (driven purely by public state — `obs.current_discard`,
  `obs.my_claims`, the phase — no engine, wire, or scoring change):
  * Highlight: when a claim window is open (`current_discard` is
    set), the middle zone's last-discard tile and the "· discards"
    verb render bright red. `board_tile_em` gained an
    `Emphasis::Claim` variant (red bold border + code in the box
    scheme; red bold for emoji / english), and the `Line` variant
    recolors the feed tile. With no claim open the zone is exactly
    as before (plain tile, dim verb).
  * Flash: a claim/rob prompt pulses its note between bold and dim
    on a 500 ms cycle. A new `wait_key_timed` (crossterm
    `event::poll`) replaces the blocking `wait_key` while flashing;
    on each timeout the loop toggles and redraws. The flash is on
    only when a prompt is shown (`my_claims` non-empty) and the
    hand is not the in-turn selector — the in-turn discard
    selection stays still.
  * Verified (pty, seed 46, holding at a settled claims prompt):
    the note alternates bold/dim and the discard renders bright
    red; the in-turn frame does not pulse; box / emoji / english
    all correct; 0 overflows at 100×34 / 60×20 / 44×24. Full bar
    green: build, 7 test groups, clippy 0 both feature modes, fmt,
    doc.
  * Previous (landed, commit 2f89769): the tenpai readout — a
    green `tenpai — waits 5p 8s` line in the between-turns frame
    (the engine's 13-tile tsumo waits, scheme-aware, dropped if it
    wouldn't fit).
- Previous task (landed, commit 3070123): the hand-result frame —
  a dedicated terminal-pause frame revealing every seat's concealed
  hand (the winner's in the lower-middle); a three-step `ResultTier`
  ladder (All / Winner / Codes) renders every hand as bordered
  board tiles when it fits and degrades to compact codes, then to
  the classic frame; post-hand scores in the seat labels; verified
  100×34 / 80×24 / 60×20 / 44×24 + emoji, 0 overflows.
  PREVIOUS (landed as efe28c3): the full-bleed outer
  border — verified full bar green (build, tests, clippy 0 both
  feature modes, fmt, doc); pty: all static frames full-bleed with
  every state line inside, board frames with the header-only top
  border; full matches (seed 42) at 80×24 / 100×34 / 110×30 /
  120×40 / 60×20 / 44×24 + live resize chain, all 0 overflows;
  emoji + english schemes on every board frame. Known tight-window
  limit (pre-existing, not a regression): at 44 columns a side
  river past 12 chips overflows into the center on BOTH sides and
  the wall block drops out mid-game.
  PREVIOUS (landed as e6aa460): the wall indicator —
  `tiles::tile_back(scheme)` (box: blank 3-row box tile; glyph
  schemes: one dim `▯` row, U+25AF), the `ZoneVariant` ladder
  (Full → Line → Back → nothing, chosen on the zone's height AND
  clear width), zone-aware pass selection in `Repl::card_table`
  (`card_table_pass` returns `PassOut { cells, h, zone }`; a pass
  is chosen only while its zone holds the block's standard form,
  else the biggest zone serves), and `Selector::refresh_mode(wrap)`
  (the hand's Big/Mini mode is re-derived on every draw from the
  current width, so a live shrink degrades instead of failing).
  SUPERSEDED (Epic 4, CLOSED 2026-11-28 — see "EPIC 4 CLOSED" below
  and the verdict history): T4.1.1 COMPLETE; B1 (830e733) and B2
  (6889702, T4.2.1 part 2) LANDED 2026-11-26; B3 (T4.2.1 part 3,
  the rob WIN path) landed as B3a (b9a5f33) + B3b (e659131), C
  (6022d63), double-kong fix (f34b495), polish (9233159).
  USER REQUEST (2026-11-25): after the epic lands, extend
  examples/demo.rs with runnable claims scenarios (pung/chow/ron,
  boat rule, open kong) and provide run instructions.
  NOTE (2026-11-25): first T4.1.1 implementer attempt (single pass,
  one big brief) DIED at 15m18s on "Context size has been exceeded" —
  the child read ~21 files (whole-codebase read) to ~150-200k context
  with 0 writes; clean tree, nothing to salvage. Cause: T4.1.1's
  natural reading list exceeds what one subagent can hold even with a
  compacted parent (pool ~198-203k). Fix: split into A1/A2 with
  SURGICAL reading lists (see briefs); llama-server restarted before
  respawn (failed sessions hold cached KV; pool reloaded at 197,888).
  NOTE (2026-11-25): A1 implementer subagent DIED at 172m on "Context
  size has been exceeded" — but unlike the first attempt it left a
  SUBSTANTIAL implementation (2,406 insertions across 8 files; the
  overflow hit while it was verifying, not before writing). Orchestrator
  completed and secured it: 206/213 tests passed on arrival; the 7
  failures were all TEST-SIDE, not engine bugs:
  (1) four earthly-ron tests expected a non-limit 4-fan total — the
  engine (correctly, per the E2 limit formula) scores ron-on-dealer's-
  first-discard as Earthly 13 limit: [earthly 13, concealed_hand 1],
  raw 14 capped 13, 8192 pts (wind/dragon fans don't stack on a limit
  hand);
  (2) two claimant-discard tests forgot the always-claims model —
  every discard opens a claims phase, so the test must pass through it
  (or assert the phase stays open for an eligible seat);
  (3) the dealer-first-discard-off test's generic discard accidentally
  burned South's 1d pair (zero eligible → auto-advance), fixed with a
  discard of a non-claimable kind;
  (4) the boat-rule test's generic discard (2d) broke South's 1d wait
  (1d-2d-3d chow tenpai), so the repeat 1d was no longer a would-win —
  fixed by having South discard its drawn tile (5s, head pos 53) to
  keep the wait. Also fixed 7 clippy warnings in the new tests and
  fmt. Full bar green: 213 unit + 1 integration tests, release, clippy
  zero, fmt, doc, demo (demo's discard driver updated to pass through
  claims phases). Commit: f55651a. Engine behavior as implemented
  matches the spec; the domain reviewer will adjudicate the design
  choices (always-claims + zero-eligibility auto-advance, D7 ron
  resolution, kind-based boat rule) at review.
  NOTE (2026-11-25): A2 implementer subagent COMPLETED in 88m42s —
  no overflow; the surgical reading list worked. Commit 93853aa:
  open kong as a discard claim — eligibility (>=3 in hand, no exposed
  pung of the kind), ClaimOption::Kong offered in my_claims, priority
  win > kong > pung > chow, resolution (triplet leaves hand, claimed
  tile pops from the discarder's river, face-up kong meld with
  source, EventKind::Kong, replacement draw from the tail with the
  full flower chain). D1 honored at BOTH tail-draw sites (replacement
  and its flower chain) — exhaustion → explicit Terminal(Draw); the
  pre-existing advance_after_discard flower loop got the same fix.
  D2 via new state.last_tail_draw_was_kong: on_kong_replacement and
  on_flower_replacement are now mutually exclusive; a tsumo on the
  kong replacement scores WinOnKong (acceptance test pins 7 faan:
  SelfPick + WinOnKong + RedDragon + AllFourSeasons + AllFourFlowers).
  In-turn Kong{Concealed, Added} remain WrongPhase (T4.2.1). 6 new
  tests (219 unit total); the invariant counts kong melds as 4 tiles;
  DeadWallTooSmall doc extended per D1. Both A1 staging pins
  (Kong{Open} → WrongPhase in claims) replaced with
  kong_commands_are_rejected_outside_their_phases. Orchestrator
  independently re-ran the full bar: 219+1 debug/release, clippy 0,
  fmt, doc, demo — all green.
  NOTE (2026-11-26): B1 implementer COMPLETED in 105m46s — no
  overflow (third consecutive clean run with the surgical-list brief
  style). Commit 830e733: in-turn Kong{Concealed} in InTurn{
  Deal|Head|Tail} (four in the concealed hand) — rob flag off → form
  directly; on (FR-R1 default) → new Phase::RobKongClaims { tile,
  konger } with pass-only semantics (the other three each Pass; the
  RobKong { answered, eligible } record + invariant guard; eligible is
  all-false with the part-2 seam documented — Win → ClaimUnavailable,
  Kong{Added} → WrongPhase). Privacy: other seats see the meld with
  tile None (the staged MeldView rule, now with a real fixture where
  the kind is a live wait for a neighbor) and the event stream is
  tile-less (new EventKind::ConcealedKong { by }). FaanContext.
  concealed_kong_broke_menzen wired at all three construction sites
  from rules.concealed_kong_breaks_concealed_hand (default false) +
  the player's concealed kong. DOMAIN INSIGHT (recorded for review):
  the D1 exhaustion in the test is POINTER-CROSSING, not the dead
  boundary — after 8 flower turns the tail parks at 135 forever while
  the head drains; the kong must fire on the seat whose own draw
  takes the last live tile (live_remaining == 0 at turn start),
  where the replacement finds tail 135 < head 136. 9 new tests (228
  unit total); examples/debug_kong.rs scratch removed. Orchestrator
  independently re-ran the full bar: 228+1 debug/release, clippy 0,
  fmt, doc, demo — all green.
  NOTE (2026-11-26): B2 implementer COMPLETED in 272m (the long one
  — the D1 fixture for an added kong needed a 52-assignment wall,
  modelled in Python for deal/draw parity, in which the kong fires
  when North's own draw takes the last live tile and the replacement
  walks the full 8-flower tail 143→135 crossing the head). Commit
  6889702: Kong{Added} legal in InTurn{Deal|Head|Tail} (exposed pung
  + 4th copy in hand; missing either → InvalidTile; claimed turn / claims
  phase → WrongPhase per FR-C8). Declaration: the 4th tile leaves the
  hand (pending in the phase record), the rob phase opens ALWAYS (the
  orphans flag gates only the concealed kong). All-pass: the pung is
  upgraded IN PLACE to Kong{concealed: false} with source None (the
  meld.rs provenance rule), absorbing the pending tile; replacement via
  the now-shared kong_replacement_draw (D1 exhaustion → Terminal(Draw)
  at every tail-draw site). Phase gained added: bool; public
  projection shows the added kind (face-up) but tile None for
  concealed (FR-K4); new public EventKind::AddedKong { by, tile } vs
  the tile-less ConcealedKong. Double kong: state.double_kong_pending
  set ONLY by an added kong declared on a kong replacement
  (last_draw == (by, Tail) && last_tail_draw_was_kong — concealed kongs
  never set it, per the spec's added-kong scoping), read by tsumo_flags
  (KongOnKong 8 replaces WinOnKong 1), cleared in the discard path
  (the tsumo path reads it first, on the replacement turn). Tile
  conservation went SIGNED: +1 per extra multi-winner, −1 while an
  added kong's 4th tile is pending; new RobKongConsistency invariant.
  9 new tests (237 unit total) incl. the exact-fan fixtures: double
  kong tsumo = KongOnKong + SelfPick = 9; open-kong replacement tsumo
  = SelfPick + WinOnKong + one dragon = 3. Orchestrator independently
  re-ran the full bar: 237+1 debug/release, clippy 0, fmt, doc, demo
  — all green.
  NOTE (2026-11-26): B3 implementer DIED at 32m07s on "Context size
  has been exceeded" (auto-retry exhausted) — the FOURTH such
  failure, and the first to leave nothing: clean tree, no uncommitted
  work (verified; tests green at 237+1, B2 state). Session: /home/
  zander/.pi/agent/sessions/--home-zander-Desktop-everything-
  projects-sikwu--/2026-11-26T08-49-16-519Z_abec1c04-6f6c36ca-
  0f6f9397-436e.jsonl. Likely causes: the parent was 133k at launch
  (largest of any run) AND B3's brief is the biggest yet (D7/D8
  multi-rob machinery + orphans eligibility + 9+ hard wall
  fixtures). Mitigations recorded: compact parent before relaunch;
  fall back to the B3a/B3b split if it overflows again. B3 brief is
  preserved in the failed session (and the orchestrator message
  history) — re-spawn with the same brief text.
  NOTE (2026-11-26 16:35): B3a (17:53Z session) ALSO died — at
  10:05:43 local, exactly at the harness failure moment (session file
  frozen, no process, nothing written). Root cause identified:
  THREE-WAY pool contention. Besides the parent (148k — this session
  predates the compaction override so it will not auto-compact) and
  the child, an Open WebUI chat session (open-webui serve) held ~78k
  of the same 204k pool all afternoon (active 10:05–16:34).
  148k + 78k > 204k BEFORE any child starts — no subagent can run
  while (a) this parent is 148k+ and (b) the web chat is active.
  RESUME PLAN: user closes the Open WebUI chat (or stops the
  service) AND starts a FRESH orchestrator pi session in sikwu (it
  inherits state from this file + decisions register + failure
  memory; parent ~15k → child budget ~185k, comfortably inside the
  pool). Then relaunch with the B3a brief (text preserved in the
  17:53Z failed session and the orchestrator message of 2026-11-26
  ~09:53 local), then B3b (orphans-rob of a concealed kong +
  legality matrix), then C (T4.3.1), then reviews.
  RESOLVED (2026-11-27 16:45): B3a-retry ran 92 minutes before
  dying but LEFT 1131 lines of working implementation (the A1
  salvage pattern). The orchestrator completed it directly: fixed 4
  compile errors (3 fixture array sizes + a double reference), then
  5 failing tests — all test-side: (1) the two double-rob tests
  needed west_boat_pass: true (West is ron-eligible at step 2; the
  always-claims model waits for it), (2) the orphans test expected
  ConcealedHand to stack on ThirteenOrphans — E2 pins it excluded
  for special hands (raw 14 = 13+1, capped 13), (3) the fixture-A
  and fixture-C winners also score NoFlowers — West A = 5 faan =
  128 quarter units (PW+RD+NoFlowers+CH+RTK); East C = 5 (SW+PW+
  NoFlowers+CH+RTK), West C = 4 (RD+NoFlowers+CH+RTK); double-rob
  transfers [128,-192,64,0]. Also: the boat-rule pin in the main
  test was reworked — West's step-2 pass is cleared by the lap
  increment at step 6 before the step-7 kong, so the test now pins
  the kind back into passed_wins directly and requires the rob to
  proceed (the exemption is structural: the rob path never reads
  passed_wins). Committed b9a5f33 (the required 3a message). Bar:
  244 unit + 1 integration (debug+release), clippy 0, fmt/doc
  clean, demo runs (footer bumped to 244 + rob hint). B3b launched
  next.
  Orchestrator decisions recorded (local choices; domain reviewer may
  flag at review):
  - D1/Q12 RESOLVED: tail exhaustion during a kong replacement →
    Terminal(Outcome::Draw) as an EXPLICIT outcome, never a panic/
    .expect(). The dead_wall ≥ 8 bound stays: its proof covers the 8
    flower replacements (k-th tail draw at tail = 144−k ≥ 136 while
    head ≤ 144−dead ≤ 136). Kong replacements (9th+ tail draws) CAN
    legitimately exhaust the tail: tail capacity at a draw is coupled to
    the head (144 − head); worst case dead=14, head fully consumed at
    130 → 14 tail slots, while a hand can demand 8 flowers + 16 kongs
    (4 kongs × 4 players, FourKongs shape) = 24. So exhaustion is a
    reachable legal state; the physical rule is the hand ends in a
    draw. The bound's doc must be extended to say exactly this.
  - D2/Q13 RESOLVED: keep TurnSource::Tail as the single replacement
    source (flower OR kong); on_flower_replacement stays derived from
    it (FR-K2: win on a kong OR flower replacement scores WinOnKong —
    the flag name is a misnomer, the behavior is correct). Double-kong
    gets a SEPARATE small state field (last tail draw was a kong
    replacement), set on the kong replacement draw, read by tsumo
    scoring for KongOnKong, cleared on the next non-kong transition.
  - D3: T4.1.1 resolves the open kong from a discard FULLY (record the
    kong meld, remove the 3 hand tiles + the discard from the river,
    tail draw with exhaustion → Draw per D1, InTurn { claimant, Tail }).
    T4.2.1's "kong-side bookkeeping" = the in-turn paths (concealed /
    added), the RobKongClaims phase, FR-C8, the double-kong flag, and
    the FaanContext field.
  - D4: T4.1.1 extends the state invariants (principal N2):
    !pending_last_discard ⇒ live wall empty; first_dealer_discard_seen
    ⇒ dealer river non-empty; InTurn { Head|Tail } ⇒ last_draw ==
    Some((seat, source)); plus claims-phase invariants (discard is in
    the discarder's river, eligibility stored, answered ⊆ eligible).
  - D5: T4.1.1 converts the TurnSource::Claim debug_assert canaries into
    real rejections (principal N3 / FR-C8): Tsumo / Kong on a Claim
    turn → WrongPhase; only Discard is legal on a Claim turn.
  - D6 (boat rule, per task spec): the boat rule blocks only repeat
    rons on the SAME KIND; a robbed kong (a different physical tile,
    and not a discard claim) is not blocked by an earlier pass on that
    kind.
  - D7 (ron resolution timing, T4.1.1 part 1): a Win from an eligible
    seat resolves the claims phase IMMEDIATELY; the winner set is every
    ron-eligible seat that has not passed, independent of command
    arrival order (一炮多響 with multiple_winners on — the discarder
    pays the sum of each winner's payout; 截胡 with it off — the
    nearest counter-clockwise seat wins alone). Lower pending claims
    are voided; their later answers are WrongPhase.
  - D8 (multiple winners on a ROBBED kong, T4.2.1 part 3): the
    multiple_winners rule applies to simultaneous robs of a kong
    EXACTLY as it does to rons — on: every rob-eligible seat that has
    not passed wins, each scored and paid from the konger (transfers
    summed, zero-sum); off: the nearest counter-clockwise seat to the
    konger wins alone. A robbed kong never triggers liability (ron-
    shaped; liability is tsumo-only, FR-N2).
  Epic 3 state: closed. Bar at close: 197 unit + 1 integration tests,
    clippy/fmt/doc clean, release bar green; first external dependency
    landed: thiserror 2 (NFR-6 allow-list).
    * Pass A (30cd14d): T3.1.1 deal + flower passes (src/deal.rs).
    * Pass B (e7607ec): T3.2.1 engine skeleton — state/phase/command/
      event/observation + Engine, thiserror, Ord derives on tile kinds,
      wall fields pub(crate).
    * Pass C (081e419): T3.2.2 discard → draw loop, flower loop,
      exhaustion → Draw, lap + passed_wins.
    * Pass D (818f6b7): T3.2.3 tsumo + false win; best_scoring_shape
      extracted into src/scoring/fans.rs (shared with the fixture test).
    * Spec syncs: 91cac42 (T3.2.3 acceptance examples fixed for the
      no-claim era — concealed_hand always stacks), 24c756b (command
      module staging note).
    * Cycle 1 — domain NOT APPROVED (2 blocking: last_tile set on an
      empty live wall — a flower-as-last-tile hand double-scored
      LastCatch + WinOnKong; seq incremented before the fallible
      CompletedHand check). Fix 159237b (asserts + 3 pinning tests).
      Principal NOT APPROVED (1 blocking, reproduced in release: the
      flower-loop draw_tail().expect() panics for a valid HandSetup
      with dead_wall < 8 — streams cross before the 8th replacement).
    * Fix ae512ed: begin_hand rejects dead_wall < 8 via
      InvalidSetup::DeadWallTooSmall (proof: k-th tail draw at
      tail = 144−k ≥ 136 while head ≤ 144−dead ≤ 136) + 3 pinning
      tests. Cycle 2 — principal APPROVED (scoped re-review; tests
      proven discriminating in a pre-fix worktree; zero new findings).
      Domain verdict stands (both fixes are the domain reviewer's own
      proposals; the dead-wall bound is structural, no domain facts).
    * Nitpicks closed: domain N1 (deal-pass event grouping — kept,
      documented), N2 (meets_minimum recompute — cached total),
      principal N1 (stale T3.2.3 docs — ae512ed + 299c531).
    * Epic 4 seams (registered, NOT fixed — Epic 4 prep):
      - Q12 (was Q-E3-1, strengthened by principal): kongs add tail
        draws beyond 8 — M4 must define the explicit tail-exhaustion
        outcome (physical rule: the hand ends in a draw) and the
        dead-wall bound may need raising; the .expect() must not
        survive M4. RESOLVED by orchestrator decision D1 (2026-11-24):
        exhaustion → explicit Terminal(Draw); the dead_wall ≥ 8 bound
        stays, its doc extended.
      - Q13 (was Q-E3-2): on_flower_replacement is derived from
        TurnSource::Tail, which kong replacements will share — M4
        needs a richer last-draw record. RESOLVED by orchestrator
        decision D2 (2026-11-24): keep TurnSource::Tail unified
        (FR-K2 wants WinOnKong for both); double-kong gets a separate
        state field.
      - Q14 (was Q-E3-3, RESOLVED — orchestrator confirmed): a
        heavenly hand completed by a deal-pass flower replacement does
        not score WinOnKong (a deal pass is not a gameplay replacement;
        the total is clamped at 13 regardless — items list only).
      - Principal N2: before M4 starts, extend the state invariants to
        guard the flags Epic 4 will consume: !pending_last_discard ||
        live wall empty; !first_dealer_discard_seen || dealer river
        non-empty; InTurn { source: Head|Tail } ⇒ last_draw ==
        Some((seat, source)) full equality.
      - Principal N3: in T4.1.1, convert the TurnSource::Claim
        debug_assert! canaries into real rejections (tsumo/concealed/
        added kong → WrongPhase on a Claim turn).
  - Epic 2 CLOSED (APPROVED: domain cycle 1 + principal cycle 2; see
  verdict history).
  - Epic 2 state: closed. Bar at close: 158 unit + 1 integration tests,
    clippy/fmt/doc clean, release bar green; zero dependencies.
    * Pass A (e148836): T2.1.1 CompletedHand boundary, T2.1.2
      decompose_standard/special. Orchestrator spec fix 872b541:
      concealed-count invariant is 14 − 3×(#melds) — the spec's
      "−4×kong" line contradicted its own acceptance states (a kong's
      fourth tile is outside the canonical 14).
    * Pass B (75faacc): T2.2.1 fan data model + hand-shape fans.
    * Pass C (da41c93): T2.2.2 wind/dragon + flower fans, T2.2.3
      winning-condition fans, total_fan, meets_minimum; latent
      limit-branch double-list bug fixed en route.
    * Pass D (0be7c19): T2.3.1 payout (Points, spicy tables, InexactSplit
      boundary for base-≡4(mod 8)), T2.3.2 penalties + liability. Spec
      sync 0b46e27 (winner: Seat param; base-4 decision recorded).
    * Pass E (2c944e7): 7 exit fixtures in testdata/scoring/ +
      fixture-mirror integration test.
    * Cycle 1: domain APPROVED (2 domain questions, 4 nitpicks); both
      questions resolved by the orchestrator against the cited Wikipedia
      table verbatim — all honors/nine gates = 10 (13/15 variant tables
      covered by Q1's Ruleset-flag assumption), small winds = pair of the
      4th wind. Principal NOT APPROVED (2 blocking: debug_assert!-only
      guards that silently corrupt money paths in release —
      false_win_penalty /3 truncation, payout winner==discarder).
    * Fix 8985a1f (assert! + 2 should_panic tests, 158 tests, release
      verified). Cycle 2: principal APPROVED (scoped fix re-review;
      reviewer proved both regression tests discriminable on pre-fix
      code). Domain verdict stands (fix touches no domain facts).
    * Nitpicks N1–N4 closed by orchestrator in e345bac (hand_tile_counts
      dedup, apply_liability tsumo-shape debug_assert, raw-bound comment,
      tasks.md T2.3.1 base-8 label).
    * Q8 CLOSED (resolved, not by human): the E2 domain review verified
      the great-dragons liability algorithm as implemented (FR-N2/A8,
      meld order = completion order, concealed pungs complete at win
      time) and approved it — Q8's keep-open condition was not met.
  - infra note: the recurring "Context size has been exceeded" subagent
    failures are KV-cache pool exhaustion on the local llama.cpp server
    (one unified KV pool shared across slots; a bloated parent session +
    subagents overflow it) — not brief size. CORRECTED (2026-11-19
    post-mortem, A/B verified): the pool is auto-sized at model load and
    VARIES PER LOAD (journal `n_ctx_slot` history: 165,632 → 199,168 on
    consecutive loads the same day, same stock config; range observed
    165,632–203,264, typical ~200k). The 165,632 figure I pinned as
    "the pool" was a low outlier, not the steady state. The "option B"
    layer offload (`n-gpu-layers=50` + `cache-ram=-1`) was tested and
    REVERTED: it changed the pool by <1% (noise) and decode speed by 0%
    (warm: ~76 tok/s small ctx, ~37 tok/s at 16k ctx; the earlier
    63.3/64.4 tok/s figures were cold-slot artifacts). Config is stock
    again: `n-gpu-layers=99`, `parallel=1`, `ctx-size=262144` (the
    configured 262k is never reached — the unified-KV sizing settles
    ~200–202k; that's the working pool). Mitigations in place:
    compaction reserveTokens=49152 for the llama model in
    ~/.pi/agent/settings.json (NEW SESSIONS ONLY — a
    session started before the change keeps its old threshold and can
    bloat past the pool headroom), subagents run SEQUENTIALLY, lean
    briefs, and a low load (n_ctx_slot < ~180k) is usually cured by
    `systemctl --user restart llama-server`. Two more lessons:
    (1) FAILED subagent sessions keep holding
    their cached KV — after repeated failures, restart the service
    (`systemctl --user restart llama-server`) to flush the pool; the
    router reloads the model on demand. (2) Before spawning a subagent,
    check the parent session's slot size in the journal (`journalctl
    --user -u llama-server | grep n_tokens`); if parent + expected
    subagent peak > ~200k, compact first (`/compact` in the TUI or let a
    message cross the threshold).
- Open questions (from the architecture proposal, `docs/architecture.md` §16):
  - [Q1] (architecture, orchestrator, —) Which published HK fan table is canonical? Context: published tables differ (seven pairs standard or not; nine gates; all-flowers 2 faan vs 1 each; HKMA 10-faan cap vs 13). Assumption: the Wikipedia "Hong Kong mahjong scoring rules" table as written in architecture.md §9, HKMA differences behind Ruleset flags (seven pairs on, cap 13).
  - [Q2] (architecture, orchestrator, —) Dead wall size for a 144-tile wall? Context: 14 is the common convention; some tables use 13+1. Assumption: 14, configurable via `Ruleset::dead_wall`.
  - [Q3] (architecture, orchestrator, —) Dice and seat-draw ritual in v1? Context: physical setup ritual, not game logic. Assumption: `begin_hand` accepts dealer + pre-ordered wall; optional seeded `dice` utility later.
  - [Q4] (architecture, orchestrator, —) Liability (包牌) scope? Context: HKMA covers great dragons + twelve-tile; home tables often extend to great winds, all honors, full flush. Assumption: HKMA set on, extensions off, all behind flags.
  - [Q5] (architecture, orchestrator, —) Seven pairs and kongs? Context: some seven-pairs tables disallow kongs in the hand. Assumption: kongs allowed, configurable.
  - [Q6] (architecture, orchestrator, —) Claims on the dealer's first discard? Context: some tables forbid them. Assumption: allowed, configurable flag.
  - [Q7] (architecture, orchestrator, —) 一炮多響 vs 截糊 default for multiple winners? Context: home tables vary. Assumption: multiple winners (一炮多響) on, configurable.
  - [Q8] RESOLVED (E2 domain review, 2026-11-15): the liability algorithm
    as implemented (FR-N2/A8: meld order = completion order, concealed
    pungs complete at win time) was verified and approved — keep-open
    condition (domain dispute) never met.
  - [Q9] (rules, implementer pass B, cycle 1) Default spicy table — Full or Half? Context: FR-R1 lists `spicy` as (Full|Half) with no default; the AC-2 worked example can't disambiguate (both tables agree through 4 faan). Assumption: Spicy::Full (primary table in the A1 reference; recorded in `Ruleset::spicy` docs + test).
  - [Q10] (rules, orchestrator, E1 review prep) OneLimitHand exactness policy: the /3 penalty split is inexact for standard stakes (cap 8192/3 at base 8). Design now enforces base % 12 == 0 via validate() rule 5 (exact-by-construction; standard stakes 8/16/32 must use PayCapToAll). Alternative if rejected: a documented rounding policy in the payout layer instead of a validate rule.
  - [Q11] (rules, orchestrator, E1 review prep) Confirm the DiscarderHalf (半銃) distribution as designed: ron → discarder pays half the stake, the other two pay quarters each (total = full stake), per FR-S5 / architecture §9.5. Alternative house reading: discarder pays half, others pay nothing (total = half stake).
  - [Q12] RESOLVED (orchestrator decision D1, 2026-11-24): tail
    exhaustion during a kong replacement → Terminal(Outcome::Draw),
    explicit, never .expect(); the dead_wall ≥ 8 bound stays (it
    provably covers the 8 flower replacements) and its doc is extended
    to record that kong replacements (9th+ tail draws) can legally
    exhaust the tail (capacity 144 − head vs worst-case demand 24).
  - [Q13] RESOLVED (orchestrator decision D2, 2026-11-24): TurnSource::Tail
    stays the single replacement source (FR-K2 wants WinOnKong for both
    flower and kong replacements); double-kong gets a separate state
    field (last tail draw was a kong replacement) cleared on the next
    non-kong transition.
- Verdict history:
  - T0.1.1: APPROVED (cycle 1, principal only — no tiles/rules touched). 2
    nitpicks (crate-doc link, justfile bar completeness) closed by
    orchestrator in d01fe00; full bar re-run green.
  - Epic 1 (9b2dd3f..b530310): cycle 1 — domain APPROVED (3 nitpicks,
    no blocking); principal NOT APPROVED (blocking: kind_index rank
    guard was debug_assert!-only → release builds silently aliased
    48 out-of-range rank/suit combos into other kinds' slots; 2
    nitpicks converged with domain's). Fix pass 1e10ccc (worker, scoped
    to the blocking finding; verified by orchestrator incl. release
    mode). Cycle 2 — principal APPROVED (fix resolved; zero new
    findings; full bar green in debug + release, 56 tests). Nitpicks
    closed by orchestrator in caac29f. Process note: cycle 2 re-review
    was scoped to the principal (the blocking-finding raiser); the
    domain verdict stands because the fix touches no domain facts.
    Bar at close: 56 tests, clippy/fmt/doc clean, release bar green.
  - Epic 2 (e148836..2c944e7 + 8985a1f fix + e345bac polish): cycle 1 —
    domain APPROVED (2 questions resolved by orchestrator against the
    cited reference verbatim; 4 nitpicks); principal NOT APPROVED (2
    blocking, both debug_assert!-only guards on money paths — release
    mode silently truncated the OneLimitHand /3 split and corrupted
    zero-sum transfers on winner==discarder; both reproduced in release
    by the reviewer). Fix pass 8985a1f (worker, scoped: two plain
    assert!s + two should_panic tests; 158 tests, release verified). Cycle
    2 — principal APPROVED (fix resolved, zero new findings, tests
    proven discriminable on pre-fix code). Nitpicks N1–N4 closed by
    orchestrator in e345bac. Bar at close: 158 unit + 1 integration
    tests, clippy/fmt/doc clean, release bar green, zero dependencies,
    7 scoring fixtures in testdata/scoring/.
  - Epic 3 (30cd14d..299c531): cycle 1 — domain NOT APPROVED (2
    blocking: last_tile FR-K6 corner — a flower as the last live tile
    double-scored LastCatch + WinOnKong, doubling the payout; seq
    mutated before a fallible check in tsumo); principal NOT APPROVED
    (1 blocking, reproduced in release: the flower-loop draw_tail
    expect panicked for a valid HandSetup with dead_wall < 8 — the 8th
    tail replacement crossed the head stream). Fix passes 159237b
    (domain's own proposal) and ae512ed (InvalidSetup::DeadWallTooSmall,
    dead ≥ 8, with proof). Cycle 2 — principal APPROVED (scoped
    re-review of ae512ed; fix point-for-point, tests proven
    discriminating in a pre-fix worktree, zero new findings). Domain
    verdict stands (the fix was the domain reviewer's own proposal;
    the dead-wall bound is structural, no domain facts). Nitpicks
    closed by orchestrator (deal-pass event grouping kept +
    documented; meets_minimum recompute; stale T3.2.3 docs ×2 in
    ae512ed + 299c531). Epic-4 seams registered as Q12/Q13 + two
    invariant/canary TODOs (principal N2/N3). Bar at close: 197 unit
    + 1 integration tests, clippy/fmt/doc clean, release bar green,
    thiserror 2 (first dependency, NFR-6 allow-list), 7 scoring
    fixtures unchanged.
- Settings in effect: QUESTION_BIAS=BALANCED, MAX_REVIEW_CYCLES=2

## Recently landed

- Engine core (Epic 3) — `src/deal.rs`, `src/state.rs`, `src/phase.rs`,
  `src/command.rs`, `src/event.rs`, `src/observation.rs`, `src/engine.rs`:
  the deal (53 head draws, 8-bounded round-robin flower passes), the
  turn loop (flower loop, exhaustion → Draw, lap bookkeeping), the
  tsumo win + false win through the E2 pipeline, per-seat
  `Observation` with terminal winner-hand reveal, and the full
  `Command`/`Event`/`Outcome` surface (claims land in Epic 4).
  Approved by domain + principal; see verdict history.
- `src/scoring/` (Epic 2) — the scoring core: `CompletedHand` boundary,
  standard/special decomposition, the full 34-entry fan table with
  FR-S2 exclusions + limit-hand formula, `total_fan`/`meets_minimum`,
  exact quarter-point `Points` with both spicy tables,
  `apply_liability`, `false_win_penalty`, FR-N2/A8 `liability`, and 7
  scoring fixtures under `testdata/scoring/` (JSON harness lands at
  T6.1.1). Approved by domain + principal; see verdict history.
- `docs/architecture.md` — high-level design for the Hong Kong (Cantonese)
  144-tile engine: state machine, command surface, observation API, fan /
  payout scoring, determinism, testing strategy, milestones M0–M6. Resolves
  decisions 1–5 in `project_context.md`; raises Q1–Q11 above.
- `docs/requirements.md` — requirements with stable FR-*/NFR-* IDs,
  assumptions A1–A8, system acceptance criteria AC-1–AC-10, and
  requirement→task traceability.
- `docs/tasks.md` — implementation breakdown: epics E0–E6, 26 tasks,
  conventions (tile names, fixture layout, quarter-point money math,
  invariants, staging notes), dependency order, per-task acceptance
  criteria and recorded task-level assumptions.

## Carry-over

- (none yet)

## B3b startup failure (2026-11-27 16:26) — fixed, relaunch pending

B3b (`impl-E4-B3b`) died in ~28 seconds with bare exit 1, no session file,
zero model requests. Root cause: the machine restart poisoned
`~/.pi/agent/models-store.json` — the llama.cpp catalog came back as
`{"models": []}` (same incident class as the pre-Epic-4 models-store
poisoning). Any fresh `pi` child failed at startup with
`Model "llama.cpp/unsloth/Qwen3.8-27B-GGUF:Q4_K_M" not found`; my own
session survived only because it had the model resolved pre-restart.
FIX: reseeded the store by running pi's own
`createLlamaProvider().provider.refreshModels(mockContext)` against the
live server (script pattern kept in /tmp/reseed-llama-store.mjs). Store
now carries the unsloth chat model (reasoning: true, ctx 201984) + its
classifier entry; `pi --list-models` resolves it. (The user's new
`JonathanColetti/Qwen3.8-27B-Uncensored-GGUF:Q4_K_M` preset is on the
server but unloaded, so the refresh did not persist it — normal.)

NEW BLOCKER before relaunch: Open WebUI auto-started after the restart
and has a LIVE conversation in the pool (slot 0, 85k tokens and growing
at 16:44 — not a pi session; no new session files). That is the exact
three-way contention that killed B3a. Plan: user closes/stops the Open
WebUI chat -> restart llama-server for a clean pool -> relaunch B3b with
the same brief. Repo untouched: clean at c18236a (B3a = b9a5f33).

## B3b landed — T4.2.1 COMPLETE (2026-11-27 17:20)

`impl-E4-B3b` finished in 25m32s (no overflow; clean launch after the
model-store fix + Open WebUI stopped). Commit e659131 (4 files:
engine +474/-72, state, event, demo footer 246; no docs, no deps).
Orchestrator independently verified: 246 + 1 tests (debug+release),
clippy 0, fmt/doc clean, demo runs. Seams confirmed:
rob_concealed_would_win = decompose_special contains ThirteenOrphans
ONLY (line ~910; eligibility at 1729 for concealed vs 1820 for added,
konger excluded); PhasePublic projection `tile: (*added).then_some(...)`
(concealed stays None pre-win, FR-K4); RobKongWin now carries the tile
(the win is the reveal); GameState.concealed_rob_konger set on win
(2074), cleared in begin_hand (719), conservation +1 at terminal (530),
expected_concealed lets the konger keep its 14-tile pre-kong hand (488).
Tests: an_orphans_wait_robbs_a_concealed_kong (limit formula 13+1
capped 13 = 32768 quarter units, konger pays full, konger keeps 4x,
privacy asserted pre-win), a_standard_win_is_not_orphans_eligible
(ClaimUnavailable — orphans-only pin), a_concealed_kong_with_no_
orphans_waiter_is_pass_only (renamed seam test), flag-off + B1/B3a
tests unmodified. Skipped (noted): the optional two-orphans-eligible
double-rob — needs ~26 hand placements; D8 machinery already covered
by the added-kong tests and the conservation formula is
winner-count-independent.

NEXT: C = T4.3.1 (ron-side finish: rob-kong payments under both payer
modes, liability-never-on-ron, flag reset across begin_hand), then the
Epic 4 review range, then the user-requested claims demo.

## C (T4.3.1) landed — Epic 4 implementation COMPLETE (2026-11-28)

impl-E4-C finished in 60m35s, no overflow. Commit 6022d63
(engine.rs +658 test module, demo footer 251; ZERO production-code
changes — the ron path and no-liability-on-ron were already correct).
Orchestrator verified: 251 + 1 tests (debug+release), clippy 0, fmt/doc
clean, demo runs; all five new tests present; DiscarderHalf double-rob
transfers [112,-96,32,-48] re-derived by hand from the 128/64 stakes
(zero-sum OK).
New pins: a_double_rob_splits_the_konger_half (DiscarderHalf double-
rob); GREAT_DRAGONS_FIXTURE + drive_to_great_dragons_third_claim with
3 tests — a_great_dragons_ron_pays_the_discarder_and_never_the_liable_
seat (liability trigger armed, ron: liable seat pays ZERO),
a_great_dragons_ron_under_discarder_half_splits_half_and_quarters,
a_great_dragons_tsumo_redirects_the_payout_to_the_dragon_claimant
(same hand tsumoed: payout IS redirected to the White-pung claimant —
both sides of FR-N2 pinned); hand_level_flags_are_fresh_at_the_
begin_hand_boundary (two-hand session: every hand-level flag fresh at
the boundary).
Epic 4 code range for review: f55651a..6022d63 (A1, A2, B1, B2, B3a,
B3b, C + the docs commits between).

NEXT: Epic 4 review, sequential per the KV pool rules — (1) Mahjong
Domain Expert, (2) Principal Engineer; MAX_REVIEW_CYCLES 2; then the
user-requested claims demo extension in examples/demo.rs.

## Epic 4 domain review — CLOSED (2026-11-28)

Cycle 1 (review-E4-domain, 27m29s, .pi/plans/2026-11-28-sikwu-
epic4-review-domain.md): VERDICT: NOT APPROVED. One BLOCKING: the
double kong (KongOnKong) was detected by a current-turn proxy
(last_draw == (seat, Tail) && last_tail_draw_was_kong — no tile kind)
instead of FR-K5 4th-tile provenance; the engine's OWN primary pin
encoded the wrong behavior (dealt 4th tile, declared on a kong-
replacement turn → 9 faan instead of 2; 508-point over-score; the
genuine deferred double kong under-scored the other way). One nitpick:
missing T4.1.1 pin — a ron on the final discard scoring LastCatch
(behavior was already correct). Everything else adjudicated domain-
correct (claim ladder, boat rule, all kong forms, both rob paths,
payer/liability, privacy).
Fix pass (fix-E4-dk1, 149m49s, commit f34b495, 255 + 1 tests):
GameState.last_kong_replacement [Option<TileKind>; 4] provenance
tracking (set on replacement settle ~1658, cleared on discard ~689 /
kong consumption ~1575, begin_hand reset); added_kong reads +
consumes it (~1827); primary pin rewritten to a genuine kong-on-kong,
new negative pin (dealt 4th tile → 2 faan), deferred pin (head-turn
declaration, 9 faan), begin_hand test extended, LastCatch ron pin
added. Orchestrator independently verified: full bar green, all seams
present.
Cycle 2 (review-E4-domain-c2, 23m19s, .pi/plans/2026-11-28-sikwu-
epic4-review-domain-cycle2.md): VERDICT: APPROVED — both findings
resolved, no regressions, bar green. Two housekeeping notes (non-
blocking): a stale deferred comment; the single-slot last_kong_
replacement boundary (a second pending replacement tile would be
overwritten — inherent to the cycle-1 fix shape; proposed refinement
recorded in the review).
DOMAIN REVIEW CLOSED. Next: Principal Engineer review over the full
Epic 4 range f55651a..f34b495.

## PAUSED at user request (2026-11-28, after domain review closure)

State at pause:
- Epic 4 implementation COMPLETE (A1 A2 B1 B2 B3a B3b C): 255 + 1 tests,
  full bar green. Code range f55651a..f34b495 (the last commit is the
  domain-review cycle-1 fix: double-kong 4th-tile provenance +
  LastCatch ron pin).
- Domain review CLOSED: cycle 1 NOT APPROVED (BLOCKING double-kong
  provenance bug — the engine's own primary pin over-scored 508 points;
  under-scored the genuine deferred double kong) → fix pass f34b495 →
  cycle 2 APPROVED (both findings resolved, no regressions). Two
  non-blocking housekeeping notes recorded in the cycle-2 review.
- Principal Engineer review over the full Epic 4 range was LAUNCHED
  and INTERRUPTED at this pause (read-only; it had not committed
  anything — repo clean). Its scratch file (if any partial output
  exists) is .pi/plans/2026-11-28-sikwu-epic4-review-principal.md.

Resume plan:
1. Pre-flight: model store (pi --list-models), no external llama-server
   clients (journal slot check), clean repo.
2. Relaunch the Principal review (fresh — do not resume the
   interrupted session; check the scratch file for partial work first).
3. If blockers: scoped fix pass → cycle-2 principal re-review (max 2).
4. Epic 4 closure commit in the loop state.
5. The user-requested claims demo extension in examples/demo.rs
   (pung, chow, ron, boat rule, open kong, rob-kong scenarios +
   run instructions).

## EPIC 4 CLOSED (2026-11-28)

Principal Engineer review (review-E4-principal, 13m58s,
.pi/plans/2026-11-28-sikwu-epic4-review-principal.md): VERDICT:
APPROVED — zero blocking findings. Adjudicated: phase × command
matrix total with precise typed errors and no client-reachable
panic; signed conservation re-derived correct for every documented
duplication case including exhaustion terminals; information
hygiene clean by construction (incl. error payloads); determinism
clean (BTreeSet / membership-only HashSets, seat-order events);
money paths conform (exact i64, plain asserts); test architecture
sound. Seven nits (all with concrete fixes), closed in one polish
pass (commit 9233159):
- N1 stale "lands in part 3" doc cluster (~15 sites across
  engine/phase/event/state/command) reworded to present tense; the
  Added-kong row's stale FR-K5 declaration-turn wording corrected
  to the provenance wording; the `Command::Win` doc corrected
  (boat rule: rons only; the orphans-only concealed-rob exception
  to the minimum check).
- N2 `BelowMinimumFaan` is in the FR-E1 list (requirements.md), so
  the variant is KEPT; its doc and two references corrected to
  "reserved — no path constructs it today".
- N3 `resolve_open_kong` now delegates its tail-replacement block to
  the shared `kong_replacement_draw` (the FR-K5 provenance line
  existed in two places).
- N4 `RobKongConsistency` now also rejects `rob.eligible[konger]`.
- N5 `claim_ron` checks already-answered before the boat rule
  (sharper diagnosis: WrongPhase over BoatRuleBlocked).
- N6 architecture.md synced: the nonexistent `KongDraw` phase
  removed from the §5 diagram (a kong's replacement resolves within
  its step, FR-B4; the RobKongClaims resolved edge now notes this),
  the kong edge label corrected (concealed kongs open it too), and
  the §11 Observation sketch gains `dealer`, `winner_hand`,
  `winner_hands` and the `[Points; 4]` scores type.
- N7 the single-slot `last_kong_replacement` boundary is documented
  on the field (state.rs) and registered as follow-up task T4.4.1
  in tasks.md (per-kind provenance refinement + interleave fixture).
Full bar green after the polish: 255 + 1 tests (debug + release),
clippy 0 warnings, fmt clean, doc 0 warnings, demo runs.

Epic 4 scorecard: A1 f55651a (213) · A2 93853aa (219) · B1 830e733
(228) · B2 6889702 (237) · B3a b9a5f33 (244) · B3b e659131 (246) ·
C 6022d63 (251) · double-kong fix f34b495 (255) · polish 9233159
(255). Both reviewers APPROVED.

Next (user-requested): extend examples/demo.rs with runnable claims
scenarios — a pung claim, a chow, a ron win, the boat rule, an open
kong (optionally a rob-kong) — with run instructions in the footer.
Public API only; the full bar must stay green.

## Claims demo landed (2026-11-28) — user request satisfied

Commit 1d89ca9 (examples/demo.rs only, +468/−16; src/, docs/, tests/
untouched; subagent impl-e4-demo, 18m30s). The demo now runs eight
scripted scenarios through the live engine:
1-3 (pre-existing) tsumo win · false win · exhaustion draw
4 a PUNG claim — the river tile becomes the meld, the claimant
  draws nothing (Claim turn), turn passes correctly
5 a CHOW claim — FR-P4 narrated: only the seat after the discarder
  may chow; the other three see no claim at all
6 a RON — win resolves the phase immediately (D7), 13 faan (earthly
  13 + concealed hand), 8192 points, DiscarderAll transfer, terminal
  reveal to every seat
7 THE BOAT RULE — the showpiece, two acts: South passes on a winnable
  1d; later the same kind is discarded again; South's `Win` is
  REJECTED with BoatRuleBlocked and the claims phase is shown
  unchanged (the rejection is a no-op; South is not even an answering
  seat for the repeat discard)
8 an OPEN KONG — kong outranks pung in the claim offer; the face-up
  meld, the river tile gone, and the tail replacement (which drew an
  8-flower chain — the demo narrates every exposure) end the turn;
  East is then itself offered the kong on South's discard and passes.
Footer updated (claim/rob test commands + the demo line).

Orchestrator verification: full bar green (255 + 1 debug and release,
clippy 0, fmt clean, doc 0, demo runs).

NEXT: Epic 5 (Match layer, T5.1.1) is the remaining implementation
epic per tasks.md — a new-epic decision point for the user. T4.4.1
(per-kind kong-replacement provenance) is registered housekeeping.

## Epic 5 starting — split recorded, D9 recorded (2026-11-28)

User request: break Epic 5 into individually tackleable,
self-contained parts. Approved split (4 sequential passes, then the
established domain → principal review over the whole range):

- **A1 — Match core** (T5.1.1 part 1, FR-M1–M3): src/session.rs —
  `Match` struct (all specced fields, `[Points; 4]` scores —
  HandSetup uses Points, not raw i64), `new`, `next_setup(wall)`,
  `record` total over Outcome: Win (apply transfers; dealer stays on
  dealer win, rotates on non-dealer win), Draw (dealer per
  `dealer_stays_on_draw`), FalseWin (apply penalty transfers, dealer/
  wind unchanged, set `replay_pending`); FR-M3 wind bookkeeping
  (`hands_in_wind`: wind advances at the first hand after the wind's
  4th DISTINCT dealer; dealer stays extend the wind without
  resetting); `hands_played()`.
- **A2 — Match: termination + full game** (T5.1.1 part 2, FR-M4 +
  AC-8): `replay_pending` gate semantics + `game_over()` (one East =
  4 winds, ≥16 hands) + the 16-hand full-game fixture with the exact
  dealer/wind/score trace (incl. a false-win replay mid-game) + a
  Match→Engine::begin_hand smoke.
- **B1 — `Engine::legal_commands(seat)`** (T5.2.1 part 1, FR-C9):
  phase table (in-turn: all discards + concealed/added kongs +
  Tsumo iff E2 passes; Claim turn: discards only; claim/rob phases:
  stored eligibles + Pass iff unanswered; Terminal: empty). Small
  contained refactor: factor tsumo/kong eligibility into read-only
  helpers. Table-driven matrix tests.
- **B2 — `Engine::tenpai(seat)`** (T5.2.1 part 2, FR-C9): 13-tile
  hand → the 34-kind wait set respecting min_fan (shape AND
  minimum); 14 tiles → empty (documented). ≥5 exact wait fixtures
  incl. a min-fan exclusion and a Thirteen-Orphans wait.

Dependencies: A1 → A2; B1, B2 independent of A (may interleave;
plan: A1 → A2 → B1 → B2).

**Decision D9 (Q14 resolved — false-win replay scores):** the
FalseWin penalty transfers ARE applied at `record(FalseWin)`; the
replayed hand starts from the POST-penalty scores (no rollback, no
double application). The caller re-supplies the same wall (Match
does not store walls — determinism, FR-M4). Matches real HK table
play and the T5.1.1 task spec ("apply transfers (Win/FalseWin)").

After Epic 5: the natural demo add-on — a scripted multi-hand match
+ tenpai readout in examples/demo.rs (user pattern from the claims
demo). T4.4.1 remains registered housekeeping.

## A1 landed (2026-11-29)

Commit 30c68ff (session.rs new, 861 lines + lib.rs 3 lines; 274 + 1
tests). Match core: new/next_setup/record total over Outcome (Win
transfers + 連莊 dealer-stay incl. multi-winner, Draw per flag,
FalseWin per D9 — penalty applied, dealer/wind unchanged,
replay_pending set, replay setup structurally identical + flag
cleared); FR-M3 via private dealt_in_wind mask (hands_in_wind ==
popcount, debug-asserted): a seat marked on its first COMPLETED
hand, dealer stays re-enter already-marked (no grow, no reset), wind
advances at the first hand after the 4th distinct dealer's completed
hand (incl. the 4th-dealer-stays case — wind advances, that dealer
still deals the next hand), North→East wrap. hands_played() counts
every recorded outcome (false hand + replay = 2). 19 new tests incl.
the sharp wind-boundary cases and a 300-outcome no-panic sequence.
Orchestrator verification: full bar green (274 + 1 debug/release,
clippy 0, fmt, doc, demo). Next: A2.

## A2 landed (2026-11-29) — T5.1.1 COMPLETE

Commit b66b88d (session.rs only, +638/−3; 278 + 1 tests).
game_over() keyed on a private winds_completed counter
(incremented exactly at the wind-advance site, North→East wrap
included): one "one East" = four completed winds, never a hand
count (documented: ≥16 hands is a lower bound; the match keeps
working after the flip; configurable termination is the
caller's). AC-8 full-game fixture: a 23-row data table (entering
wind/dealer/scores, outcome with exact [Points; 4] transfers,
post-hand state per row) with three boundary-crossing stay chains,
a draw under dealer_stays_on_draw: true (companion fixture for
false), a false-win replay mid-game (penalty at record, replay
setup identical, wind advances once not twice), non-flat
zero-sum entry scores, the exact-flip assert (row 23 only), a
post-termination hand, and the independent zero-sum check.
Match→Engine smoke: next_setup output feeds begin_hand
successfully (no engine changes). The implementer's per-row asserts
caught a first-draft table error (non-dealer win passes the deal to
dealer.next(), not to the winner — FR-M2 rotation, confirmed
correct). Orchestrator verification: full bar green (278 + 1
debug/release, clippy 0, fmt, doc, demo). Next: B1.

## B1 landed (2026-11-29)

Commit 7662174 (engine.rs only, +1223/−51; 284 + 1 tests) +
28fa1ea (one doc-link fix — the implementer's legal_commands doc
referenced a nonexistent Observation::my_rob_claims; the observation
carries both phases' projections in my_claims). legal_commands is a
pure &self projection: InTurn → discards (one per copy, canonical
order) + concealed/added kongs by kind + Tsumo last iff the shared
validation passes; InTurn{Claim} → the 11 discards only; ClaimsOpen
→ the stored record in FR-P2 order (Win, Kong, Pung, Chow runs,
Pass) with boat-blocked/ineligible/answered seats empty by
construction (any() false — no special case); RobKongClaims → Win
iff stored eligible + Pass, konger empty; Terminal → empty. Refactor
shared: tsumo_validation (shape + min-faan pipeline, used by both
the tsumo handler and the query), concealed/added_kong_would_pass
predicates. 6 new table-driven tests incl. the pure-read state
check and the full rob-flow per-seat projections. Orchestrator
verification: full bar green (284 + 1 debug/release, clippy 0, fmt,
doc 0, demo). Next: B2.

## B2 landed (2026-11-29) — T5.2.1 COMPLETE, EPIC 5 IMPLEMENTATION COMPLETE

Commit 7008cfb (engine.rs only, +597/−8; 293 + 1 tests) +
1c56af5 (doc fix — tenpai's public doc linked the private
win_validation; demoted to plain code text; the subagent's "doc 0
warnings" claim missed it, the orchestrator's doc run caught it).
tenpai is a pure &self projection: the 13 − 3×melds precondition
(saturating_sub — a corrupt 5+ meld state lands on the empty path,
never a panic); 34 kinds in canonical order; the 4-copy guard
skips kinds with no fifth copy; each candidate runs the SHARED
win_validation core (extracted from tsumo_validation — the tsumo
command path, legal_commands, and tenpai now all run the identical
E2 pipeline); min-fan is part of the wait-set definition; the
hypothetical completion is a plain tsumo (WinFlags::default) with
the real state facts (flowers, melds, menzen break, seat/round
winds) read from the engine. 9 new tests on a crafted-wall deal
harness: exact two-sided wait, min-fan exclusion (2-fan waits
omitted under min_fan 3), Thirteen Orphans full 13-way wait, a
melded three-way wait (3d/6d/9d), the seven-pairs single wait,
the 14-tile precondition, the 4-copy guard pinned load-bearing
through the core, read-only + order.
Two brief-arithmetic corrections by the implementer (both
engine-verified): the classic seven-pairs tenpai is 6 pairs + 1
single → exactly ONE wait (the brief's "6 pairs + 3 singles" is
15 tiles — impossible); the melded sketch hand waits on THREE
kinds (3d/6d/9d), not two.
Epic 5 scorecard: A1 30c68ff (274) · A2 b66b88d (278) · B1
7662174 + 28fa1ea (284) · B2 7008cfb + 1c56af5 (293).
NEXT: domain review over 30c68ff..1c56af5.

## Epic 5 domain review — CLOSED, APPROVED (2026-11-29)

Review: .pi/plans/2026-11-29-sikwu-epic5-review-domain.md, range
30c68ff..1c56af5. VERDICT: APPROVED, zero BLOCKING. The reviewer
re-derived all 23 AC-8 rows by hand (bookkeeping exact, zero-sum,
final [132, −96, 42, −78]), adjudicated every boundary case of the
distinct-dealer wind advance, confirmed the D9 false-win replay is
faithful HK practice (penalty moved; only the hand is re-dealt),
confirmed the min-fan-gated wait set is the right HK reading (a
shape-complete wait that cannot legally win is a 詐糊, not a wait),
verified the orphans/seven-pairs fixtures against orphans theory,
and confirmed the B1/B2 refactors are behavior-preserving against
the diffs. Four nitpicks:
- F1: legal_commands preamble overclaims its "iff not rejected"
  contract — the Tsumo case it names in the parenthetical is
  excluded (offered only when the hand wins at min_fan). Fix the
  doc; reconcile FR-C9's loose wording.
- F2: requirements.md FR-M4 still says "same scores as before the
  offending hand started" (pre-penalty) — contradicts approved D9
  (post-penalty). Fix the FR-M4 wording.
- F3: FR-M2's "deal passes to dealer.next(), NOT to the winner" is
  unpinned — every existing non-dealer row happens to have winner
  == dealer.next(). Add a winner-farther-than-next pin + the
  multi-winner dealer-stay row.
- F4: the rob-eligible [Win, Pass] projection of legal_commands is
  not directly asserted. Add the assertion.
Polish pass next, then principal review over the full Epic 5 range.

## Epic 5 principal review — CLOSED, APPROVED (2026-11-29)

Review: .pi/plans/2026-11-29-sikwu-epic5-review-principal.md, range
30c68ff..059c635. VERDICT: APPROVED, zero BLOCKING. Adjudicated:
Match state-machine integrity (mask + count pairing airtight on all
paths, replay_pending set/cleared exactly once, winds_completed
monotone), the B1/B2 refactor behavior-preservation against the
diffs, read-only purity incl. the tenpai corrupt-5+-melds path
(panic-free end to end), determinism (no hash iteration in any new
path), the error-handling boundary (Match is fail-fast by design —
the one missing guard was the input contract, N1), the API/doc
surface, test architecture (AC-8 table non-tautological, the deal
harness keeps Wall::new honest), and performance (tenpai 34× the
bounded E2 pipeline, «1 ms). Scope discipline verified: session.rs,
engine.rs, lib.rs (+3), requirements.md, loop-state docs only — no
new dependencies.

Five nits, all closed in one polish pass:
- N1: record now assert-guards the zero-sum input contract (plain
  assert — the crate's FR-E2 standard for corruption-prone
  invariants, per the kind_index/false_win_penalty precedent, not
  the reviewer's debug_assert suggestion which would not fire in
  release) + a #[should_panic] trip test.
- N2: winds_completed u8 → u16 (65,535 winds before any wrap
  concern; the counter can no longer flip game_over back to false
  in a long session).
- N3: the garbled assert_invariants doc sentence rewritten.
- N4: win_validation → tsumo_win_validation (the core hard-codes
  WinSource::Tsumo; the name now says so, with a doc note that
  ron-shaped scoring must not route through it; the optional
  source-parameter unification is NOT done — left to a future
  task if/when the ron side needs it).
- N5: the four-meld tenpai edge pinned — a seat with four kong
  melds + one concealed tile waits exactly on the pair completion
  (FourKongs, 13 faan); the 2-tile control case (outside the
  domain) returns empty.
Bar after polish: 297 + 1 debug/release, clippy 0, fmt, doc 0,
demo. EPIC 5 CLOSED.

## Epic 5 demo landed (2026-11-29) — EPIC 5 COMPLETE

Commit 74403f6 (examples/demo.rs only; public API only, no
dependencies). Two new scenarios:
- Scenario 9 — a six-hand match through Match (FR-M1..M4):
  dealer_stays_on_draw: false so the deal walks on draws. Hand 1:
  the tsumo wall, East (dealer) wins at 5 faan → the dealer stays
  (連莊), scores move. Hand 2: the false-win wall, South's
  2-fan tsumo is accepted and adjudicated a FalseWin — the penalty
  (8192 × 3) is applied at record, dealer/wind do NOT move; the
  replay re-issues the same wall, dealer, and wind from the
  post-penalty scores (D9, printed) and is drawn, passing the deal
  to South. Hands 3–6: draws walking South → West → North → East;
  on the 4th distinct dealer's completed hand the wind advances to
  South (printed). Ends with the final scores, hands_played() = 7
  (false hand + replay each count), game_over() = false (one
  "one East" = four winds).
- Scenario 10 — the read-only queries (FR-C9) on the false-win
  wall: South's 13-tile deal (shape-wise a 4s wait) → tenpai(South)
  = ∅ — the min-fan gate excludes the 2-fan completion (no
  no-flowers fan: South exposed the Bamboo flower); legal_commands
  projections at three moments (East's Deal turn: 17 commands — 14
  discards + 3 concealed kongs, the deal holds three four-of-a-kinds;
  South not in turn: 0; South after drawing: 14 discards, NO Tsumo
  — the one outcome-level exception), then the tsumo command is
  still accepted and adjudicated a FalseWin (the query is a
  projection for UI enablement, not a gate — the F1 contract in
  action).
Module doc updated (Epic 5, the two new sections); footer test
count 255 → 297. Bar: 297 + 1 debug/release, clippy 0, fmt, doc 0.
EPIC 5 COMPLETE — implementation, domain review (approved),
principal review (approved, nits closed), demo.

## Epic 6 starting (2026-11-29) — split into A1/A2/B1/B2/B3/C1/C2/D

User-approved split of Epic 6 (protocol & hardening) into small
self-contained chunks, same pattern as Epics 4/5:

- A1 — Serde public surface (T6.1.1 part 1): `serde` feature (default
  on) + serde_json (dev-dep, tests only — the crate itself never
  serializes); derives/custom impls on the public wire types; stable
  names documented; round-trip tests; byte-stability snapshot.
- A2 — Fixture harness (T6.1.1 part 2): `tests/fixture_harness.rs`
  loads `testdata/scoring/<name>/*.json` via serde_json and runs the
  E2 pipeline; all 7 existing scoring fixtures must pass through it;
  graceful skip for `testdata/game/` (lands in B1).
- B1 — Game fixtures 1 (T6.1.2 part 1): no-claim exhaustion (AC-1),
  3-fan tsumo worked example (AC-2), DiscarderHalf ron (exact quarter
  split), false-win + replay two-hand (AC-7). Walls + command streams
  converted from existing demo/test scenarios.
- B2 — Game fixtures 2 (T6.1.2 part 2): 一炮多響, 截糊, robbed
  added-kong, great dragons (cap 13 + cap 10 variants), full-flush
  twelve-tile liability, second-flower-pass deal.
- B3 — Full 16-hand match fixture (T6.1.2 part 3): multi-hand
  `hands: []` format driven through `Match` — dealer stays/rotates,
  wind advance, exact final scores.
- C1 — Determinism + sim (T6.2.1 part 1): three golden fixtures
  re-run in fresh engines, serialized event streams compared
  byte-for-byte; `examples/sim.rs` — 1000 seeded random games
  (legal-command AI), invariant checks, zero panics.
- C2 — Fuzz (T6.2.1 part 2): `tests/fuzz_seeded.rs` (10k iterations,
  no nightly: random wall, 80% legal / 20% garbage commands, assert
  no panic, `Err` ⇒ state unchanged, invariants held) + cargo-fuzz
  target (dev-only, run ≥1 min, record it).
- D — Final sweep (T6.2.2): crate-level mini-game doctest, README
  quickstart, FR-E2 invariant audit (trip test per convention
  invariant), final lint pinning.

Order: A1 → A2 → B1 → B2 → B3 → C1 → C2 → D, then domain review
(fixture correctness vs the rules) → principal review (engineering),
max 2 cycles each. T4.4.1 (kong provenance) stays registered
housekeeping, not part of Epic 6.

Ops notes (this restart cycle): machine reboot re-poisoned the
models store (reseeded; /tmp script rewritten with two fixes —
`await store.read`, publish `persist` guard); Open WebUI auto-started
(SYSTEM service `open-webui.service`, not a user service) and held
~110k KV in slot 3 → user stopped + disabled it; llama-server
restarted to clear stale KV (n_ctx_slot = 196352).

## A1 landed (2026-11-29) — serde public surface (770f6c6 + 6225677)

Subagent impl-e6-a1, 47m 47s, no overflow. Implementation commit +
completion report written by the implementer under T6.1.1 in
docs/tasks.md (a deviation from "no docs" — kept: it is the right
place, it is A2's format reference, and the orchestrator fixed the
one date typo 2026-11-25 → 2026-11-29).

Orchestrator-verified (independent):
- Cargo.toml: `serde` optional behind `feature = "serde"` (default on);
  `serde_json` dev-dependency only — the library never serializes.
- 32 public wire types derived (the 30 task-listed + PhasePublic +
  FanName). Stable-names docs in the command.rs / event.rs /
  observation.rs module docs + per type.
- Custom impls checked at the seams: TileKind → pinned name string
  (Display/FromStr); TileId → canonical u16, non-canonical rejected
  (lossless-round-trip rationale documented — two rivers may both
  hold 1d copies); Points → f64 via to_json, ×4 must be a whole
  quarter in i64 range (edge handling exact: 2^63 rejected, i64::MIN
  accepted); Chow → exactly three names, re-validated through
  Chow::try_new; liability → bare array of pattern names (verified
  against all 7 committed scoring fixtures).
- tests/serde_roundtrip.rs: 22 tests — all-variant round-trips,
  quarter-step exactness, wire-names-match-fixture-format pin,
  committed-fixture-ruleset-parses-to-default pin, live-engine
  Observation round-trip, byte-stability snapshots
  (testdata/serde/{observation,event}.json — the demo's canonical
  tsumo, terminal, observed by non-winner North), and the privacy pin:
  a concealed kong's tile name appears in NO serialized observation
  of a non-konger seat (FR-K4 opacity on the wire).
- Bar independently green: 297 + 1 + 22 debug AND release, clippy
  0 warnings, fmt, forced doc 0 warnings, demo runs;
  --no-default-features build + clippy clean (bonus claim confirmed).

A2 next: the fixture harness (tests/fixture_harness.rs) — loads
testdata/scoring/<name>/{input,expected}.json via serde_json, runs
the E2 pipeline, all 7 fixtures must pass, graceful skip for
testdata/game/ (the game driver lands in B1).

## A2 landed (2026-11-30) — fixture harness (098ff5f) + B1 split into B1a/B1b

Subagent impl-e6-a2, 10m 35s, no overflow. Single file:
tests/fixture_harness.rs (+461). Orchestrator-verified:
- Loads every testdata/scoring/<name>/{input,expected}.json through
  serde_json and re-derives the full pipeline from the JSON (the
  Rust mirror tests/scoring_fixtures.rs stays — the harness proves
  the committed JSON is in sync with it). All 7 fixtures pass.
- Generic `WinSourceJson` ("tsumo" | {"ron": {dealer_in,
  via_rob_kong}}) and partial `WinFlags` object (missing = false,
  unknown name = schema error) — the shapes B2's ron fixtures will
  use are documented in the file header and pinned now.
- Whole file gated `#![cfg(feature = "serde")]` (its local derives
  need the optional crate; default-on so the bar runs it).
- game_fixtures() tripwire: prints a note while testdata/game/ is
  absent, PANICS if the directory exists before the driver lands —
  B1 implements the driver in that function.
- Bar independently green: 297 + 1 + 2 + 22 debug/release, clippy 0,
  fmt, demo.

B1 split (parent at ~140k of the 196k pool — tight margin):
- B1a — the game-side driver (meta/wall/commands/expected, single-
  and multi-hand, Match-driven, serialized-event comparison) + the
  two simplest fixtures: the 3-fan tsumo worked example (demo
  scenario 1 wall, AC-2) and the no-claim exhaustion draw (demo
  scenario 3 wall, AC-1).
- B1b — the DiscarderHalf ron fixture (demo scenario 6 wall +
  meta ruleset override) and the false-win + replay two-hand
  fixture (demo scenario 2 wall, AC-7, the first hands[] fixture,
  D9 score progression).

## PAUSED (2026-11-30) — session at the KV pool limit; resume in a fresh orchestrator session

Parent session at ~175k of the 196,352-token pool (~21k margin; a
turn's delta is ~15k, so this session has ~1 turn of budget left).
All loop state is in this file + git; a fresh `pi` session in the
sikwu folder resumes cleanly. Next action: launch **B1a** with the
brief below (pre-flight: pi --list-models, no external clients,
fresh llama-server if needed).

### B1a brief (self-contained)

File: tests/fixture_harness.rs — replace the `game_fixtures()`
tripwire (line ~452: panics if testdata/game/ exists) with the
game-side driver. The scoring section stays untouched.

Driver:
1. meta.json → {ruleset (serde into Ruleset, then validate()),
   round_wind, dealer}. 2. wall.json → [144 tile NAMES]; map to
   [TileId; 144] by assigning each kind's canonical copies in
   first-appearance order (document the rule in the harness header).
   3. Single-hand: commands.json → [Command] (serde). Multi-hand:
   expected.json {hands: [{commands, events, terminal}, ...]} —
   per-hand commands embedded (first multi-hand fixture is B1c).
   4. Drive through Match (uniform single/multi): flat scores at
   start, Match::new(rules, dealer, round_wind, [0;4]),
   next_setup(wall), Engine::begin_hand, submit each command,
   collect events, record the terminal Outcome. 5. expected.json
   single-hand: {events: [...], terminal: {...}, final_scores:
   [f64×4]} — events in the A1 stable serde format (reference:
   testdata/serde/event.json), compared as deserialized values,
   seq-ordered; on mismatch print the first diverging index,
   expected vs actual. Multi-hand: {hands: [...], final_scores}.
   6. Blueprint: the demo's play_out / scenario_match logic
   (examples/demo.rs) already does wall→engine→events→terminal;
   adapt it, don't redesign.

Fixture 1: testdata/game/three-fan-tsumo/ — demo scenario 1 wall
(meta: round_wind South, dealer East, default ruleset), commands =
the 4 discards + tsumo that the demo drives, expected = the
engine's actual stream, terminal Win (East, 4 faan:
seat_wind+red_dragon+self_pick+concealed_hand, 16.0 points,
transfers [24,-8,-8,-8] — sanity: zero-sum, matches the
testdata/serde/observation.json snapshot values).

Workflow: generate → review → pin. A throwaway generator (put it in
/tmp or .pi/, NOT committed) drives the engine and dumps the JSON;
review the output for rule-correctness (fan list, transfers
zero-sum, seq ordering) before committing. No src/ or docs/ changes.
Commit: `test: game-fixture driver + the 3-fan tsumo worked example (Epic 6, T6.1.2 part 1a)`.

### B1b / B1c (after B1a)

B1b: no-claim exhaustion (AC-1) — demo scenario 3 wall, generated
78-discard + pass command stream, Terminal(Draw) after all live
tiles consumed; meta default. Commit: `test: the no-claim exhaustion game fixture (AC-1) (Epic 6, T6.1.2 part 1b)`.
B1c: DiscarderHalf ron (demo scenario 6 wall, meta ruleset
override ron_payer: discarder_half, exact quarter transfers) +
false-win replay two-hand (AC-7, first hands[] fixture: hand 1 =
demo scenario 2 wall → FalseWin penalty; hand 2 = same wall,
South discards instead → play_out to draw; D9: penalty applied at
record, replay from post-penalty scores, dealer/wind unchanged by
the false hand, replay counts as a completed hand). Commit:
`test: DiscarderHalf ron + false-win replay fixtures (Epic 6, T6.1.2 part 1c)`.

### After B1c: B2 (6 claim/kong fixtures), B3 (16-hand match),
C1 (determinism + sim), C2 (fuzz), D (docs sweep), then domain +
principal review over the Epic 6 range (max 2 cycles each).

## B1 COMPLETE (2026-11-30) — game-fixture driver + 4 fixtures landed

- **B1a** `d2b5745` — game-fixture driver in `tests/fixture_harness.rs`
  (replaces the tripwire) + `testdata/game/three-fan-tsumo/`.
  Driver: `meta.json` (ruleset / round wind / dealer, short names),
  `wall.json` (144 tile names; multi-hand = array of 144-name walls),
  single-hand `commands.json`, `expected.json` single
  `{events, terminal, final_scores}` or multi
  `{hands: [{commands, events, terminal}], final_scores}`. Expected
  events compared as deserialized values in seq order (first
  divergence printed); wall IDs assigned canonically in
  first-appearance order (documented in the harness header); driving
  goes through `Match` (flat scores at start, `record` per terminal,
  D9). Fixture 1 = demo scenario 1: 4 faan (seat_wind, red_dragon,
  self_pick, concealed_hand), 16 points, transfers [24, −8, −8, −8].
- **B1b** `ba0784b` — `testdata/game/no-claim-exhaustion/` (AC-1):
  plain labeled wall (all 8 flowers in the dead zone), East round
  wind. 78 discards, 32 real claim passes, 157 events (seq 1→79),
  terminal Draw, flat final scores.
- **B1c** `9c95d0f` — `testdata/game/discarder-half-ron/` (demo
  scenario-6 wall, `ron_payer: discarder_half`): South's ron on
  East's FIRST discard is an **earthly** (13-fan limit, the demo's
  own readout: "earthly 13, concealed_hand 1" — 8192 points),
  transfers [−4096, +8192, −2048, −2048]. `testdata/game/false-win-
  replay/` = the first MULTI-HAND fixture (AC-7, D9): hand 1 = demo
  scenario 2 false win (penalty [8192, −24576, 8192, 8192] =
  PayCapToAll at cap 13), hand 2 = same wall replayed and drawn;
  final scores pin the post-penalty start.
- Fixture workflow (reusable for B2/B3): throwaway generator in
  `examples/` (deleted before commit) drives the engine, asserts the
  rule-level expectations (terminal shape, fan list, transfers,
  zero-sum) before dumping the JSON; then the full bar.
- Bar green after each part (297 + 1 + 2 + 22 debug and release,
  clippy 0, fmt, doc 0, demo). Tree clean at `9c95d0f`.

Next: **B2** — the six claim/kong fixtures (一炮多響, 截糊, robbed
added-kong, great-dragons cap variants, full-flush twelve-tile
liability, second-flower-pass deal).

## 2026-12-01 — B2 landed (4bd4341): six claim/kong/flower game fixtures

**T6.1.2 part 2 complete.** Six new game fixtures in `testdata/game/`,
each re-derived through the engine at test time by the harness
(committed JSON is the data of record). Generator was a throwaway
`examples/gen_b2.rs`, deleted before commit; one throwaway
`examples/debug_boat.rs` also deleted.

### Fixtures

| Fixture | Pin | Terminal |
|---|---|---|
| `multi-winner-ron` | 一炮多響: South + West both ron East's 1d (each 13 faan: Earthly 13 + ConcealedHand 1) | Win, transfers `[−65536, 32768, 32768, 0]` (quarter units, zero-sum) |
| `boat-rule` | 截糊: South passes the first 1d; West discards the second 1d; South's repeat `Win` **pinned to `boat_rule_blocked`** (no events, no state change); hand plays out | Draw, 122 commands, 157 events |
| `robbed-added-kong` | 抢杠: West robs South's added 5d kong; kong never forms; West wins alone (5 faan: PrevailingWind, RedDragon, NoFlowers, ConcealedHand, RobTheKong); konger pays | Win, transfers `[0, −128, 128, 0]` |
| `great-dragons-liability` | 大三元 tsumo (10-fan limit: GreatDragons 8 + NoFlowers + SelfPick); third-dragon discarder North pays the whole tsumo split (FR-N2) | Win, transfers `[6144, 0, 0, −6144]` |
| `twelve-tile-liability` | full-flush tsumo (9 faan: FullFlush 7 + NoFlowers + SelfPick) from four EXPOSED melds — all three chows claimed from North's discards (FR-P4: chow claimant is the next seat); fourth-meld discarder (North, the pung's 3d) pays the whole tsumo split (FR-N2) | Win, transfers `[3072, 0, 0, −3072]` |
| `second-flower-pass` | the deal's second round-robin flower pass: East `[Spring, Winter]`, West `[Autumn, Plum]` — pass 1 before pass 2 per seat (events emitted per seat in seat order) | Draw, 134 commands, 161 events |

### Driver extension

`tests/fixture_harness.rs` now supports an optional `expected_error`
field on `commands.json` entries (a `CommandEntry` = flattened
`Command` + `expected_error: Option<String>`). The pin names the
snake_case `CommandError` variant the engine MUST reject with; the
driver asserts the exact variant, and the rejection emits no events
and changes no state. `error_name()` has a wildcard panic arm
(`CommandError` is `#[non_exhaustive]`).

### Generation notes (for the record)

- The boat-rule wall is the engine's own `RON_FIXTURE` swaps +
  `(3, 9)`; an early draft used a placeholder swap list and failed
  `invalid_tile` (East held no 1d) — caught by a throwaway debug
  example before any fixture was committed.
- The twelve-tile wall is an explicit 144-position plan: East's deal
  is the final-shape tiles + four character duds; North's deal
  carries the four dot feed tiles it discards onto East's claims.
  Every non-claim discard was hand-audited: no seat can pung/kong/
  chow/ron it. East's final claim turn discards a 1d (breaking the
  pair) and re-forms it with the 1d tsumo draw.
- Flower deal events are emitted per seat in seat order (each seat's
  flowers in exposure order), not in global exposure order — the
  second-flower-pass assertion pins that documented form.

### Bar (independently re-run by the orchestrator)

- `cargo build` — clean
- `cargo test` / `cargo test --release`: 322 passed, 0 failed (debug
  and release) — the count is unchanged from B1: the new fixtures
  are data, covered by the existing `game_fixtures` test
- `cargo clippy --all-targets`: 0 warnings
- `cargo fmt --check`: clean
- `cargo doc --no-deps`: 0 warnings
- `cargo run --example demo`: runs

### Next

B3 — full 16-hand match fixture (T6.1.2 part 3): multi-hand
`hands: []` format driven through `Match`, covering dealer
rotation, wind advance, false-win replay, and termination.

## 2026-12-01 — B3 landed (b0aec20): the full-game match fixture

**T6.1.2 part 3 complete** — the last T6.1.2 fixture. New fixture
`testdata/game/full-game-match/`: a complete one-East match (4 winds,
`game_over()` at the end) driven through `Match` via the multi-hand
harness format. Pins FR-M1/M2/M3 across real engine-driven hands.

### The double-wind stop-and-report (resolved: re-pin approved)

The brief's fixed design predicted hand 1 = 4 faan (`seat_wind`,
`red_dragon`, `self_pick`, `concealed_hand`), transfers
`[24,-8,-8,-8]`, final `[124,-58,17,-83]` — it assumed "none of the 4
fans depend on round wind." That was true for those 4, but it missed
that `prevailing_wind` is a NEW round-wind-dependent fan the match
context activates: the single-hand fixture's meta is `round_wind "S"`,
but match hand 1 is East round **and** East dealer, so East's
concealed East pung is BOTH seat and prevailing wind. The documented
double-wind rule (T2.2.2, assumption A8 — fans.rs: "a wind that is
also the prevailing wind scores this and `PrevailingWind`, two
1-fan entries") adds a 5th fan. The subagent STOPPED per the brief's
clause and reported the empirical deviation (not inferred).

Orchestrator verified the rule in `src/scoring/fans.rs` (recorded
decision, `FanName::SeatWind` doc) and the math (5 faan = 32 pts,
tsumo split `[48,-16,-16,-16]`, zero-sum), then APPROVED the re-pin
(option a): hand 1 terminal = 5-fan win, items
`[seat_wind, prevailing_wind, red_dragon, self_pick,
concealed_hand]`, points 32, transfers `[48,-16,-16,-16]`;
`final_scores [148,-66,9,-91]`. The fixture now also pins the
double-wind rule (A8) in match context — a stronger pin than
designed.

### Fixture content (17 hands)

- `meta.json`: three-fan-tsumo's ruleset with exactly one change,
  `dealer_stays_on_draw: false` (draws rotate the dealer; the dealer
  still stays when it wins). `initial_scores [100,-50,25,-75]`.
- Hand 1: three-fan-tsumo wall + its 6-command stream → East tsumo,
  dealer STAYS (連莊), 5 faan.
- Hands 2..17: plain `TileId::all()` wall + play_out (discard first
  kind, pass all claims) → exhaustion Draw each (110 cmds / 157
  events).
- Dealer/wind table (per-hand pins, all asserted):
  East wind (5): H1 E/E win(stay) → H2 E/E draw → H3 S/E → H4 W/E →
  H5 N/E [4th distinct dealer → advance]; South (4): H6..H9 E/S/W/N;
  West (4): H10..H13; North (4): H14..H17 [advance; winds_completed=4
  → game_over].
- `final_scores [148,-66,9,-91]`, `game_over true`. Independently
  checked: seq monotone in all 17 hands, transfers zero-sum,
  final = initial + transfers.

### Harness extension (tests/fixture_harness.rs, default-preserving)

Three OPTIONAL fields (existing 10 game + 7 scoring fixtures stay
byte-identical and passing): `GameMeta.initial_scores
Option<[Points;4]>` (flat zeros when absent); `GameHand.dealer/wind
Option<String>` (asserted against `next_setup`'s result);
`GameExpected.game_over Option<bool>` (asserted after the last hand).
Module docs updated.

### Bar (independently re-run by the orchestrator)

`cargo build`; `cargo test` / `--release`: 322 passed, 0 failed;
`clippy --all-targets`: 0 warnings; `fmt --check`: clean; `doc
--no-deps`: 0 warnings; `run --example demo`: runs; `game_fixtures`
green. Throwaway generator deleted; docs/ untouched.

### Note: the subagent's first run died on a machine restart

The initial B3 launch was killed by a machine restart (exit 1, no
session file — the "poisoned store" lookalike; distinguish by
`uptime` + the post-boot llama-server load line in the journal). The
repo was clean (nothing committed), so the orchestrator reseeded the
models store, confirmed a fresh 204,288-token pool with no external
clients, and relaunched the same brief. The relaunched run completed.

### Next

C1 — Determinism + sim (T6.2.1 part 1): re-run 3 golden fixtures in
fresh engines and compare serialized event streams byte-for-byte, plus
`examples/sim.rs` (1000 seeded random games, invariant checks —
manual/NFR-5, not CI). C2 is fuzz (T6.2.1 part 2); D is the final
docs/sweep (T6.2.2); then domain + principal review over Epic 6.

## 2026-12-02 — C1 landed (bdeb893): determinism pins + seeded sim

**T6.2.1 part 1 complete.** Two new files (710 insertions), no
src/docs/justfile changes, no new dependencies.

### tests/determinism.rs (NFR-1 / AC-9)

A compact driver for the harness's game-fixture format (fresh
`Match` + fresh `Engine` per run; asserts no `expected_error` entry —
none of the three fixtures has one). One `#[test]` re-runs
three-fan-tsumo, no-claim-exhaustion, and full-game-match twice each
and asserts the `serde_json::to_vec` event streams are
**byte-identical**, plus per-hand terminal and final-score agreement:

```
three-fan-tsumo:       1 hand(s),   11 events,     746 bytes — byte-identical; terminals [win]
no-claim-exhaustion:   1 hand(s),  157 events,    7710 bytes — byte-identical; terminals [draw]
full-game-match:      17 hand(s), 2523 events, 124122 bytes — byte-identical; terminals [win, draw×16]
```

(full-game-match final scores match its committed expected.json.)

### examples/sim.rs (manual NFR-5, not in the CI bar)

1000 seeded random games: inline SplitMix64 (seed = optional CLI u64,
default 0xC0FFEE), Fisher–Yates walls, random dealer/wind, random
ruleset booleans + ron_payer (stake/cap/spicy/penalty at defaults;
`validate()` asserted), legal-command-random AI. Every apply must be
Ok (F1 contract — an Err panics "F1 violation"); per-step
terminal-phase check; zero-sum transfer checks at Win (and FalseWin)
terminals; FR-E2 invariants fire automatically in debug builds.
Default seed: 1000/1000 draws, 178,108 events, 98,150 commands,
checksum 0x2b7bc — **byte-identical stdout across repeated runs**;
seed 1 → 1 win, seed 2 → 3 wins (the Win path is exercised). Release:
0.1s for 1000 games (debug ~1.1s).

### Bar (independently re-run)

323 tests debug AND release (was 322 + the new determinism test);
clippy 0; doc 0; fmt clean; demo runs; determinism test green; sim
same-seed re-run diff clean.

### Next

C2 — fuzz (T6.2.1 part 2): `fuzz/fuzz_targets/fuzz_commands.rs`
(cargo-fuzz, dev-only) + the seeded twin `tests/fuzz_seeded.rs`
(10k iterations, no nightly): random wall, ≤500 steps, per step a
random seat + command — 80% from `legal_commands`, 20% random
garbage — assert no panic, `Err` ⇒ state unchanged (snapshot),
`Ok` ⇒ debug invariants held.

## 2026-12-02 — C2 landed (166dff7): command-stream fuzzing

**T6.2.1 part 2 complete.** 8 files (+1057), no src/docs/justfile
changes. `rand = "0.9"` added to [dev-dependencies] (NFR-6 explicitly
allows `rand` and `cargo-fuzz` as dev-only).

### fuzz/ — the cargo-fuzz target (canonical layout, hand-written)

`sikwu-fuzz` 0.0.0 crate (the root is not a workspace — fuzz/ is
never touched by root cargo commands): `libfuzzer-sys = "0.4"` +
`sikwu = { path = ".." }`, `[[bin]]` + `[package.metadata]
cargo-fuzz = true` per current cargo-fuzz templates, `fuzz/Cargo.lock`
tracked, `.gitignore /target`. The target maps input bytes → u64 seed
(first 8 LE, zero-padded) → one full game with the same step loop as
the twin (documented in both files: the fuzz crate can't share test
code), driven by an inline SplitMix64 (no `rand` dep in the fuzz
crate). Assertions: no panic; Err ⇒ 4-seat `[Observation;4]` snapshot
unchanged; legal-step Err ⇒ F1 panic; Win/FalseWin transfers zero-sum.
**`cargo check` on stable (rustc 1.99): PASS, 0 warnings.** The
subagent also executed the exact target logic on 9 seeds (incl. 0,
u64::MAX) through a scratch harness — no panics (scratch deleted).

### tests/fuzz_seeded.rs — the stable CI-bar twin

10,000 deterministic games (campaign seed 0xE6C2_2026_1202_0002,
per-game `StdRng::seed_from_u64` from a documented derivation):
random wall/ruleset (the sim's randomization)/dealer/wind, ≤500
steps, 80% `legal_commands` / 20% garbage (random variant + random
kinds/seat). Summary — **byte-identical across runs and across
debug/release** (verified by the orchestrator; only the harness
timing line differs):

```
games = 10000
total steps = 892845 (legal = 714251, garbage = 178594, of which accepted = 7485)
rejections: wrong_phase = 108179, not_your_turn = 41421, invalid_tile = 7569,
            claim_unavailable = 13940, below_minimum_faan = 0, boat_rule_blocked = 0,
            hand_not_complete = 0, other = 0
terminals: win = 8, false_win = 4962, draw = 5030, truncated = 0
no panics; 171109 state-unchanged checks passed
```

11.8s debug / 1.2s release. The garbage Tsumo commands hit the
FalseWin penalty path in 4,962 games (zero-sum check fired 4,970
times across Win + FalseWin) — coverage the C1 sim (legal-only)
never reached. `below_minimum_faan = 0` is expected: the variant is
reserved (Epic 4 N2 — no path constructs it; below-minimum rons are
`ClaimUnavailable`, below-minimum tsumos are FalseWin).

### Pending acceptance (honest — not faked)

This environment has no nightly toolchain and no cargo-fuzz (Arch
distro rust, no rustup), so the T6.2.1 item "the cargo-fuzz target
builds and runs ≥1 minute without findings — record the run" is
PENDING. Commands when a nightly is available (also in
fuzz/README.md):

```
rustup toolchain install nightly
cargo +nightly install cargo-fuzz
cd fuzz
cargo +nightly fuzz build
cargo +nightly fuzz run fuzz_commands -max_total_time=60
```

The seeded twin is the executable AC-9 gate for now.

### Bar (independently re-run)

324 tests debug AND release (was 323 + fuzz_seeded); clippy 0; doc 0;
fmt clean; demo runs; fuzz/ `cargo check` clean.

### Next

D — final docs/sweep (T6.2.2), then domain + principal review over
Epic 6.

## 2026-12-02 — D landed (4ad465b): final docs/sweep — EPIC 6 IMPLEMENTATION COMPLETE

**T6.2.2 complete.** 5 files (+241/−20): README.md, docs/project_context.md,
docs/requirements.md, src/lib.rs (crate doc + doctest), src/state.rs
(2 new trip tests + module-doc list entry). No behavior changes.

### Invariant audit (FR-E2) — two gaps found, closed

The Conventions invariants all mapped to pre-existing trip tests
(conservation, hand size, wall pointers, phase/draw, draw/turn, claims,
rob-kong). The audit found TWO flag invariants with no trip test;
added (trip + healthy-direction each):
- `last_discard_flag_trips_with_a_live_wall` (FR-K6; healthy direction
  is the real AC-1 exhaustion state, 77 draws consumed)
- `first_dealer_discard_flag_trips_with_an_empty_dealer_river`
  (FR-V4; healthy direction is the actual post-discard state)

### Pedantic decision (recorded in project_context.md, FINAL)

`cargo clippy --all-targets -- -W clippy::pedantic` → **373 warnings**
(matching the orchestrator's pre-measurement). Decision: **not
applied** — not zero-cost (116 missing-backticks, 46
assert-is_empty, 37 must_use, doc Errors/Panics sections, infallible
casts; some touch the frozen review-approved public API). Lint bar
stays pinned: warn(missing_docs, all, perf, style, correctness) +
deny(unsafe_code), marked FINAL (T6.2.2).

### Crate-doc mini-game doctest

`src/lib.rs` now walks the committed `testdata/game/three-fan-tsumo/`
fixture end-to-end through the public API (serde_json reads the JSON,
first-appearance copy-assignment builds the wall, begin_hand + the
command stream, asserts the East 4-fan tsumo and [24, -8, -8, -8]
transfers). 66-line code block. `cargo test --doc` green.

### Traceability + README

§8 gained the missing NFR-5 (E6/T6.2.1 sim), NFR-7 (E3 observe +
E4 claim/kong observations + E6/T6.1.1 wire privacy pin), NFR-8
(final form E6/T6.2.2) rows; NFR-6 row updated to reflect the final
pin. README rewritten (34 lines): overview, quickstart, pointers to
docs/sim/fuzz/fixtures.

### Bar (independently re-run)

327 tests debug AND release (299 unit + 27 integration + 1 doctest);
doctest green; clippy 0; forced doc 0; fmt clean; demo runs.

Orchestrator follow-up: refreshed the demo "Explore on your own"
footer (stale 297/23 counts → 299/27/1 + pointers to tenpai,
fixture_harness, determinism, sim) — the subagent correctly left it
alone under its no-src-changes constraint.

### Next

Epic 6 review: domain expert over the full range, then principal.
Max 2 cycles each.

## 2026-12-02 — Epic 6 domain review: APPROVED (3 nitpicks, closed)

Subagent `review-e6-domain` (first launch) overflowed at 10m41s —
root cause: it read whole fixture JSONs inline (no reading discipline),
not a capacity problem (parent ~104k of the 195,584 pool). No partial
verdict file left. Machine had restarted in the interim (model store
re-poisoned; reseeded via /tmp/reseed-llama-store.mjs against the 1.7.0
dist).

Relaunched as `review-e6-domain-r2` with a strict surgical brief
(jq-only fixture extraction, no full diff, ~50k-token budget).
Completed in 25m17s. Verdict file:
.pi/plans/2026-12-02-sikwu-epic6-review-domain.md

**VERDICT: APPROVED** — no BLOCKING findings.

Adjudicated clean:
- All 11 game fixtures rule-correct (terminals, fans, points,
  transfers, liable seats in both liability fixtures, 17-hand
  dealer/wind bookkeeping vs FR-M1/M2/M3, D9 false-win replay,
  A8 double-wind as two 1-fan entries). Cross-checked against the
  engine's own unit-test pins. No Epic 1–5 re-litigation warranted.
- serde wire format: f64 Points exact for every reachable stake
  (worst case ≈ 2.6×10¹³ quarter-points ≪ 2⁵³); TileId canonical
  u16 lossless + non-canonical rejection; no name collisions.
- Wire privacy: serialized Observations leak nothing (concealed-kong
  kind, other hands pre-terminal, concealed-rob tile pre-win);
  ConcealedKong event is tile-less.
- sim/fuzz randomization: all randomized rulesets valid;
  legal-command-random AI fair; F1 contract holds (10k fuzz + 1000
  sim green).
- doctest + the two new FR-E2 trip tests correct.

Three NITPICKS — all closed in one polish pass (commit above):
- N1: fixture `three-fan-tsumo` is a 4-faan hand → renamed to
  `four-fan-tsumo` (git mv; refs updated in src/lib.rs doctest,
  tests/determinism.rs, docs/tasks.md scope line). The SCORING
  fixture testdata/scoring/three-fan-tsumo/ is a genuine 3-fan
  all-chows hand and keeps its name.
- N2: second-flower-pass flower events are grouped per-seat, not
  FR-D2 pass-interleaved — option (b) applied: src/deal.rs module
  docs now state the per-seat grouping is a deliberate
  output-ordering choice (the tail draws follow FR-D2 exactly; the
  stream is output, not replay input, NFR-2).
- N3: FR-C9 Tsumo-projection wording self-contradictory → tightened
  in docs/requirements.md (offered only when the hand wins at
  min_fan; a false tsumo is still accepted and yields a FalseWin
  outcome, never a rejection; projection ≠ gate). The same
  ambiguous "not excluded from it" phrasing in the engine
  legal_commands doc was corrected to match.

Reviewer note (brief quality, no action needed): my brief had two
unit slips (wrote quarter-points as points for multi-winner 32768
and twelve-tile 2048) — the reviewer adjudicated against the
fixtures and the fixtures were right. Lesson: briefs citing fixture
values should use points from expected.json, not quarter-points.

Bar after polish: 327 tests debug AND release; clippy 0; doc 0;
fmt clean; demo runs.

### Next

Principal review over the full Epic 6 range 59c3b4b..HEAD.

## 2026-12-02 — Epic 6 principal review closed; EPIC 6 COMPLETE

### Principal review verdict: **APPROVED** (0 blocking, 5 nitpicks)
- Subagent `review-e6-principal`, scope `59c3b4b..HEAD` (the full Epic 6
  range including both nit-closure commits), output:
  `.pi/plans/2026-12-02-sikwu-epic6-review-principal.md`.
- Independently re-verified the full bar (debug + release), the fuzz
  twin's summary internal consistency (171,109 state-unchanged checks
  = exactly the garbage-rejection total; the three zero-hit error
  variants all accounted for: `BelowMinimumFaan` reserved by design,
  `HandNotComplete` corrupt-state guard, `BoatRuleBlocked` pinned by
  the boat-rule fixture), sim stdout byte-identity across same-seed
  runs, and the recorded 373 pedantic count.
- Adjudicated sound: the serde custom impls (boundary validation, no
  silent data loss, round-trip exact for every reachable stake), the
  harness architecture (driver duplication in determinism.rs
  acceptable — separate test crates, documented), the fuzz twin's
  coverage (garbage generator covers all 7 Command variants; the
  snapshot check on garbage-only steps is complete because a
  legal-step Err panics via F1), the determinism pins, the sim, the
  trip tests, the traceability table, and the lint pin.

### Nitpicks N1–N5 closed (commit `0c7f380`)
- **N1** — harness structs silently ignored unknown JSON keys (a typo
  in an optional pin like `expected_error`/`dealer`/`game_over`
  silently disabled the pin; the `Flags` doc "an unknown name is a
  schema error" was false): `#[serde(deny_unknown_fields)]` on all
  harness-owned structs in both test files; the determinism driver's
  subset structs declare the full key set (unused fields) so typos
  are still rejected. Verified: serde 1.0.229 supports
  deny_unknown_fields + `#[serde(flatten)]` (scratch-crate test);
  all 11 game + 7 scoring fixtures parse; a deliberate unknown field
  is now a schema error.
- **N2** — the `expected_error` arm now snapshots the four seats'
  public `Observation` before the apply and asserts equality after
  the Err ("a rejection changes no state" directly pinned, mirroring
  the fuzz twin's snapshot checks).
- **N3** — the harness no longer shadow-accumulates final scores;
  `run_game_fixture` asserts `Match.scores` (public field, the match
  layer's own bookkeeping) against the committed values — strictly
  stronger and ~15 lines of driver state deleted.
- **N4** — `fuzz/README.md` states what a libFuzzer run adds
  (sanitizer instrumentation the stable twin cannot provide) and what
  it does not (directed coverage-guided mutation: the 8-byte seed
  mapping makes seed mutations uncorrelated; decode commands from the
  input bytes instead if ever wanted).
- **N5** — the crate docs note that the mini-game doctest requires
  the default `serde` feature (`--no-default-features --doc` cannot
  compile it; the library itself still builds and passes without
  serde — verified).
- Bar after the polish: 299 unit + 32 integration/serde/doc tests
  green debug AND release, clippy 0 warnings, fmt clean, doc 0
  warnings, demo + sim run, `--no-default-features --lib --tests`
  green.

### Recorded follow-up (non-blocking, environment-constrained)
- **T6.3.1** (new, registered): the `cargo fuzz run fuzz_commands`
  ≥1-minute run — T6.2.1's last acceptance item — needs a nightly
  toolchain + cargo-fuzz, which this environment (Arch rust 1.99
  stable, no rustup) cannot install. The seeded twin
  (`tests/fuzz_seeded.rs`, 10k games) is the executable CI gate and
  is green; the libFuzzer target is committed and `cargo check`s on
  stable. When a nightly toolchain is available:
  `cargo +nightly fuzz run fuzz_commands` for ≥1 minute, confirm zero
  findings, then record the run (date, duration, sanitizers, corpus
  size) in `fuzz/README.md` replacing "Status: pending" and in the
  T6.2.1 completion notes. If it finds anything: fix both copies of
  the step loop (fuzz target + seeded twin are mirrored by design).

### Epic 6 status: **COMPLETE**
All eight chunks landed and verified (A1 `770f6c6`, A2 `098ff5f`,
B1a `d2b5745`, B1b `ba0784b`, B1c `9c95d0f`, B2 `9160b6a`, B3
`7a410d3`, C1 `562a2e8`, C2 `12e1b64`, D `0616430`), both reviews
APPROVED (domain after 3 nitpicks, principal after 5), all eight
nitpicks closed (`ea74c39`, `0c7f380`). Remaining open work in the
project: T4.4.1 (optional per-kind kong-provenance housekeeping) and
T6.3.1 (nightly-only fuzz run) — both non-blocking.

## 2026-12-02 — REPL example landed (user request, outside the epic loop)

Direct user request: an interactive terminal interface where the user
plays one seat against three legal-command-random AIs, with board +
hand rendered each turn and the engine's `legal_commands` API driving
the move list.

- New file: `examples/repl.rs` (no `src/` changes — a pure client of
  the public API).
- Modes:
  - interactive (default): you + three AIs, per-move prompts with a
    numbered legal-move list and free-form input (`d 5m`, `tsumo`,
    `win`, `pung`, `chow 6d 7d 8d`, `kong c|a|o <tile>`, `pass`,
    `board`, `help`, `q`).
  - `--auto`: four AIs, a full match, deterministic per seed.
  - `--seat E|S|W|N` (or e/south/west/north/1-4), `--seed <u64>`
    (default 0xC0FFEE, the sim's default).
- The match runs with `dealer_stays_on_draw: false` — the setting the
  demo's match scenario and the full-game fixture pin — because with
  the FR-R1 default (`true`) a match against random AIs (which draw
  most hands) keeps the dealer and runs thousands of hands (verified:
  9503 hands, all four winds, correct FR-M2/FR-M3 bookkeeping
  throughout). `--stay` restores the FR-R1 default.
- Verified:
  - `--auto` plays a full 16-hand match; dealer/wind progression is
    textbook (E→S→W→N per wind, wind advances after the 4th distinct
    dealer).
  - same seed → byte-identical match; different seeds differ.
  - scripted interactive session: board rendering, numbered moves,
    chow-claim offer, discard-only claimed turn, between-hands prompt,
    mid-hand quit — all correct.
  - full bar: 327 tests debug + release, clippy 0, fmt clean, doc 0.
- README quickstart + "where to look" updated.

## 2026-12-02 — REPL UI polish (user feedback on the new example)

Two fixes to `examples/repl.rs` from playing it:
1. The in-turn note said "discard one of your 14 tiles" even when
   melds had reduced the hand — it now uses the real count from the
   observation ("discard one of your 8 tiles" with two melds).
2. The freshly drawn tile is now shown set apart from the sorted
   hand — `your hand (11): 4d 9d 1s ... S W  |  8d (just drew)` — the
   way a physical table shows it. The public `Drew` event is
   tile-less by design (§11 privacy), so the REPL diffs the human's
   own observation across each applied step: a step adds at most one
   tile kind to one seat's hand (head/tail draw, flower replacement,
   kong replacement), and on a claim turn it adds none (the claimed
   tile goes to the face-up meld, which is already shown). The
   annotation renders only while the human holds the turn and resets
   at each hand boundary.

## 2026-12-02 — REPL TUI effort: staged plan + Stage 1 landed (user request)

User request: a proper terminal UI for the REPL — tile glyphs instead
of text abbreviations, color, arrow-key action selection, a
well-formatted board. To be done **in stages** so the user can check
in on the UI after each one.

Architecture decision: the rendering is a client-side presentation
layer (same principle as the drawn-tile indicator). The engine and its
wire format stay untouched; crossterm is an **optional** dependency
behind the `repl-ui` feature (off by default), so the library and the
other examples build with no terminal dependency. The example moved to
`examples/repl/` (main.rs + repl.rs + tiles.rs) to host the staged
modules.

Stages:
1. **CJK tile glyphs + suit colors** (line-based REPL) — Landed.
   Authentic faces: 一萬/三条/五筒 (rank + 萬/条/筒), winds 東南西北,
   dragons 中(red)/發(green)/白(dim), flowers 春夏秋冬梅兰菊竹
   (magenta); dots blue, bamboo green, characters white+red-萬.
   Requires a CJK-capable terminal font (table swap in tiles.rs if
   not). Run: `cargo run --example repl --features repl-ui`.
2. crossterm TUI: alternate screen, fixed table layout, arrow-key
   move selection (↑↓ + Enter), Esc quits — pending user feedback on
   stage 1.
3. Polish: claim-flash/highlight, event log panel, tenpai readout,
   wall progress — pending.

Stage 1 verification: 327 tests (default, `--features repl-ui`,
release), clippy clean in both configurations, fmt clean, doc 0
warnings, demo + sim run (sim checksum unchanged — engine untouched),
no-feature run prints the feature hint and exits 2.

## 2026-12-02 — REPL TUI Stage 1b — glyph schemes reworked per user feedback

User feedback on the CJK-face rendering: no CJK for bamboo/dots;
wants pictographs/emoji, or bracketed English labels like
`[1 char] [2 bamboo] [3 dots]`; char red, bamboo green, dots blue —
and the *proper mahjong tile coloring if real tiles can render*.

Resolution: the glyph layer (`examples/repl/tiles.rs`) now has two
selectable schemes, `--tiles <emoji|english>` (default `emoji`):
- `emoji`: the Unicode Mahjong Tiles block (🀀–🀩) — the actual tile
  pictures, with the authentic coloring baked into each glyph (🀄 red
  dragon, 🀋 5 of characters…). Block order pinned in the code
  (winds/dragons U+1F000–6, chars U+1F007–F, bamboo U+1F010–8,
  dots U+1F019–21, flowers U+1F022–9).
- `english`: bracketed labels (`[5 char]`, `[2 bamboo]`, `[3 dots]`,
  `[east]`, `[red dragon]`, `[spring]`), colored per the request
  (chars red, bamboo green, dots blue; 中 red / 發 green / 白 dim,
  winds bold, flowers magenta). Long hands wrap (HAND_LINE_WIDTH 76).

The CJK scheme is gone (user rejected it). The engine is still
untouched; the full bar stays green in both configurations and the
sim checksum is unchanged.

## REPL stage 2 — the alternate-screen TUI (landed)

**Status:** COMPLETE — commit `f24f27c` (2026-12-03).

`examples/repl/` is now split into `main.rs` (CLI parsing + entry),
`repl.rs` (the shared `Repl` state + line-based `--auto` backend),
`tiles.rs` (glyph schemes), and the new `tui.rs` (the TUI).

### What landed

- **Alternate screen, full-frame redraws.** `print_frame` clears and
  rewrites the whole frame top-anchored on every state change; the
  cursor is hidden; nothing scrolls. `TermGuard` owns raw mode +
  alternate screen + hidden cursor and restores all of it on drop —
  including on panic.
- **The hand row IS the selector.** On the human's turn the
  underbracketed row is the hand itself (canonical order, the drawn
  tile bold and moved last — the client-side annotation), followed by
  the in-turn kongs and `tsumo` when legal. In a claims phase it is
  the claim options (`[win]`, `[kong …]`, `[pung]`, `[chow …]`,
  `[pass]`) in engine FR-P2 order. Always exactly `legal_commands`
  (F1).
- **Arrow keys + Enter.** ←/→ move the underbracket (the caret is
  drawn directly beneath the selected entry, even across wrapped
  lines), ⏎ plays it. A typed command is still accepted as a
  fallback (⏎ submits; a slip the engine declines is flashed red and
  the selection stands).
- **Frames.** Seat choice → welcome → match (board + feed + note +
  selector + key help) → terminal reveal (winning hands, transfers,
  false-win penalty) → closing. `h` help at any time; `q`/Esc leave
  (mid-hand exits note that the engine's state was authoritative).
- **`--auto` unchanged in behavior** — the line-based full-match mode
  remains (the TUI needs a human in the loop).

### Verification (independently re-run by the orchestrator)

- `cargo build`, `cargo test` (299 + 1 + 2 + 1 + 1 + 22 + 1 doctest),
  `cargo test --release` — all green
- `cargo clippy --all-targets` and `--features repl-ui` — zero warnings
- `cargo fmt --check`, forced `cargo doc --no-deps` — clean / zero
  warnings
- `cargo run --example demo` — runs
- `cargo test --features repl-ui` — green
- plain `cargo run --example repl` — feature hint, exit 2
- pty smoke tests: seat choice → welcome → board (14 tiles, flowers,
  feed) → selector with underbracket → discard via ⏎ (`you: discards
  🀟` in the feed) → `q` → closing frame, exit 0; `--auto --seed 7`
  plays a full 16-hand one-East match to `game_over`.

### Follow-up (stage 3, not started)

Polish: claim-flash highlight, a scrolling event log, tenpai readout,
wall progress bar. None of it touches engine state — all client-side.

## REPL stage 2b — size-aware TUI (2026-07-21)

User-reported: the TUI formatted/sized wrong — lines wrapped or began
in unexpected places because the layout was fixed-width (74/72 cells)
regardless of the real terminal. Fixed, all client-side:

- **Sizing.** `crossterm::terminal::size()` at TUI entry;
  `Event::Resize` updates `Repl.term_w/term_h` and the loop redraws,
  so the frame re-lays out live as the window changes.
- **Cell math (`tiles.rs`).** `is_wide()` (CJK + mahjong block + emoji
  ranges = 2 cells), `cells()` (ANSI-aware display width), and a
  word-aware `wrap_cells()` — wraps at spaces, hard-splits a word that
  alone exceeds the line, keeps the first line's own leading indent,
  and prefixes continuation lines with the indent. Unit tests pin the
  behavior.
- **Frames.** Header, hand, rivers, notes, selector, feed, terminal
  reveal, help, welcome, closing, and the resize notice all wrap to
  the window width; separator/rule lines are sized to the window; the
  feed drops to 2 lines on short terminals. A frame that does not fit
  (width < 44 or too tall) is replaced by a resize notice; it returns
  when the window grows.
- **CLI.** A flag missing its value (`--seed` with no argument) now
  prints usage and exits 2 instead of panicking (the earlier panic
  surfaced in a pty test).
- **Off-by-one caught by the harness.** `wrap_cells` originally
  flushed on `w + ww > width` without counting the joining space, so
  wrapped lines came out one cell too wide; fixed and re-verified.

### Verification (independently re-run by the orchestrator)

- Full bar green: `cargo build`, `cargo test` (299 + 1 + 2 + 1 + 1 +
  22 + 1 doctest), `cargo test --release`, `cargo clippy --all-targets`
  (both with and without `--features repl-ui`, zero warnings),
  `cargo fmt --check`, forced `cargo doc --no-deps` (zero warnings),
  `cargo run --example demo`, `cargo run --example sim` (1000 games,
  zero panics), `cargo test --features repl-ui` (7 groups ok), plain
  `cargo run --example repl` (feature hint, exit 2),
  `--auto --seed 7` full 16-hand match to `game_over`.
- **pty frame checks** (screen-level: every line of the last written
  frame measured in terminal cells, wide chars counted as 2):
  80x24, 60x20, 44x24 — board and closing frames fit exactly
  (max line == window width, frame height <= window height);
  44x18 — resize notice shown in place of the too-tall frame;
  live resize 50x15 -> 110x30 mid-match — frame re-lays out to the
  new size. `--tiles english` at 80x24 fits (hand and selector wrap
  to 3/2 lines, underbracket under the right entry); at 60x20 the
  frame is genuinely too tall, so the resize notice shows (correct).

### Follow-up (stage 3, not started)

Polish: claim-flash highlight, a scrolling event log, tenpai readout,
wall progress bar. None of it touches engine state — all client-side.

## 2026-02-14 — REPL stage 2c: positioned TUI rendering (landed, verified)

**Trigger.** The user reported the TUI "not lined up correctly, and
the spacing is fixed" and pointed at sted's alternate-screen
implementation (`src/terminal.rs`: `MoveTo`-based absolute printing,
alternate screen, clear + re-print every update) as the reference
approach.

**Diagnosis.** Stage 2b wrapped every frame to the window width, but
the frame was still a *streamed line list*: each element occupied as
many rows as its wrap produced, and every element below inherited the
rows above it. Any neighbor that wrapped differently (a long feed
line, a wrapping header, a two-row hand) shifted everything under it.
Spacing was per-content, not per-window — the opposite of what a
TUI should do.

**Fix (commit `382d913`, client-side only: `examples/repl/{tui,tiles}.rs`):**
the renderer now works the sted way.
- `TermGuard` additionally disables line wrap for the TUI lifetime
  (restored on drop, panic-safe).
- A frame is a list of `Cell { col, row, text }`: `Repl::draw` clears
  the screen once and prints each cell at its absolute position
  (`MoveTo` + `Print`, via `crossterm::queue`). Every position is
  computed from the current `term_w`/`term_h`, so a resize event
  simply re-lays out and redraws — nothing can reflow and shift a
  neighbour.
- Board top-anchored: header (wraps, centered) on row 0; the four
  rivers as **columns spread across the full width** (the old
  stacked rivers wasted half the window); scores centered;
  full-width separator.
- Action area bottom-anchored on the last rows: flashed error, note
  (max 2 lines), the hand (claims phase only), melds, flowers, the
  selector block (centered; the caret occupies its own *inserted*
  row so a wrapped hand never collides with the row below), status
  line on the final row (shortened on narrow windows). The feed
  fills the gap between separator and action area, bottom-aligned.
- `tiles::clip_cells`: ANSI-safe, full-width-glyph-safe clipping (a
  cell longer than the remaining width is trimmed, never wrapped —
  wrap is off). Each cell also gets an SGR reset after printing, so
  a clip that lands mid-style cannot leak the style into later
  elements (SGR state persists across rows).
- Seat/welcome/help/closing are centered blocks; welcome/closing
  paragraphs wrap and the block re-centers.
- Too-small frames show the centered resize notice, as before.

**Bugs the rewrite caught (all in the new code, found by the pty
harness before shipping):**
- The caret was painted *on top of* the next wrapped selector row
  (English scheme, wrapped hand): fixed by inserting the caret row
  and shifting the rows below.
- A mid-word clip leaves the opening SGR escape open; the old
  per-line model reset implicitly, the positioned one does not —
  fixed with the per-cell reset above (and the `clip_cells` unit
  test pins the exact clip).

**Verification (independently re-run by the orchestrator):**
- Full bar green: build, `cargo test` (7 groups ok, 299 lib +
  integration + 22 serde + doctest), `cargo test --release` (7
  groups), `cargo clippy --all-targets` with and without
  `--features repl-ui` (zero warnings), `cargo fmt --check`,
  `cargo doc --no-deps` (zero warnings), demo, sim (1000 games, zero
  panics/rejections), `cargo test --features repl-ui` (7 groups),
  `cargo test --features repl-ui --example repl` (6/6, incl. the new
  `clip_cells` tests), plain `cargo run --example repl` (hint,
  exit 2), `--auto --seed 7` full 16-hand match.
- **pty virtual-screen checks** (new harness replays the actual
  escape stream into a grid with wrap off and asserts no write past
  the window edge): zero overflows across 80x24, 60x20, 44x24,
  44x18 (fits exactly), 44x14 (notice), `--tiles english` 80x24 and
  60x20, and the full frame set: seat, welcome, deal board,
  mid-game board, deep board (full rivers, melds, 8-tile hand),
  claims frame (hand + `[pung] [pass]` selector), terminal reveal
  (exhaustion draw), closing.
- **Live resize** 50x15 -> 110x30 mid-match: the next redraw
  re-lays out at the new size (rivers spread to 110, note back to
  one line, hand re-centered, full help line restored). A
  crossterm probe confirmed `Event::Resize` arrives from a pty
  `TIOCSWINSZ`.

**Follow-up (stage 3, not started):** claim-flash highlight,
scrolling event log, tenpai readout, wall progress bar — all
client-side.

## 2026-02-14 (2) — TUI alignment fixes (landed, verified)

**Trigger.** User: "much better", but two things still misaligned —
the pre-game key-press hints, and the caret that signals the
selected tile.

**Root cause (the caret).** The seat-selector `StaticItem` widths
were hand-copied and every one was one cell too wide (`[east]` is 6
cells, declared 7; `[south]` 7/8; `[west]` 6/7; `[north]` 7/8).
`static_select` places each item at the running sum of declared
widths + 1, so each item after the first landed one cell too far
right (the visible "double spaces") and the caret — built from the
same widths — drifted 1–3 cells from the selected label. Fix:
`StaticItem::new` computes the width from the label via
`tiles::cells` (commit `9020615`). The in-game hand caret was
verified exact (tile widths are computed, not hand-copied) — the
drift was the seat frame only.

**Also fixed.** The seat frame's key hint was left-pinned at col 2
while title/items are centered — now centered under the block. The
welcome/closing paragraph lines were left-aligned as a block (sitting
far left of the centered title) — each line is now centered on the
window.

**Verification.** pty harness: seat items single-spaced and
centered; caret at the exact center of the selected label for all
four seats (right-arrow walk); in-game caret exact under the 6th
tile after five moves; zero overflows at 80x24 / 60x20 / 44x24 /
44x18. Full bar green; sim checksum unchanged (determinism
intact).

## REPL stage 2d — the table layout + box tiles (2026-07-16)

### What changed

The user reported four issues with the stage 2c TUI and asked for a
neater, table-like layout: (1) the hand-selector caret drifted right
of the underbracket as it moved; (2) other seats' exposed melds were
not shown; (3) the Unicode tiles looked small; (4) the frame was too
text-heavy — the user wanted the four seats oriented around a table
by cardinal direction.

All four are addressed in `examples/repl/` (client-side only — no
`src/`, wire, serde, or engine changes):

1. **Caret drift — fixed by construction.** The selector's item
   widths were measured from the items' own rendered strings
   (`SelItem::width` = `tiles::cells` of the item's first rendered
   row), so the caret column can never desync from the drawing.
   Under the new box scheme every hand tile is exactly 4 cells wide,
   which makes the geometry exact on every terminal (no font
   dependency). Verified with the pty virtual-screen harness: the
   caret sits exactly under each tile as it moves (col 32 vs tile
   center 31.5 at the 6th tile, seed 42).
2. **Other seats' melds.** The board frame is now a *table*:
   - row 0: the header (hand · round · dealer · wall);
   - north: label (score + exposed flowers), river, melds — centered
     across the top;
   - west / east: label, river, melds — left and right on the same
     rows (each side wrapped to half the window);
   - you: the bottom-anchored action area (label with the dealer
     marker, note, hand/selector, key help).
   The event feed is centered in the middle of the table,
   bottom-aligned (the most recent line sits next to the action
   area).
3. **Bigger tiles — the `box` scheme (new default).** The hand
   renders as a row of 3×4-cell box-drawn tiles (`┌──┐ │5m│ └──┘`)
   with compact codes everywhere else: `5m`/`5s`/`5p` (suit colors
   red/green/blue), winds `E S W N` (bold), dragons `Rd`/`Gd`/`Wd`,
   flowers two-letter (`Sp Su Au Wi Pl Or Ch Ba`). The drawn tile
   gets a **bold** border, the selection a **yellow** border.
   `--tiles emoji` (🀀–🀩) and `--tiles english` still work.
4. **Less text.** Compact codes replace the emoji/label runs in
   rivers, melds, and the feed; melds render as `[chow 4m 5m 6m]`,
   `[pung 8s]`, `[kong 4p]`, `[ckong 4p]` (hidden concealed-kong
   tiles show `??` — the public observation never carries them).

### New structures

- `tiles::Emphasis` (Plain/Drawn/Selected), `tiles::box_tile`,
  `tiles::code`, `tiles::code_styled`, `tiles::flower_code`,
  `tiles::flower_styled`, `tiles::feed_tile`, `tiles::meld_str`,
  `tiles::bare_label`, `tiles::BOX_TILE_W` (4 cells).
- `tiles::colorize` — the kind→SGR mapping (shared by
  `code_styled` and the box tile's padded inner).
- `Selector` is now multi-row aware: `TileMode` (Big = 3-row box
  tile / Mini = one-line glyph, label, or code), `SelItem::rows`,
  `SelItem::width` (measured from the rendered row), and
  `Selector::layout` returns the text rows plus the caret's
  `(row, col)` — the caret occupies its own inserted row, rows
  below shift down, and mixed-height rows center vertically.
- `Repl::table_top` replaces `board_cells` (returns the top-anchored
  cells and the row the feed zone starts at); `Repl::feed_cells`
  centers the feed; `Repl::hand_rows` renders the claims-phase hand
  (3-row box block when the box scheme is active and the hand fits,
  otherwise the compact `your hand (n): …` lines); `Repl::seat_label`
  builds `name · N pts · flowers`; `cell_right` right-aligns to the
  right margin.
- `repl.rs` feed paths (`cmd_feed`, the claims narration, the deal
  flower lines) now use `tiles::feed_tile` so feed tiles carry
  suit colors under the box scheme.

### The claims frame

In a claims phase the bottom block is: you label → note
(`West just discarded 9s — claims are open`) → the hand (3-row box
block when it fits, dimmed compact lines otherwise) → your melds →
the claim-options selector (`[pung] [pass]`) with the caret → the
key help.

### Verification

- `cargo build`, `cargo test` (7 groups ok), `cargo test --release`
  (7 ok), `cargo clippy --all-targets` (0), `cargo clippy
  --all-targets --features repl-ui` (0), `cargo fmt --check`,
  `cargo doc --no-deps` (0 warnings), `cargo run --example demo`,
  `cargo run --example sim` (checksum `0x000000000002b7bc`,
  unchanged — engine behavior is untouched),
  `cargo test --features repl-ui` (7 ok), `cargo test --features
  repl-ui --example repl` (9 ok, incl. the new box/meld/code
  tests), plain `cargo run --example repl` (hint + exit 2),
  `--auto --seed 7` full 16-hand one-East match.
- pty virtual-screen harness (wrap off, wide glyphs counted as 2
  cells): **zero overflows** at 80×24, 60×20, 44×24, 44×18, plus
  `--tiles english` at 80×24 and 60×20 and `--tiles emoji` at
  80×24. A 60-column window correctly drops the 14-tile hand to the
  mini row (69 cells > 56). A 60-step seed-42 game (human always
  plays the selected move) produced zero overframes and the claims
  frame, the terminal (drawn-hand) frame, and the bold-border
  drawn-tile annotation were all captured correctly.
- Only `examples/repl/{main,repl,tiles,tui}.rs` changed.

### Follow-up (open, user's call)

- Stage 3 polish is still on the table: claim-flash highlight,
  scrolling event log, tenpai readout, wall progress bar.
- The `box` scheme's compact codes use `p` for dots (the wire name
  is `d`) — a deliberate presentation choice (dots/dots clash); the
  wire names are untouched.

## TUI polish — ring selector, cyan drawn tile, blue directions (2026-07-16)

Small user-requested fixes on top of stage 2d (commit `722a90d`),
client-side only (`examples/repl/`):

1. **Ring-wrapping selector.** `Selector::move_left`/`move_right`
   wrap around the item ring (left of the first is the last, right
   of the last is the first); the seat chooser in `static_select`
   got the same treatment.
2. **Cyan drawn-tile border.** `Emphasis::Drawn` in `box_tile` now
   uses a bold **cyan** border (previously plain bold), clearly
   distinct from the yellow selection border. The in-turn note and
   the help frame say "cyan border = the tile you just drew".
   Mini modes (emoji/english, or a hand too wide for box tiles)
   keep the bold annotation.
3. **Blue seat directions.** The direction words in the table's
   seat labels (`north`, `west`, `east`, and the `(east)` in the
   human's `you (east)` row) render blue, like the dots suit; the
   "you" word stays bold white.

### Verification notes

- Crossterm on a 256-color terminal maps the named colors to the
  *bright* 256 indices: `blue` → `38;5;12`, `cyan` → `38;5;14`
  (plain `34`/`36` never appear), and it emits a styled string's
  color and bold as two separate SGR escapes (`38;5;14m` then
  `1m`) — escape-stream assertions must account for both.
- Ring wrap verified in the pty: two lefts from the first tile put
  the caret exactly on the 12th tile (col 67); the seat chooser
  wraps east → north with the caret centered on `[north]`.
- Zero overflows at 80×24, 60×20, 44×24, 44×18, plus the english
  scheme at 80×24 and 60×20. Full bar green: clippy 0 (both
  feature modes), fmt, doc 0, tests (7 groups + 9 example tests),
  demo, sim checksum `0x000000000002b7bc` unchanged, `--auto`
  16-hand match.
- Gotcha hit while verifying: `cargo build`/`clippy`/`test` *without*
  `--features repl-ui` rebuilds the repl example binary as the
  non-UI stub (feature hint, exit 2) — re-build with the feature
  before pty runs.

## TUI — viewer-relative table + your river (2026-07-16)

The user asked to "make sure the rivers display for the other
players." The opponents' rivers were in fact already rendered (the
fixed north/west/east columns), but the fixed layout exposed a real
gap: the columns only make sense when the viewer sits south. When
playing east (the default) the viewer's own river sat in a column
labelled `east` (easy to miss as "an opponent's"), and when playing
south the viewer's river was shown **nowhere**.

Fix (commit `ea06964`, client-side only):

- The table is now **relative to the viewer**: the viewer is always
  at the bottom; the three columns are always the opponents —
  opposite across the top (`you + 2`), left-hand seat on the left
  (`you + 1`), right-hand seat on the right (`you + 3` — turns
  proceed counter-clockwise, so the right-hand seat plays just
  before the viewer). Every seat is shown exactly once.
- The bottom block gains the **viewer's own river**, centered under
  the "you" label (at most two wrapped lines; counted in the
  bottom-block height fit check). All four rivers are now always
  visible.
- `table_top` computes the relative seats with
  `Seat::from_index((you.index() + n) % 4)`; `draw_select_frame`
  renders `my_river_lines` after the "you" label. The module docs
  diagram (viewer = east: west top, south left, north right) and
  the `table_top`/`draw_select_frame` docs were updated.

### Verification

- pty captures with the viewer **east** (default) and **south**
  (right-arrow on the seat frame): opponents' rivers + melds in the
  three columns, the viewer's river under "you" in both cases, the
  south case previously had no viewer river at all.
- Zero overflows at 80×24, 60×20, 44×24, 44×18, plus the english
  scheme at 80×24 and 60×20; the 60-column frame wraps side rivers
  to half-width and the viewer river under the label.
- Full bar green: fmt, clippy 0 (both feature modes), tests (7
  groups + 9 example tests, `--release` 7), doc 0, demo, sim
  checksum `0x000000000002b7bc` unchanged, `--auto` 16-hand match.

## TUI — preselect the drawn tile each turn (2026-07-16)

User request: "make the newly drawn tile selected each turn —
typically you want to play the tile you just drew."

Change (commit `825b32c`, client-side only): `build_hand_selector`
now sets `sel.selected` to the drawn tile when one was drawn this
turn. The reorder already moves the drawn tile to the end of the
discards, and the in-turn extras (kongs, `tsumo`) are never
discards, so `rposition` on the drawn kind finds exactly the drawn
item. Edge cases:

- the deal (14 tiles, nothing drawn) → first tile selected;
- discard-only claim turns (the claimed tile goes to the face-up
  meld, so `note_drawn` records nothing → `drawn_tile` is `None`)
  → first tile selected;
- flower/kong replacement draws → the replacement tile is
  preselected.

The help frame and the module docs note the preselection.

### Verification

- pty (seed 42): the deal frame has the caret under tile #1 of 14;
  each subsequent head-draw turn under tile #14 of 14 (the
  cyan-drawn tile).
- Zero overflows at 80×24, 60×20, 44×24, 44×18 plus the english
  scheme. Full bar green: fmt, clippy 0 (both feature modes), tests
  (7 groups + 9 example tests, `--release` 7), doc 0, demo, sim
  checksum `0x000000000002b7bc` unchanged.

## TUI — ASCII table with bordered rivers (2026-07-17)

User request: "It's still difficult to visualize the table and the
rivers. Is it possible to draw a table in ascii and represent the
rivers of each player as tiles with borders as well?"

Change (commit `3abdb3a`, client-side only):

- The board is now a bordered table: a full rectangle (top/bottom
  borders, vertical borders through every inner row including the
  feed zone) with the header inside, the opposite seat across the
  top, the side seats left/right, you across the bottom, and the
  feed in the middle. Every seat shows label (score + flowers),
  river, and melds.
- Under the box scheme each river is a wall of small bordered chips
  (`╭4p╮` / `╰──╯`, 2 display rows per chip row) — `river_chip` and
  `river_chip_rows` in `tiles.rs`. The two side rivers grow toward
  the middle and meet there (`river_chip_rows_shared`), which is two
  rows shorter than half-width packing in the late game.
- The table is split into a top part and a bottom part (the
  `Table` struct) because the feed height is only known at
  frame-layout time; the bottom part is bottom-anchored directly
  above the action area or the terminal reveal.
- The `Table` replaces the old `table_top`; both frame renderers
  draw the feed between the parts and the vertical borders through
  the feed zone.

Fixes found by the pty virtual-screen harness:

- Bottom-block placement was off by one: the block (now including
  the status row) must start at `h - bottom_total` and end exactly
  at the last terminal row; the old arithmetic overlapped the
  table's bottom part on tight windows (visible as the side seat's
  meld printed on the `you` label row).
- The late game (12+ tiles per river) no longer overflows
  80×24: two decorative gap rows were dropped from the table, and
  the shared side-river packing saves two more rows when both side
  rivers are long. A full long hand (seed 1, ~27 board frames, two
  hands to the wall) now runs with zero resize notices.
- Pre-existing: the welcome frame overflowed by one row at narrow
  widths (fixed paragraph-height assumption) — it now measures the
  real wrapped block, centers it, and falls back to the resize
  notice; the closing frame gets the same exact-height fit check.

Verification:

- pty virtual screen, zero overflows and zero panics: 80×24 and
  60×20 (short and full long-hand runs), 44×24, 44×18, 44×14
  (resize notice only, as it should be), plus the english and
  emoji schemes at 80×24/60×20. Claim frames, terminal frames, and
  the mid-game shared-river layout all verified under the harness.
- Two new unit tests for the chip packing, including the asymmetric
  case where one river outlives a row (this caught the
  out-of-range slice panic in `river_chip_rows_shared`).
- Full bar green: fmt, clippy 0 (both feature modes), tests (7
  groups + 11 example tests, `--release` 7), doc 0, demo, sim
  checksum `0x000000000002b7bc` unchanged, plain repl hint + exit
  2, `--auto --seed 7` full 16-hand match.
- No src/, wire, serde, event, or engine behavior changes.

## 2026-12-04 — Card-table board landed (board tiles, vertical side rivers, wall square, two fit tiers)

The user's requested board redesign is implemented and verified:
rivers and melds as board tiles, side rivers growing vertically, the
last discard as a full labelled tile in the middle, and the remaining
wall as a square of tile marks that loses one mark per draw.

- `tiles.rs`: new card helpers — `board_tile` (matches the in-hand
  tile; `None` → blank `??` tile for hidden kongs), `board_tile_rows`
  / `board_tile_width`, `river_tile_rows` (horizontal tile rows),
  `river_tile_wall` (vertical tile wall, down then right; a single
  partial column is only as tall as its tiles), `wall_grid(n, max_rows)`
  (the remaining wall: a `ceil(sqrt(n))` square that flattens to a
  squarish rectangle when capped — always exactly `n` marks),
  `meld_group` / `meld_tile_rows` (melds as labelled tile groups),
  `river_chip` / `river_chip_wall` (2-row bordered chips and their
  vertical wall — the compact tier's side rivers), and
  ANSI-aware `wrap_cells` (escapes stay attached to their styled
  characters). Old chip helpers removed. Unit tests cover each.
- `repl.rs`: client-side `last_discard: Option<(Seat, TileKind)>` —
  the public `current_discard` only lives while a claims phase is
  open, so the middle's full discard tile is tracked across steps
  (stored by kind; the observation's `TileId` is mapped with `.kind()`).
- `tui.rs`: the table is now `card_table` → `card_table_pass`
  (self-contained: all cells + height, `Err((w, h))` = required size).
  Two tiers, chosen per frame:
  - card tier: every river as board tiles, melds as tile groups;
  - compact tier: top/bottom rivers as one line of suit-colored
    compact codes, side rivers as vertical chip walls, melds as
    compact text — serves short windows (a full late game renders on
    80×24).
  Geometry: the header lives in the top border (one saved row); the
  side-strip width is a fixed point over label rows (≤ 2), side meld
  rows, and the wall's columns per tier (tile wall 3 rows/tile, chip
  wall 2); the wall square is capped by the center's budget; when the
  width cannot afford the side columns the pass searches taller
  heights before reporting a size; when neither tier fits the smaller
  requirement is shown (`draw_notice_req`). The zone's padding is
  saturating (a capped square can be narrower than the `wall N`
  label). The old `Table` struct / `river_rows` / `feed_cells` are
  gone; the feed (last up-to-3 lines) fills the spare middle rows.
- Verified (pty virtual screen, zero overflows, zero panics):
  80×24 full two-hand run (seeds 1, 42, 7) including the terminal
  frame — 0 resize notices; 100×34 and 80×40 full runs — 0 notices;
  60×20 — 3 notices late game (needs 60×22, two rows); 44×24 deal
  frame fits; 44×18 / 44×14 show the required-size notice; live
  resize 50×15 → 110×30 re-lays out cleanly; `--tiles english` 80×24
  full run 0 notices; emoji 80×24 full run 0 notices.
- Full bar green: fmt, clippy 0 (both feature modes), tests (7
  groups + 17 example tests, `--release` 7), doc 0, demo, sim
  checksum `0x000000000002b7bc` unchanged, plain repl hint + exit
  2, `--auto --seed 7` full 16-hand match.
- No src/, wire, serde, event, or engine behavior changes.

## 2026-12-04 — Fixed-height board box (full terminal height)

The user noted the board's height changed between frames as the
vertical side rivers grew, and asked for a fixed display height.

- The table's box now always spans the *full terminal height*:
  top border on row 0, vertical borders through every inner row,
  bottom border on the last row. The frame's shape no longer changes
  as the rivers grow.
- `card_table_pass` returns `Ok((cells, h))` (the box is always the
  full window); the content is top-anchored inside it and the fit
  check is unchanged (content must fit above the action area:
  `interior_h ≤ h - 2 - action_h`, otherwise the required-size
  notice).
- The action area (error/note/hand/selector/caret/status in the
  select frame; reveal + next-hand hint in the terminal frame) is
  drawn *inside* the box, directly above the bottom border: action
  rows at `h-1-action_h .. h-2`, status at `h-2`, bottom border at
  `h-1`.
- Docs: module docs + diagram updated (action rows now inside the
  box); `draw_select_frame` doc updated.
- Verified (pty virtual screen): 80×24 (seeds 1/42) full runs 0
  overflows / 0 notices / 0 panics; 100×34 0/0/0; 60×20 0 overflows
  (3 notices late game, needs 22 rows); english 80×24 0/0/0;
  44×18 → notices only (no overflow); 44×24 deal fits; live resize
  50×15 → 110×30 re-lays out at the full new height in the card
  tier, 0 overflows.
- Full bar green: fmt, clippy 0 (both feature modes), tests (7
  groups + 17 example tests, `--release` 7), doc 0, demo, sim
  checksum `0x000000000002b7bc` unchanged, plain repl hint + exit
  2, `--auto --seed 7` full 16-hand match.
- No src/, wire, serde, event, or engine behavior changes.

## 2026-12-05 — Fixed-band / stable-anchor card table (tiers sticky, zone degrades)

The user asked for stable anchors: adding tiles to a river or a meld
must not move other elements, the viewer's river must stay
bottom-anchored as the opposite river grows, the wall block must stay
centered, and melds must occupy fixed spots per seat.

- **Banded geometry.** `card_table_pass` now computes a pure
  `BandGeo` (iterative over a geometry-only `fit(hc)` check — never
  recursive through another full pass) and pins every seat's content
  to a fixed band of the content zone (rows `1..=hi`, `hi =
  h - 2 - action_h`):
  - opposite seat: river band rows `1..ro`, meld band rows
    `1+ro..ro+mo` (worst-case 3 meld groups reserved);
  - viewer: label row `hi-ro-mo`, river band below it, meld band
    `hi-mo+1..hi`;
  - side strips: walls from row 3 down to `hi-mo`, melds in the
    viewer's meld band;
  - middle zone: fixed rows `ro+mo+1..hi-ro-mo-1`; the wall block is
    centered in its top part (a fixed `t` rows), the feed takes a
    fixed bottom slice of the zone (at most 3 lines, and only when
    the zone keeps 4+ rows for the wall block).
  The opposite seat's label and the wall count moved into the top
  border row (alongside the hand header), freeing two content rows —
  this is what makes 80×24 fit.
- **Sticky tier.** The card table tries four passes in preference
  order — (card tier, wide strip), (card tier, narrow strip),
  (compact tier, wide strip), (compact tier, narrow strip) — where
  the strip's `wall_hold` (chips per side without overflow) is 18/20
  or 10. The pass that rendered the previous board frame leads the
  order (`Repl::sticky_pass`), so a window like 80×24 whose card
  tier fits only the deal keeps the compact tier for the whole match
  instead of flipping tiers every hand; a window resize clears the
  stickiness so a new size re-picks the richest tier that fits.
  When nothing fits, the smallest required height over all passes is
  reported.
- **Side overflow columns.** River chips beyond the strip's capacity
  (up to `wall_hold` reserved, 21 absolute max) render in extra
  column(s) beside the strip — the strip width, and therefore every
  anchor, stays fixed. The fit check reserves the overflow width at
  the zone's edges.
- **Graceful zone degradation.** On the tightest windows the middle
  zone degrades instead of failing the frame: the wall grid drops
  out first (the count stays in the top border), then the
  last-discard tile (the discard stays narrated in the feed). This
  restored 60×20 to a fully playable window (previously: notices for
  the whole game).
- **Underflow fixes.** `hi < 1 + 2ro + 2mo` (band overlap) now
  returns a fit failure instead of underflowing; `zone_rows` uses
  saturating padding; the label-less zone (grid only, no discard
  yet) starts at its first row.
- **Known limits (documented in module docs):** the bottom band
  moves one row when the action area's height changes between
  phases (a claims frame is a row taller than a discard frame); a
  side seat holding four exposed melds on a very tight window can
  spill its fourth meld line onto the note row (the bands reserve
  three — the worst case that still leaves the last-discard tile and
  feed on 80×24).
- **Toolchain bump (rust 1.100.1).** New lints forced small fixes:
  six `needless_range_loop` in test-only code (`src/deal.rs`,
  `src/engine.rs` — index loops rewritten as iterator loops, no
  behavior change) and the new cargo `unused_dependencies` check
  for the example-only `crossterm` optional (allowed via
  `[lints.cargo]` in `Cargo.toml` with a comment; the dependency
  stays feature-gated and the library still builds without it).
- Verified (pty virtual screen, full 45-key runs): 80×24 (seeds
  1/42), 100×34, 80×40, 60×20 (seeds 1/42), 44×24, english 80×24,
  emoji 80×24 — all 43 board frames, 0 notices, 0 panics, 0
  overflows; 44×18 → notices only (genuinely too small); live
  resize 50×15 → 110×30 re-lays out at the card tier with 0
  overflows. Anchor stability over 28 consecutive 80×24 frames:
  side walls fixed at row 3, top/bottom borders and status row
  fixed, wall block re-centered in a fixed zone as it loses one
  mark per draw; the only movement is the documented one-row bottom
  band shift on phase change. Sticky tier confirmed: one pass index
  per window for the whole match (no flips across the 2-hand
  seed-42 run).
- Full bar green: fmt, clippy 0 (both feature modes, on 1.100.1),
  tests (7 groups + 17 example tests, `--release` 7), doc 0, demo,
  sim checksum `0x000000000002b7bc` unchanged, plain repl hint +
  exit 2, `--auto --seed 7` full 16-hand match.
- Client-side files only (`examples/repl/*`) plus the two
  toolchain-forced test-code lint fixes in `src/` and the
  `[lints.cargo]` allow in `Cargo.toml`; no wire, serde, event, or
  engine behavior changes.

## 2026-12-05 — Full-bleed outer border (all state inside the box)

The user asked for the border to go all the way around the edge of
the terminal (touching all four sides) and for every piece of player
state (e.g. "you are East · seed 42 · dealer stays on a draw: no")
to sit fully INSIDE that border. Previously only the card-table
frame drew a box at all; the static frames used inset `━` rules or
no border, and the opposite seat's label lived in the table's top
border row.

- **`Repl::outer_box()`** — the shared frame border: top border on
  row 0, bottom on the last row, side borders in columns 0 and
  w-1. Every static frame (welcome, closing, both resize notices
  via the shared `draw_notice_lines`, help, seat choice) draws it
  first and places its content strictly inside (rows 1..h-2). Fit
  checks compare against the inner height (h-2); blocks drop lines
  from the bottom when the window is too short rather than printing
  over a border. The inset `rule_line` is gone.
- **Card table:** the top border carries ONLY the hand header;
  the opposite seat's state (score, flowers) moved from the border
  to row 1 inside the box, and the top bands shift down one row
  (river/meld bands from row 2, side labels rows 2-3, side walls
  from row 4; the bottom band is untouched). The module-doc
  diagram was consolidated to one (the previous session had left
  the old diagram in place with a broken fence balance — fixed).
- **`cell_centered` border clearance:** a centered line wider than
  the inner width (w-2) is clipped rather than printed over the
  border (fitted lines land exactly as before —
  (inner-tw)/2+1 == (w-tw)/2).
- **River reservation 21 → 18 (both tiers):** the label row costs
  one band row, and the compact tier's 21-tile reservation (3 code
  rows at 60 columns) made the tight 60×20 error-flash frame
  (action_h=7, hi=11 < need 12) fail with a spurious resize notice
  on every declined input. At 18 the rare exhausted-game overflow
  spills into the middle zone instead — matching the card tier's
  existing behavior.
- **Welcome title** is 41 cells so it fits the inner width of a
  44-column window (the smallest supported).
- Verified (pty virtual screen): welcome / notice / help /
  seat-choice / closing frames all full-bleed with every state line
  inside (checked at 100×34, 80×24, 50×15, 44×18, 44×24, 40×12);
  board frames header-only top border with the west label in row 1
  (100×34, 60×20, incl. the error-flash frame). Full matches (seed
  42): 80×24, 100×34, 110×30, 120×40 → wall block on all 316 board
  frames, 0 overflows; 60×20 and 44×24 → graceful degradation, 0
  overflows; live resize 50×15 → 110×30 → 60×20 → 44×18 → 100×34
  → all correct frames, 0 overflows; emoji + english schemes: block
  on every board frame.
- Full bar green: build, tests (7 groups), clippy 0 (both feature
  modes), fmt, doc 0.
- Client-side files only (`examples/repl/tui.rs`); no src/, wire,
  serde, event, or engine behavior changes.

## 2026-12-06 — Hand-result frame (reveal every hand; the winner in the center)

The user asked for a winning-hand readout: after a hand is won, show
everyone's concealed hand, with the winning hand highlighted in the
center. It generalizes to every terminal outcome (win / false win /
draw), since the pause after a draw is the natural place to see the
board as it stood.

- **`Repl::draw_result_frame`** — the new terminal-pause frame,
  replacing the classic card-table terminal frame (which only
  revealed the winner's river as chips). The whole block — outcome
  line, all four seat blocks, the transfers line — must fit in h-3
  rows (top border, bottom border, prompt row); if it does not, the
  classic frame is drawn instead (it is still a correct terminal
  frame, just less informative). `terminal_pause` now takes the
  `Outcome`.
- **`Repl::result_cells`** — content, in seat order: a colored
  outcome line (red `★ X WINS — N faan (items) — P points`; yellow
  `✗ X declared a FALSE WIN (no winning shape, or below the
  minimum faan)`; dim `— draw — the wall ran out, no score
  change`), then each seat's block (label + concealed hand +
  melds) — non-winners first, the (false) winner(s) LAST so the
  winning hand lands in the lower-middle of the frame — then the
  transfers/penalty line (a `FalseWin` adds the "replayed on the
  same wall" note, FR-M4). Two tiers, chosen by the same fit-first
  logic as the card table: the RICH tier renders the winner's hand
  as board tiles (the centerpiece) with the others in compact
  codes; the COMPACT tier uses compact codes for everyone (still
  every hand, still readable).
- **Public/private boundary:** the winner's hand + melds come from
  the public terminal reveal (`obs.winner_hands`, `RevealedHand` —
  what the wire carries to every seat); the non-winners' hands come
  from `engine.state()` — a local-REPL convenience, since a
  networked client would never see other concealed hands.
- **`Repl::seat_label` takes `Points` explicitly** instead of
  reading `obs.scores`: the observation at pause time still carries
  the hand's ENTERING scores (the match layer records the outcome
  only after the pause), while the result frame shows the
  POST-HAND scores (entering + the hand's transfers — exactly what
  `Match::record` applies). The card table passes the entering
  scores, so on-screen behavior there is unchanged.
- **`Repl::header_border`** — the top-border-with-hand-header
  builder, factored out of the card-table pass; both frames draw
  the same `┌…hand N · round W · dealer D…┐`.
- Verified (pty virtual screen, full match, seed 12 — hand 1 a
  nine-fan win by East with 16 following draws): 100×34 → winner
  hand as 14 centered board tiles, 0 overflows, 17 result frames;
  60×20 → compact tier (14 board tiles don't fit 60 columns),
  0 overflows; 44×24 → rich tier fits exactly (22/22 inner rows),
  post-hand scores in the labels (winner 768, payers −256),
  0 overflows. Full bar green with `repl-ui`: build, tests (7
  groups), clippy 0 (both feature modes), fmt, doc 0.
- Client-side file only (`examples/repl/tui.rs` + the design note);
  no src/, wire, serde, event, or engine behavior changes.

## 2026-12-06 (cont.) — Result frame: every hand as board tiles

Follow-up on the hand-result frame: the user liked the frame and
asked for the non-winners' hands to carry the bordered board-tile
rendering too ("border each tile like the player hand"), not just
the winner's.

- **`ResultTier`** replaces the two-tier `rich: bool`: a
  richest-first fit ladder — `All` (every hand as bordered board
  tiles, like the hand row on the card table), `Winner` (only the
  winner's hand as board tiles — the previous rich tier), `Codes`
  (every hand in compact codes — the previous compact tier).
  `draw_result_frame` tries them in order; the classic terminal
  frame is still the last resort.
- `result_cells` takes the tier; the per-seat `block` renders
  board tiles for every seat in `All`, for the winner only in
  `Winner` (and the false-winner's block, which rides
  `obs.winner_hands`), and never in `Codes`.
- Verified (pty, seed 12): 100×34 → `All` on every result frame
  (all four hands bordered, 0 overflows); 80×24 → `Winner` on the
  win frame (the `All` block needs 22 of 21 rows with the wrapped
  two-line result) but `All` on the meld-free draw frames; 60×20 →
  `Codes`; 44×24 → `Winner`, fitting exactly. 17 result frames
  each, 0 overflows, all exits 0. Full bar green with `repl-ui`.
- Client-side file only (`examples/repl/tui.rs` + this note); no
  engine/wire/serde changes.

## 2026-12-06 (cont.) — Tenpai readout (the waits, between turns)

The human's one-tile-from-win state was invisible: `Engine::tenpai`
was unused by the TUI. Now the waits surface as a green note line in
the bottom band, exactly when the human is between turns.

- Placement: `draw_select_frame` computes `engine.tenpai(viewer)` on
  every draw. The engine's query is defined only for the 13-tile
  state (a 14-tile in-turn seat returns `[]`), so the line appears
  only in the between-turns frame — the claims phase, where the
  13-tile hand is shown — and never in the in-turn selector frame
  (14 tiles). This matters because the TUI is synchronous: the human
  only sees a fresh frame at their own prompt, so the claims phase is
  the one between-turns moment that is on screen — and it is exactly
  the decision moment (claim, or pass and keep the wait).
- Rendering: non-empty waits render as `tenpai — waits 5p 8s`, green
  + bold label, the wait tiles scheme-aware via `feed_tile` (box /
  english `Gd`, emoji `🀅`) and wrapped with `wrap_cells`. Empty waits
  render nothing (no "not tenpai" noise on every turn). It is the
  tsumo-wait readout, house-rule-aware (the engine's minimum-faan
  tsumo pipeline), reused verbatim — no engine change.
- Degrade, don't fail: the line's height is added to the action-area
  budget before the card table is fit; if that extra row pushes the
  table past its fit, the readout is dropped and the table retried at
  the base height, so a tight window never gets a spurious resize
  notice because of the line.
- Verified (pty, seeds 46 + 34 — claims prompts where East is one
  tile out): `tenpai — waits Gd` (seed 46, hand 1) and `tenpai —
  waits Rd` (seed 34, hand 5, where West's discard IS the wait and
  `[win]` is offered on the same frame). box / emoji (`🀅`) / english
  (`Gd`) all correct; 0 overflows at 100×34 / 80×24 / 60×20 / 44×24;
  at 44×18 / 50×16 the card table itself doesn't fit so the frame is
  the pre-existing resize notice (no overflow). Full bar green:
  build, 7 test groups, clippy 0 both feature modes, fmt, doc.
- Client-side file only (`examples/repl/tui.rs` + this note); no
  engine/wire/serde changes.

## 2026-12-06 (cont.) — Claim flash (highlight the discard + pulse the prompt)

The two pieces of "reacting to the table" that were still missing:
when a claim window opens, the discard under consideration should stand
out, and the prompt should grab attention. Both are presentation-only
and driven purely by public state — `obs.current_discard` (set only
while a claim window is open), `obs.my_claims` (non-empty only when
the human actually has a prompt), and the phase. No engine, wire, or
scoring change.

**Highlight.** The middle zone already renders the live discard (the
`last` slot, which prefers `current_discard`). It now takes an
`emphasize` flag: when a claim is open, the "· discards" verb and the
tile render bright red. `tiles::board_tile` was generalized to
`board_tile_em(kind, scheme, emphasis)` with a new `Emphasis::Claim`
variant — red bold border + code in the box scheme, red bold for emoji
/ english — and the `Line` variant recolors its feed tile. With no
claim open the zone is exactly as before (plain tile, dim verb).

**Flash.** A claim/rob prompt pulses its note between bold and dim on
a 500 ms cycle. The event loop was blocking (`wait_key` on
`event::read`), so a new `wait_key_timed` (crossterm `event::poll`) was
added; `selector_loop` uses it while flashing, toggling a `claim_flash`
phase on each timeout and redrawing. The flash is enabled only when a
prompt is shown (`my_claims` non-empty) **and** the hand is not the
in-turn selector — so the in-turn discard selection (where you're
deliberating) stays still, and the pulse is reserved for the moment
that needs a decision.

**Verified.** pty, seed 46, holding at a settled claims prompt: the
note alternates bold/dim (clean 500 ms pulse) and the discard renders
bright red; the in-turn frame does not pulse (no dim SGR); box / emoji
/ english all correct; 0 overflows at 100×34 / 60×20 / 44×24. Full bar
green: build, 7 test groups, clippy 0 both feature modes, fmt, doc.

- Client-side only (`examples/repl/tui.rs` + `tiles.rs` + this note);
  no engine/wire/serde changes.

## Failure log (continued — 2026-12-07)

- 23:48 `Context size has been exceeded` — **not this session's fault**: the rejected
  tasks (379642/379645, slot 3) were another client's cold ~134K prompt. The unified KV
  pool (199,680, kv_unified) was already holding ~135K (this session) + ~129K (slot 1,
  a second pi session) of cached state, so the pool could not fit the new prompt:
  `decode: failed to find a memory slot for batch of size 2048/1024/512` then the
  context-exceeded error. Our own turns all completed (last one released at 138,754).
  Diagnostic signature: `failed to find a memory slot for batch` = shared-pool
  exhaustion under concurrent large sessions; pi's per-session 150.5K compaction trigger
  cannot see the other sessions' footprint. Recovery: competing slots released; no
  restart needed. Rule: two ~130K pi sessions do not fit one 200K pool at the same
  time.

## Architecture correction — the `llama-server` user unit is a ROUTER (2026-12-07)

`systemctl --user cat llama-server` → pid on port 9931 = a **per-model router**:
it spawns one worker `llama-server` per model on demand (`load: spawning server
instance with name=... on port <N>`) and unloads idle ones
(`unload: stopping model instance ... exited with status 0` — one instance lived
22s). The Qwen worker (port 34039, pid 19304 at last check) loaded with
`n_ctx_slot = 151,040, kv_unified = 'true'` — **smaller than the nominal 199,680
window pi uses for its 150,528 compaction trigger**, because the pool is sized
from free RAM at spawn time (17:31 load got 206,592; 18:31 load got 151,040).

Consequence: pi's trigger (per-session, vs nominal window) can be *past due*
while the live pool is already smaller than our prompt. Our last prompt was
151,483 tokens > the 151,040 pool → the next turn risks a hard
`Context size has been exceeded`, and even a compaction request (≈ full
conversation) would not fit that pool. Remedy: `systemctl --user restart
llama-server` (flushes stale slot state; the router re-spawns the model with a
fresh pool sized from current free RAM — 111 GiB available at the time of
writing, so expect ~200K+). Cost: model reload + ~1 min one-time prompt
re-eval. Check the live pool after any restart:
`curl -s localhost:<worker-port>/slots | python3 -m json.tool` (port from
`ss -tlnp | grep llama`).
