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
  registered above (Q1–Q7). Answer them before non-trivial implementation
  starts, and record resolutions in `docs/project_context.md` when they land.

## Loop state

The orchestrator updates this section at every checkpoint — task start,
question batch, each verdict, pause, completion — and a fresh orchestrator
session reads it first. "Open questions" is the single register the human
answers from.

- Current task: PAUSED (machine shutdown requested by human).
  - Epic 1 state on resume:
    * Pass A DONE + verified green: T1.1.1 tile (9b2dd3f), T1.2.1 wall
      (2b8ef45), T1.3.1 hand (e2086b4). 34 tests, clippy 0, fmt clean.
      No questions escalated; local assumptions recorded in pass A report.
    * Pass B (T1.3.2 meld + T1.3.3 rules): subagent impl-E1b-meld-rules was
      interrupted at shutdown with NO files landed (working tree clean).
      A late completion/failure message from it may still arrive — ignore
      unless it reports commits, in which case re-check `git log` first.
    * On resume: re-run pass B with the same brief (meld + rules, 2 commits),
      then run the ONE review cycle over the whole Epic 1 range with BOTH
      the principal reviewer and the Mahjong Domain Expert (tiles/hand/rules
      surface) — see the brief already prepared in this session.
  - note: first impl attempt died at spawn (context size) — keep briefs lean
- Open questions (from the architecture proposal, `docs/architecture.md` §16):
  - [Q1] (architecture, orchestrator, —) Which published HK fan table is canonical? Context: published tables differ (seven pairs standard or not; nine gates; all-flowers 2 faan vs 1 each; HKMA 10-faan cap vs 13). Assumption: the Wikipedia "Hong Kong mahjong scoring rules" table as written in architecture.md §9, HKMA differences behind Ruleset flags (seven pairs on, cap 13).
  - [Q2] (architecture, orchestrator, —) Dead wall size for a 144-tile wall? Context: 14 is the common convention; some tables use 13+1. Assumption: 14, configurable via `Ruleset::dead_wall`.
  - [Q3] (architecture, orchestrator, —) Dice and seat-draw ritual in v1? Context: physical setup ritual, not game logic. Assumption: `begin_hand` accepts dealer + pre-ordered wall; optional seeded `dice` utility later.
  - [Q4] (architecture, orchestrator, —) Liability (包牌) scope? Context: HKMA covers great dragons + twelve-tile; home tables often extend to great winds, all honors, full flush. Assumption: HKMA set on, extensions off, all behind flags.
  - [Q5] (architecture, orchestrator, —) Seven pairs and kongs? Context: some seven-pairs tables disallow kongs in the hand. Assumption: kongs allowed, configurable.
  - [Q6] (architecture, orchestrator, —) Claims on the dealer's first discard? Context: some tables forbid them. Assumption: allowed, configurable flag.
  - [Q7] (architecture, orchestrator, —) 一炮多響 vs 截糊 default for multiple winners? Context: home tables vary. Assumption: multiple winners (一炮多響) on, configurable.
- Verdict history:
  - T0.1.1: APPROVED (cycle 1, principal only — no tiles/rules touched). 2
    nitpicks (crate-doc link, justfile bar completeness) closed by
    orchestrator in d01fe00; full bar re-run green.
- Settings in effect: QUESTION_BIAS=BALANCED, MAX_REVIEW_CYCLES=2

## Recently landed

- `docs/architecture.md` — high-level design for the Hong Kong (Cantonese)
  144-tile engine: state machine, command surface, observation API, fan /
  payout scoring, determinism, testing strategy, milestones M0–M6. Resolves
  decisions 1–5 in `project_context.md`; raises Q1–Q8 above.
- `docs/requirements.md` — requirements with stable FR-*/NFR-* IDs,
  assumptions A1–A8, system acceptance criteria AC-1–AC-10, and
  requirement→task traceability.
- `docs/tasks.md` — implementation breakdown: epics E0–E6, 26 tasks,
  conventions (tile names, fixture layout, quarter-point money math,
  invariants, staging notes), dependency order, per-task acceptance
  criteria and recorded task-level assumptions.

## Carry-over

- (none yet)
