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

- Current task: Epic 2 (scoring core) — starting. Epic 1 CLOSED
  (APPROVED, cycle 2; see verdict history).
  - Epic 1 state: closed.
    * Pass A: T1.1.1 tile (9b2dd3f), T1.2.1 wall (2b8ef45), T1.3.1 hand
      (e2086b4). Pass B: T1.3.2 meld (9f8b10f), T1.3.3 rules (b470a46).
    * Design sync (b530310): OneLimitHand /3-split exactness — validate()
      rule 5 (base % 12 == 0); Q9–Q11 registered.
    * Cycle 1: domain APPROVED (3 nitpicks), principal NOT APPROVED
      (1 blocking: kind_index debug_assert silently aliased ranks in
      release). Fix 1e10ccc (assert! + should_panic regression test,
      56 tests). Cycle 2: principal APPROVED (scoped fix re-review;
      domain verdict stands — the fix changes no domain facts).
    * Nitpicks closed by orchestrator in caac29f (doc rationale fixes:
      fan_cap ≤ 13, OneLimitHand Full-spicy scoping ×3 + tasks.md T2.3.2,
      base-4 edge note → tasks.md T2.3.1).
  - infra note: the earlier "Context size has been exceeded" subagent
    failures were KV-cache pool exhaustion on the local llama.cpp server
    (shared 165632-token pool; a bloated parent session + subagents
    overflowed it) — not brief size. Mitigations in place: compaction
    reserveTokens=49152 for the llama model in ~/.pi/agent/settings.json
    (new sessions only), subagents run SEQUENTIALLY, lean briefs.
- Open questions (from the architecture proposal, `docs/architecture.md` §16):
  - [Q1] (architecture, orchestrator, —) Which published HK fan table is canonical? Context: published tables differ (seven pairs standard or not; nine gates; all-flowers 2 faan vs 1 each; HKMA 10-faan cap vs 13). Assumption: the Wikipedia "Hong Kong mahjong scoring rules" table as written in architecture.md §9, HKMA differences behind Ruleset flags (seven pairs on, cap 13).
  - [Q2] (architecture, orchestrator, —) Dead wall size for a 144-tile wall? Context: 14 is the common convention; some tables use 13+1. Assumption: 14, configurable via `Ruleset::dead_wall`.
  - [Q3] (architecture, orchestrator, —) Dice and seat-draw ritual in v1? Context: physical setup ritual, not game logic. Assumption: `begin_hand` accepts dealer + pre-ordered wall; optional seeded `dice` utility later.
  - [Q4] (architecture, orchestrator, —) Liability (包牌) scope? Context: HKMA covers great dragons + twelve-tile; home tables often extend to great winds, all honors, full flush. Assumption: HKMA set on, extensions off, all behind flags.
  - [Q5] (architecture, orchestrator, —) Seven pairs and kongs? Context: some seven-pairs tables disallow kongs in the hand. Assumption: kongs allowed, configurable.
  - [Q6] (architecture, orchestrator, —) Claims on the dealer's first discard? Context: some tables forbid them. Assumption: allowed, configurable flag.
  - [Q7] (architecture, orchestrator, —) 一炮多響 vs 截糊 default for multiple winners? Context: home tables vary. Assumption: multiple winners (一炮多響) on, configurable.
  - [Q8] (architecture, orchestrator, —) Great-dragons liability: which dragon pung counts as "last completed" when a concealed pung and a claimed pung exist? (Superseded context: folded into the FR-N2/A8 algorithm in tasks.md T2.3.2 — meld order = completion order, concealed pungs complete at win time. Kept open only if the domain expert disputes the algorithm in the E1/E2 review.)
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
- Settings in effect: QUESTION_BIAS=BALANCED, MAX_REVIEW_CYCLES=2

## Recently landed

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
