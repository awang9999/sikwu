# Project context — sikwu

Background for any human or agent working on this project. Facts about the
project and the domain; open items are marked **DECISION**.

## What sikwu is

- An open-source **Mahjong engine**, implemented in **Rust**.
- MIT-licensed. Copyright (c) 2026 Alexander Wang.
- **Current state: Epic 6 (final) complete.** All six epics are
  implemented and the verification bar is green end to end. Design
  documents: [`docs/architecture.md`](architecture.md) (high-level
  design), [`docs/requirements.md`](requirements.md) (FR-*/NFR-* with
  acceptance criteria AC-1–AC-10 and the §8 traceability table),
  [`docs/tasks.md`](tasks.md) (epics → stories → tasks, with per-task
  status notes).

## Toolchain

- Rust + cargo. Pinned (T0.1.1): rustc >= 1.85, edition 2024.
- Verification bar (every task): `cargo build`, `cargo test`,
  `cargo clippy --all-targets` (zero warnings), `cargo fmt --check`, and
  `cargo doc --no-deps` clean.
- Lint strictness — **FINAL (T6.2.2)**: exactly what `src/lib.rs`
  carries — `#![warn(missing_docs, clippy::all, clippy::perf,
  clippy::style, clippy::correctness)]` plus `#![deny(unsafe_code)]`.
  **Pedantic decision (recorded at T6.2.2):** `clippy::pedantic` was
  evaluated on the finished crate —
  `cargo clippy --all-targets -- -W clippy::pedantic` reports 373
  warnings. Decision: **not applied** — the warnings are not
  zero-cost (they are stylistic and touch the public-API surface, which
  is frozen and review-approved), and the spec allows pedantic only if
  zero-cost. The lint bar stays as pinned above.

## Domain glossary (general Mahjong, not project decisions)

- **Tile sets.** The standard Chinese set is 136 tiles: suits of dots
  (circles), bamboo, and characters, 1–9 with four of each (108), plus
  honors — four winds (E, S, W, N) and three dragons (red, green, white),
  four of each (28). Riichi-style sets add four flower tiles, one each.
- **Hands.** A player holds 13 tiles and draws a 14th on their turn. A
  standard winning hand is 4 sets (triples or sequences of suited tiles) +
  1 pair. Special winning hands exist outside that shape, e.g. seven pairs
  and thirteen orphans (one of each honor and terminal).
- **Game loop.** A wall is dealt out; players take turns drawing and
  discarding. Other players can claim a discarded tile for a pung (triple),
  kong (quad), or chow (sequence), which can affect turn order and scoring.
  The game ends when a player wins or the wall is exhausted.
- **Scoring is ruleset-specific.** Riichi (Japanese) uses yaku-based
  han/fan; Chinese variants use hand-based point counting; American (NMJL)
  has its own table. An "engine" that supports multiple rulesets must keep
  scoring pluggable, not hardcoded to one system.

## Design decisions

Resolutions from the architecture proposal
([`docs/architecture.md`](architecture.md), §2). Each is recorded here
because it is costly to reverse; new questions raised by the design live
in the open-questions register in `docs/orchestration_notes.md`.

1. **Ruleset — RESOLVED.** Hong Kong / Cantonese mahjong, full 144-tile set
   (136 playable tiles + 8 flower/season bonus tiles, one each). 3-faan
   minimum by default, faan-based scoring with spicy payout tables.
2. **Scope — RESOLVED.** Command-driven library engine for player clients:
   authoritative game state + command surface + per-seat observations +
   scoring. No AI, no transport in v1 (transport is a later thin wrapper
   crate over the same serde command/event types).
3. **Determinism — RESOLVED.** Injectable wall: `begin_hand` receives an
   ordered 144-tile wall; no RNG in the core crate. A game is a pure
   function of (ruleset, wall, command stream).
4. **Testing strategy — RESOLVED.** Golden fixtures under `testdata/`
   (seeded deal + scripted commands → expected events, faan, payouts),
   per-fan unit tests, invariant tests, determinism property test, fuzz.
5. **Crate layout — RESOLVED.** Single crate `sikwu` with module boundaries
   (`tile`, `wall`, `hand`, `claims`, `scoring`, …). A workspace split only
   when a transport crate or second ruleset appears.

**DECISION (open):** which published fan table is canonical — see
open questions Q1–Q8 in `docs/orchestration_notes.md` (the design
proceeds under assumptions A1–A8 in `docs/requirements.md` §6).
