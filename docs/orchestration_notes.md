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

- Current task: Epic 3 (engine: state, deal, turn loop) — starting.
  Epic 2 CLOSED (APPROVED: domain cycle 1 + principal cycle 2; see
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
    subagents overflow it) — not brief size. The pool was 165,632 tokens;
    on 2026-11-19 it was raised to ~202,496 with no speed loss (option B:
    models.ini `n-gpu-layers=50` + `cache-ram=-1` — 15 layers' KV spills
    to the 128 GB of system RAM; measured 63.3 → 64.4 tok/s; the
    configured 262,144 ctx still does not fit, unified-KV sizing caps at
    ~202k). Mitigations in place: compaction reserveTokens=49152 for the
    llama model in ~/.pi/agent/settings.json (NEW SESSIONS ONLY — a
    session started before the change keeps its old threshold and can
    bloat past the pool headroom), subagents run SEQUENTIALLY, lean
    briefs. Two more lessons: (1) FAILED subagent sessions keep holding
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

## Recently landed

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
