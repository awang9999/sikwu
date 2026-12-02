# sikwu tasks — implementation breakdown

Epics → stories → tasks for building the Hong Kong (Cantonese) mahjong
engine per `docs/requirements.md` (FR-*/NFR-* IDs) and
`docs/architecture.md`. Task order respects dependencies; each task is
one verifiable unit that a single implementer agent can take on cold.

## How an agent starts a task

1. **Read first, in order:** `docs/project_context.md`,
   `docs/requirements.md` (the FRs listed in the task), the relevant
   `docs/architecture.md` section(s) listed in the task,
   `docs/orchestration_notes.md` (loop state, assumptions in effect), and
   the task's persona doc (`docs/software_engineer_persona.md` to
   implement; reviewers read their own).
2. **Question policy** (`docs/agentic_loop.md`): critical forks — public
   API shape, data formats, ruleset semantics, new dependencies — are
   batched into the open-questions register with the stated assumption;
   local choices (naming, file layout, test placement) are assumed and
   recorded in the completion report.
3. **Definition of done:** all acceptance criteria of the task pass;
   verification bar green; commits are logical units (one per concern);
   a completion report lists changes, verification output, assumptions,
   and open questions.
4. **Verification bar (every task):** `cargo build` · `cargo test` ·
   `cargo clippy --all-targets` (zero warnings) · `cargo fmt --check`.

## Conventions (fixed here so agents don't re-decide)

- **Repo layout:** single crate at the repo root (`Cargo.toml`,
  `src/`, `tests/`, `testdata/`, `fuzz/` later). Edition 2024,
  `rust-version = "1.85"`, license MIT.
- **Tile names** (serde + fixture + Display): suits `1d`–`9d` (dots),
  `1s`–`9s` (bamboo), `1m`–`9m` (characters); winds `E`,`S`,`W`,`N`;
  dragons `Red`,`Green`,`White`; flowers `Spring`,`Summer`,`Autumn`,
  `Winter`,`Plum`,`Orchid`,`Chrysanthemum`,`Bamboo`. Case separates
  suits from winds (`s` ≠ `S`). Canonical `TileId` order: dots
  0–35 (rank-major, 4 copies), bamboo 36–71, characters 72–107, honors
  108–136 (E,S,W,N,Red,Green,White ×4), flowers 136–143 (Spring…Bamboo
  in the enum order). Pinned by a unit test; changing it is a breaking
  format decision (ask first).
- **Fixture layout:**
  - `testdata/scoring/<name>/` — `input.json` (`{concealed: [tile...],
    melds: [{kind, tile, source}], win: {source, seat_wind,
    round_wind, flowers: [flower...], concealed_kong_broke_menzen:
    bool}, ruleset: {...}}`) → `expected.json` (`{fans: [{name, faan}...],
    total_fan, points, transfers: [i64×4]}` (transfers in quarter
    points)).
  - `testdata/game/<name>/` — `meta.json` (`{ruleset, round_wind,
    dealer}`), `wall.json` (`[144 tile names]`), `commands.json`
    (`[command objects, serde names]`), `expected.json` (`{events:
    [...], terminal: {...}, final_scores: [...]}`; multi-hand fixtures
    use `hands: [ {commands, events, terminal}, ... ]` driven by
    `Match`).
  - Scoring fixtures start in M2; game fixtures start in M3; the JSON
    harness lands in M6/T6.1.1 (until then, fixtures are expressed as
    Rust unit/integration tests with the same JSON committed alongside
    for M6 reuse).
- **Money arithmetic:** `i64` quarter-points internally; a
  `Points(i64)` newtype with `to_json()` (f64, exact for .25 steps) and
  validation that all standard splits are exact.
- **Invariants** (debug, at every transition — FR-B2/FR-E2): tile
  conservation = 144 across wall+hands+rivers+melds+flowers; concealed
  hand size 13 (14 in-turn with a draw, or 14 in the winning terminal);
  exactly one in-turn seat outside terminal phases; wall pointers
  monotone.
- **Staging note:** `Command` is defined in full at T3.2.1; until M4 the
  discard transition skips `ClaimsOpen` (claims are structurally absent,
  not disabled by a flag). M4 flips the transition — no command/serde
  shape changes.

---

## Epic 0 — Bootstrap

*No dependencies.*

### T0.1.1 — Crate scaffolding and lint bar
**Refs:** NFR-6. **Scope:** `Cargo.toml` (name `sikwu`, edition 2024,
rust-version 1.85, v0.1.0, MIT, description + repo URL), `src/lib.rs`
(crate doc: one-paragraph overview + link to `docs/architecture.md`),
lints `#![warn(missing_docs, clippy::all, clippy::perf, clippy::style,
clippy::correctness)]`, `#![deny(unsafe_code)]`; optionally a `justfile`
with `check = build + test + clippy --all-targets + fmt --check`.
**Out of scope:** any domain code; any dependencies (added by the task
that uses them: `serde` in T1.3.3 (if the derive lands there),
`thiserror` in T3.2.1, `serde_json` in T6.1.1).
**Acceptance:** all four verification commands pass on the empty crate;
`cargo doc --no-deps` clean.
**Assumption (record it):** the exact lint groups; the human can veto in
review — this is what gets pinned in `docs/project_context.md` next.
**Docs touch:** pin the toolchain + lint groups in
`docs/project_context.md` (Toolchain section) and
`docs/orchestration_notes.md` (verification bar line).

---

## Epic 1 — Foundations: tiles, wall, hand, rules

*Depends on E0.*

### Story 1.1 — Tile model

#### T1.1.1 — `tile` module (FR-T1, FR-T2)
**Refs:** architecture §4. **Scope:** `src/tile.rs`: `Suit`, `Honor`,
`Flower`, `TileKind` (42 variants-kinds: `Suited(Suit, u8 1..9)`,
`Honor(Honor)`, `Flower(Flower)`), `TileId(u16)` with `TileId::kind()`,
`TileKind::copies()` (4 | 1), `TileKind::all() -> [TileKind; 42]`,
`TileId::all() -> [TileId; 144]` in the canonical order (see
Conventions), `Display`/`FromStr` for `TileKind` with the fixture names.
**Acceptance (tests):** 144 unique `TileId`s; kind multiplicities
34×4 + 8×1; `TileId::all` ↔ `TileKind` bijection; name parse/format
round-trip for all 42 kinds; rank bounds (1–9 only — 0 and 10 rejected).
**Verification:** standard bar.

### Story 1.2 — Wall

#### T1.2.1 — `wall` module (FR-W1–W4)
**Scope:** `src/wall.rs`: `Wall::new([TileId; 144], dead: usize)
-> Result<Wall, InvalidWall>` (rejects non-permutations of the 144
canonical IDs and `dead ≥ 144`; `dead = 0` allowed and documented),
`draw_head() -> Result<TileId, WallExhausted>`, `draw_tail() ->
Result<TileId, WallExhausted>` (head advances `0 → 144−dead`; tail
retreats `143 → dead`; streams never cross), `live_remaining()`,
`dead_remaining()`, `is_exhausted()`.
**Acceptance (tests):** exact draw order for a labeled wall; exhaustion
at the exact boundary (the 130th head draw with dead=14 succeeds, the
131st fails; last tail draw is index 14); interleaved head/tail draws
consume 144 distinct tiles total; invalid construction cases.
**Verification:** standard bar.

### Story 1.3 — Hand, meld, rules

#### T1.3.1 — `hand` module
**Scope:** `src/hand.rs`: `Seat` enum (`E,S,W,N`, also the player index;
lives here as a domain primitive — document why) plus `Hand` =
`[u8; 34]` multiset over non-flower kinds: `new()`,
`add(TileKind) -> Result` (flower → `Err` — structural invariant),
`remove(TileKind) -> Result` (underflow → `Err`), `get`, `len`,
`iter()` (kind + count), `is_empty`. 13/14 size checks live in the
engine (E3), documented here as out of scope for `Hand`.
**Acceptance (tests):** add/remove/counts; double-remove errors;
flower rejection; `iter` reconstruction equals the original multiset.

#### T1.3.2 — `meld` module
**Scope:** `src/meld.rs`: `MeldKind { Chow([TileKind; 3]), Pung, Kong {
concealed: bool } }`, `Meld { kind: MeldKind, tile: TileKind, source:
Option<Seat> }` (`source` = seat that discarded the claimed tile; `None`
for self-declared). Provenance + completion order (the `Vec<Meld>` order
in state) are what liability (FR-N2) and concealed-hand checks need.
**Acceptance (tests):** chow validation helper `MeldKind::Chow` must be
three ascending same-suit tiles (constructor `Chow::try_new` + tests for
wrapping 8-9-1 and suit-mix rejections).

#### T1.3.3 — `rules` module (FR-R1)
**Scope:** `src/rules.rs`: `Ruleset` with every FR-R1 field and the
documented defaults (the table in FR-R1 is the spec), `Default`, and
`validate() -> Result<(), InvalidRuleset>` (`min_fan ≤ fan_cap`,
`fan_cap ≤ 13`, `base_points_3_fan > 0` and `% 4 == 0` (exact-split
requirement — see Conventions), `false_win_penalty == OneLimitHand`
⇒ `base_points_3_fan % 12 == 0` (the /3 penalty split must be exact —
the cap is base × 2^k and 2^k is never divisible by 3),
`dead_wall < 144`). Add `serde`
dependency now (used by `Ruleset` later in T6.1.1 — or add the derive in
T6.1.1; implementer's choice, record it).
**Acceptance (tests):** `Default` equals the FR-R1 table exactly (one
assertion per field, with a comment citing the FR); each validation
failure case.

---

## Epic 2 — Scoring core (pure functions)

*Depends on E1. No engine dependency — the biggest rules-risk area; the
Mahjong Domain Expert reviews this epic against the reference tables
(assumption A1).*

### Story 2.1 — Decomposition (FR-V1, FR-V6)

#### T2.1.1 — Standard 4-sets+pair decomposition
**Scope:** `src/scoring/mod.rs` (module + shared types: `CompletedHand {
concealed: Hand, melds: Vec<Meld> }` — invariant: concealed tile count =
14 − 3×(#melds). (A completed hand with k kong melds holds 14 + k
physical tiles — the kong's fourth tile is the replacement draw or the
robbed tile, outside the canonical 14 — so concealed = 14 + k − 3×
(#chow + #pung) − 4×(#kong) = 14 − 3×(#melds).); `src/scoring/decompose.rs`:
`decompose_standard(&CompletedHand) -> Vec<Decomposition>` where
`Decomposition { sets: Vec<SetShape>, pair: TileKind }`, `SetShape {
Chow(TileKind /*start*/), Pung(TileKind), Kong(TileKind) }`; melds are
fixed sets, the concealed part must form `4 − melds.len()` sets + pair.
Recursive backtracking over the sorted 34-kind multiset (start at first
non-zero kind; pair / chow / pung branches).
**Acceptance (tests):** a plain all-chows hand decomposes; a hand with
exactly two distinct decompositions returns both (construct one, e.g.
around `234m 456m 567m` overlaps); a hand with two kong melds
(concealed part = 8 tiles = 2 sets + pair); non-winning 14-tile hands
→ empty; a 13-tile input is rejected at the `CompletedHand` boundary
(constructor or doc'd precondition + test).
**Performance note:** must be microsecond-scale (NFR-5); trivially met,
but add a sanity benchmark later in T6.2.1 if cheap.

#### T2.1.2 — Special shapes (FR-V1)
**Scope:** `decompose_special(&CompletedHand) -> Vec<SpecialShape>`:
- `SevenPairs`: no melds, 14 concealed tiles forming 7 pairs; a
  quadruple counts as two pairs (FR-S7 — Cantonese convention).
- `ThirteenOrphans`: no melds, all 13 terminal/honor kinds present, one
  duplicated.
- `NineGates`: no melds, one suit, counts ⊇ `1112345678999` with the
  14th tile in that suit.
- `FourKongs`: four kong melds + a 2-tile concealed pair.
**Acceptance (tests):** one positive and one near-miss negative per
shape (e.g. nine gates with a 10th-of-suit missing tile → empty;
thirteen orphans with a middle tile → empty; seven pairs with a quad —
positive).

### Story 2.2 — Fan table (FR-S1, FR-S2)

#### T2.2.1 — Fan data model, context, hand-shape fan
**Scope:** `src/scoring/fans.rs`:
- `WinSource { Tsumo, Ron { dealer_in: Seat, via_rob_kong: bool } }` and
  the winning-condition flags struct `WinFlags { last_tile: bool
  /*last live-wall draw or final discard*/, on_kong_replacement: bool,
  on_kong_replacement_of_kong: bool /*double-kong, 8 faan*/,
  on_flower_replacement: bool /*counts as on_kong_replacement per the
  reference table*/, heavenly: bool, earthly: bool, robbed_kong: bool }`
  (engine fills these later in E3/E4; scoring treats them as data).
- `FaanContext { hand: &CompletedHand, best: &Decomposition (or
  SpecialShape), seat_wind: Honor, round_wind: Honor,
  flowers: &[Flower], source: WinSource, flags: WinFlags,
  concealed_kong_broke_menzen: bool }`.
- `FanName` (one variant per fan, stable strings for fixtures),
  `FanCategory { Hand, WindDragon, Flower, WinCondition }`,
  `FanDef { name, value: u8, category, excludes: &[FanName], pred:
  fn(&FaanContext) -> bool }`, `FAN_TABLE: &[FanDef]` — this task adds
  the *hand-shape* entries (all chows 1; all pungs 3; mixed one suit 3;
  full flush 7; mixed orphans 1; small dragons 5; great dragons 8; small
  winds 6; seven pairs 4; and the limit hands: all honors 10, four
  concealed pungs 10, all orphans 10, nine gates 10, great winds 13,
  four kongs 13, thirteen orphans 13).
- `collect_fans(&FaanContext) -> Vec<(FanName, u8)>` implementing
  FR-S2 exclusions and the limit-hand formula: if any limit pattern
  matched, hand contribution = the highest limit value (other hand
  patterns excluded), and the total counts **Hand + WinCondition
  only** (no WindDragon/Flower); otherwise all categories stack.
**Acceptance (tests):** one positive per fan (concrete `CompletedHand`
+ expected fan list — these are the domain-review fixtures) plus: full
flush hand does NOT also score mixed one suit; great dragons scores 8
(not 8+3); small dragons scores 5 (not 5+2); limit + limit overlap
takes the highest (e.g. thirteen orphans hand that is also all
honors → 13, not 13+10); four-concealed-pungs is recognized via kong
melds with `concealed: true`.
**Domain review gate:** the domain expert verifies each predicate
against the reference table (A1) before this task is considered done.

#### T2.2.2 — Wind/dragon and flower fan
**Scope:** extend `FAN_TABLE`: seat wind 1; prevailing wind 1 (a wind
that is both is naturally 2 — two 1-fan entries; do not invent a
2-fan entry — document); dragon pungs `Red/Green/White` 1 each. Flower
entries: no flowers 1 (winner exposed zero); own-wind flower 1 (正花:
flower number == seat wind number; spring=1, summer=2, autumn=3,
winter=4; plum=1, orchid=2, chrysanthemum=3, bamboo=4 — document the
numbering); own-wind season 1; all four flowers 2; all four seasons 2
(each excludes the own-wind variants per FR-S1).
**Acceptance (tests):** one per fan; the double-wind hand (seat ==
round) scores 2 from winds; all-flowers hand does not also score the
own-wind flower entries.

#### T2.2.3 — Winning-condition fan, total, cap, minimum (FR-S2–S4, FR-V2/V3/V4)
**Scope:** extend `FAN_TABLE`: self-draw 1; concealed hand (門前清) 1 —
not awarded for inherently concealed shapes (seven pairs, thirteen
orphans, nine gates, four kongs / four-concealed-pungs — per the
reference table's note); rob the kong 1; last catch 1; win on kong 1
(implies self-draw: both entries listed); win by double-kong 8 (implies
self-draw); heavenly hand 13; earthly hand 13 (the two are limit
entries — they route through the limit formula).
Then `total_fan(&FaanContext) -> FaanTotal { items: Vec<(FanName,u8)>,
raw: u8, total: u8 /*after exclusions + limit formula*/, capped: bool }`
applying `fan_cap`, and `meets_minimum(&FaanContext, &Ruleset) -> bool`.
**Acceptance (tests):** formula matrix — heavenly tsumo = min(13, 13+1)
= 13; great dragons tsumo = 8+1 = 9 (not 8, not 9+dragon pungs); cap 10
clamps a 13-faan hand; cap 13 does not; a 2-faan hand fails `min_fan=3`
and passes `min_fan=2`; 0-faan hand passes only `min_fan=0` (chicken).

### Story 2.3 — Payout and penalties (FR-S4–S6, FR-N1/N2)

#### T2.3.1 — Spicy tables and payout distribution
**Scope:** `src/scoring/payout.rs`:
`spicy_points(fan: u8, Spicy) -> i32` with the two tables pinned in
tests (full: 1,2,4,8,…,8192; half: 1,2,4,8,16,24,32,48,64,96,128,192,
256,384); `payout(winner: Seat, total_fan: u8, &Ruleset, &WinSource) ->
Result<Payout, PayoutError>` with `Payout { points: Points /*quarter
units*/, transfers: [Points; 4] /*absolute seats*/ }` per
FR-S5 (DiscarderAll / DiscarderHalf / tsumo split); `apply_liability
(&mut Payout, liable: Option<Seat>)` (tsumo only: liable seat pays the
full amount in place of the three-way split).
**Acceptance (tests):** the Wikipedia worked example exactly — 3 faan,
base 8, ron, DiscarderAll → +8/−8/0/0; same hand tsumo → +12/−4/−4/−4;
a 2-fan hand (min_fan=1, base 8 — stake 4 points) under DiscarderHalf →
discarder −2.0, the other two −1.0 each (quarter units −8/−4/−4,
exact);
zero-sum asserted
across the full matrix (fan 0–13 × both spicy × both payer modes ×
both base stakes 8/16).
**Note (E1 review, rule 4 admits base 4):** base 4 + `DiscarderHalf`
+ `min_fan = 0` admits a 0-fan hand whose quarter split is inexact
(4/8 = 0.5 quarter-points) — the matrix above covers only bases 8/16.
DECIDED (pass D, `0be7c19`): reject the combination at the payout
boundary — `payout()` returns `PayoutError::InexactSplit` for the
inexact base-≡4(mod 8) 0-fan × DiscarderHalf case (and any
unvalidated base); rule 4 stays the table-independent guard. No
rounding anywhere.

#### T2.3.2 — Penalties and liability (FR-N1, FR-N2)
**Scope:** `src/scoring/penalties.rs`: `false_win_penalty(&Ruleset) ->
[Points; 4]` (PayCapToAll: offender −3×cap_points, others +cap_points;
OneLimitHand: −cap_points from the offender split evenly across the
other three — exact by construction: `Ruleset::validate` rule 5
requires base % 12 == 0 for this penalty, so the Full-spicy cap,
base × 2^(fan_cap−3), is divisible by 3; rule 5 is a table-independent
guard, conservatively over-restrictive for Half spicy with an odd
fan_cap — see the rule 5 doc in `src/rules.rs` and Q10);
`liability(&FaanContext, &Ruleset) -> Option<Seat>` implementing the
FR-N2/A8 algorithm: great dragons — the winner's last-completed dragon
pung (meld order = completion order; concealed pungs complete at win
time); if it was claimed (`source: Some(discarder)`) and the win is
tsumo → `Some(discarder)`, else `None`; twelve-tile — full-flush
tsumo, last-completed same-suit set exposed with a source → that
discarder; pattern enablement from `Ruleset::liability` (default:
GreatDragons + TwelveTile; GreatWinds/AllHonors/FullFlush off).
**Acceptance (tests):** scripted scenarios — great dragons with the
third dragon pung claimed from seat W's discard → W liable; great
dragons all-concealed → None; twelve-tile with the 4th set exposed
(claimed from S) → S liable; the same hand with the 4th set concealed →
None; false-win penalty values under both `FalseWin` modes; a ron win
never applies liability.

**Epic 2 exit:** `testdata/scoring/` holds at least: the 3-fan
self-drawn worked example, a great-dragons tsumo (9 faan), a limit hand
at cap 10, a full-flush tsumo with twelve-tile liability, a seven-pairs
hand, a no-flowers/own-flower pair.

---

## Epic 3 — Engine: state, deal, turn loop

*Depends on E1 + E2 (tsumo validation). T3.1.1 depends only on E1 and
may run in parallel with Epic 2.*

### Story 3.1 — Deal

#### T3.1.1 — Deal + flower passes (FR-D1–D3)
**Scope:** `src/deal.rs`: `deal(wall: &mut Wall, dealer: Seat) ->
DealResult { hands: [Hand; 4], flowers: [Vec<Flower>; 4] }` — three
rounds of four-tile packets from the head (48), then the 5-tile jump
block (dealer 1st & 5th; S/W/N the 2nd/3rd/4th — see
architecture §5); then flower passes per FR-D2 (seat order from the
dealer; each exposed flower → tail replacement; a replacement that is a
flower stays in the hand for the next pass; repeat until no flowers
remain — bounded by 8 passes, assert). Document: during passes a
replacement-flower is transiently "in hand"; the flower invariant is
checked at the phase boundary (end of deal), not mid-pass.
**Acceptance (tests):** a labeled wall → exact per-seat hands (hand-
computed fixture); dealer 14 / others 13; a second-pass scenario (craft
a wall where the dealer's replacement is a flower and another seat's
first-pass replacement is also a flower — assert the dealer's second
pass happens after everyone's first); conservation: hands + flowers +
wall = 144; no flower in any hand afterwards.

### Story 3.2 — Engine core

#### T3.2.1 — `GameState`, `Phase`, `Engine` skeleton, `Observation` (FR-B1–B4, FR-L5, FR-E1)
**Scope:** `src/state.rs` (fields per FR-B1, incl. `seq: u64`, `lap: u8`,
`passed_wins: [BTreeSet<TileKind>; 4]`, `pending_last_discard: bool`,
`first_dealer_discard_seen: bool`, `last_draw: Option<(Seat, TurnSource)>`),
`src/phase.rs`: `Phase { InTurn { seat, source: TurnSource { Deal, Head,
Tail, Claim } }, Terminal(Outcome) }` (ClaimsOpen/RobKongClaims land in
M4 — the enum variants are added then; document), `src/command.rs`:
the full `Command` enum (all seven commands, FR-C1–C7) with serde
later; `src/engine.rs`: `Engine::begin_hand(HandSetup) ->
Result<Vec<Event>, InvalidSetup>` (validates rules + wall, deals,
flowers, `InTurn { dealer, Deal }`), `apply(Command) ->
Result<Vec<Event>, CommandError>`, `observe(seat) -> Observation` (per
architecture §11, with `MeldView` opacity — no melds exist yet),
`state() -> &GameState`. `Event` enum per architecture §6/§11
visibility rules (private draws announced tile-less). `CommandError`
via `thiserror` (add dependency).
Invariants: `debug_assert_invariants()` at the end of every transition
(tiles, hand sizes, single in-turn, wall monotone) + a unit test that
trips each one on a crafted corrupt `GameState` (FR-E2).
**Acceptance (tests):** begin_hand on a labeled wall matches T3.1.1
hands; `observe` per seat — the information-hiding test (craft a state
with distinct hands; each serialized observation contains only its own
hand's kinds); illegal commands (wrong phase, wrong seat, tile not in
hand, `Kong`/`Win` claims with no claim phase → `WrongPhase`) leave
state byte-identical (snapshot before/after).
**Staging:** claim commands are `WrongPhase` for now (no claim phase
exists yet); discard goes straight to the next turn (T3.2.2).

#### T3.2.2 — Discard → draw loop, no-claim fast path (FR-L1–L4)
**Scope:** complete the discard transition: river append;
`pending_last_discard` when `live_remaining == 0`; auto-advance: next
seat draws from the head (loop: flower → expose + tail draw + continue;
head exhausted before a non-flower draw → `Terminal::Draw`);
`TurnSource::Head`; `seq++`; lap increments when the turn returns to
the dealer; `passed_wins` cleared on lap increment. In-turn legality:
`Discard` always; `Tsumo`/`Kong` only for `source ∈ {Deal, Head, Tail}`
(FR-C8).
**Acceptance (tests):** AC-1 fixture — a wall with all 8 flowers parked
in the dead zone: the no-claim game ends in `Draw` after exactly 53
deal draws + 77 head draws (130 − 53), i.e. 78 discards total; assert
the exact discard count and empty score delta; a mid-turn flower game
(the same seat draws a flower, gets the replacement, and discards; hand
size stays 14; the `FlowerExposed` event fires); exhaustion boundary
exact (the 77th draw is the last live tile; the 78th discard is
`pending_last_discard`).

#### T3.2.3 — Tsumo win + false win (FR-C2, FR-V2/V3/V5, FR-N1, FR-K2-flower)
**Scope:** `Tsumo` handling: build `CompletedHand` (14 concealed +
melds) + `WinSource::Tsumo` + flags from state (`last_tile` if the last
draw was the final live tile; `on_flower_replacement` if the last draw
was a tail flower replacement; `heavenly` if the dealer and no discard
has occurred); run E2 scoring: shape invalid OR below minimum →
`Outcome::FalseWin { by, penalty }` (penalty from E2, applied to
scores in the outcome — the match layer persists it, T5.1.1); valid →
`Outcome::Win { winner, items, total, points, transfers }` (tsumo split,
liability hook from T2.3.2 already wired into E2's `payout` — call it
here). Terminal observations reveal the winner's full hand to all seats
(document).
**Acceptance (tests):** (Epic 3 has no claims, so every tsumo hand is
fully concealed and the `concealed_hand` fan always stacks.) The
canonical tsumo fixture: seat East, seat-wind pung + red-dragon pung
+ tsumo → the fan list must be exactly
`[SeatWind, RedDragon, ConcealedHand, SelfPick]` = 4 faan → 16 points
→ +24/−8/−8/−8 at base 8; a below-min tsumo (2 faan: `SelfPick` +
`ConcealedHand` only) → `FalseWin` with the default penalty
(−3×cap to offender… note: cap 13 full spicy = 8192 → −24576/offender,
+8192 each — assert exact values); a heavenly-hand fixture (dealer's
initial 14 wins, no wind/dragon/flower faan: `Heavenly` 13-fan limit +
`SelfPick` + `ConcealedHand` = raw 15, clamped by the cap → 13 →
8192/384 under full/half); a win-on-flower-replacement fixture (tsumo
on a flower replacement with no other faan → `WinOnKong` + `SelfPick`
+ `ConcealedHand` = 3).

**Epic 3 exit:** AC-1, AC-2 (tsumo half), AC-6 (deal + mid-turn), AC-7
(engine side; match-side replay lands in T5.1.1).

---

## Epic 4 — Claims and kongs

*Depends on E3.*

### Story 4.1 — Claims

#### T4.1.1 — `ClaimsOpen` collection and resolution (FR-P1–P7, FR-C4–C7, FR-K6, FR-V4)
**Scope:** add `Phase::ClaimsOpen { discard: TileId, from: Seat }`; the
discard transition now enters `ClaimsOpen` **always** (including the
final discard — last-discard wins exist) unless
`claim_dealers_first_discard == false` and it is the dealer's first
discard. At entry, compute per-seat eligibility (stored in state, drives
`Observation::my_claims` and T5.2.1): ron — E2 shape+min check on
hand+discard, boat rule (`passed_wins`), and (for the final discard)
sets `last_tile`; pung — pair in hand; open kong — triplet in hand and
no exposed pung of that tile; chow — left seat only, a valid window
exists. `Pass` (eligible, unanswered) records the answer and, for a
seat that had ron eligibility, adds the kind to `passed_wins`. Claim
commands validate against stored eligibility; a ron resolves
immediately (pending lower claims voided; their later answers are
`WrongPhase`); otherwise resolve when all eligible seats have answered.
Resolution priority FR-P2; multiple rons per FR-P3 (all → each wins,
the discarder's transfers are the sum of each winner's payout; nearest
→ single winner counter-clockwise from discarder). Chow/pung outcome:
`InTurn { claimant, Claim }` (discard-only, FR-P6); open-kong outcome:
tail draw then `InTurn { claimant, Tail }` (T4.2.1 completes the
kong-side bookkeeping). Ron outcome: `Outcome::Win` via E2 with
`WinSource::Ron { dealer_in: discarder, via_rob_kong: false }` +
`flags.last_tile` (the `pending_last_discard` flag) + `flags.earthly`
(the first dealer discard flag).
**Assumption (record it, domain reviewer may flag):** the boat rule
blocks only repeat rons on the *same kind*; a robbed kong (different
physical tile) is not blocked by an earlier pass on that kind.
**Acceptance (tests):** the priority matrix (win over pung, win over
chow, pung over chow, chow alone); 一炮多響 fixture (two winners, both
win, zero-sum holds with summed transfers) and a 截糊 fixture (nearest
wins); boat rule: pass on a kind in lap 1, the same kind discarded in
lap 1 again → `BoatRuleBlocked`; in lap 2 → allowed (set cleared); a
voided lower claim (chow sent after a ron arrives → `WrongPhase`,
state shows the ron winner); turn order after chow (claimant discards
without drawing; next turn is the claimant's right) and after pung;
`claim_dealers_first_discard = false` fixture (first discard
unclaimable, second discard claimable); earthly-hand fixture (non-dealer
ron on the dealer's first discard → 13-faan limit); last-discard ron
fixture (final discard won → `LastCatch` fan present).

### Story 4.2 — Kongs

#### T4.2.1 — Kong declarations, replacement, robbing (FR-K1–K5, FR-C3, FR-C8)
**Scope:**
- `Kong::Concealed` in `InTurn { Deal|Head|Tail }`: four of a kind in
  the concealed hand → `Meld { Kong { concealed: true }, source: None }`,
  tail replacement draw, `InTurn { seat, Tail }`. Other seats'
  observations show the kong with `tile: None` (T3.2.1's `MeldView`
  rule); `concealed_kong_broke_menzen` flows into the scoring context
  per `Ruleset` (add the field to `FaanContext` with a default — the
  only E2 touch in this task).
- `Kong::Added`: exposed pung + the 4th tile in the concealed hand (the
  drawn 14th) → first `Phase::RobKongClaims { tile, konger }`: the other
  three may `Win` (ron) the added tile — boat rule does not apply (see
  T4.1.1 assumption); a success → `Outcome::Win` with
  `WinSource::Ron { dealer_in: konger, via_rob_kong: true }` (the kong
  is cancelled, the tile leaves the meld) + the `RobTheKong` fan; all
  three pass → tail draw, `InTurn { konger, Tail }`.
- Concealed-kong robbing: when `orphans_may_rob_concealed_kong` and the
  kong is concealed, the same rob phase runs; eligibility is computed
  engine-side (thirteen-orphans shape on that tile); the tile stays
  `None` in other observations (architecture §11).
- Double-kong tracking: if an Added kong's 4th tile itself came from a
  tail kong-replacement draw, set the state flag read by tsumo scoring
  (`flags.on_kong_replacement_of_kong` → `KongOnKong` 8 faan); clear the
  flag on the next non-kong transition.
- `Kong` legality in `InTurn { Claim }` is rejected (FR-C8) — test.
**Acceptance (tests):** concealed kong — other observations leak no
kind (crafted fixture where the kong kind is a live wait for a neighbor
— the leak test); added kong with rob (winner = orphans or standard
hand; the konger pays per the payer mode; `RobTheKong` in the fan list)
and without rob (replacement draw, then a discard); open kong from a
discard (T4.1.1's resolution path) with the tail-draw turn; win-on-kong
fixture (exact fan list: `SelfPick` + `WinOnKong` + one dragon = 3);
double-kong fixture (8 + 1 self-draw = 9); the orphans-rob-concealed-
kong flag on (allowed) and off (`WrongPhase`).

### Story 4.3 — Ron completion and liability wiring

#### T4.3.1 — Ron-side finish (FR-N2, FR-K3 payment)
**Scope:** consolidate the ron outcome path (T4.1.1 built it; this task
wires liability-adjacent details and hardens it): robbed-kong payments
under both payer modes (konger = `dealer_in`: DiscarderAll → konger
pays full; DiscarderHalf → konger half, the other two quarters);
verify liability is *never* applied to ron/robbed-kong (regression
tests); `pending_last_discard` and `first_dealer_discard_seen` flags
are reset correctly at the next hand boundary (begin_hand) — test with
a two-hand scripted session using the raw engine (Match is E5).
**Acceptance (tests):** robbed-kong payment fixtures (both modes,
quarter-exact); a liability-never-on-ron fixture (a great-dragons ron
where a dragon was earlier claimed — the discarder pays normally); flag
reset across `begin_hand`.

#### T4.4.1 — Housekeeping: per-kind kong-replacement provenance (FR-K5 refinement)
**Scope:** replace the single-slot `GameState::last_kong_replacement: [Option<TileKind>; 4]` with per-kind provenance ("kinds that arrived as a kong replacement and whose copy the seat still holds" — a small bounded set per seat, e.g. `BTreeSet<TileKind>`), so the boundary documented on the field does not under-score: a seat that holds a copy of kind `A` from a replacement, then draws a replacement of a different kind `B`, then declares an added kong of `A` must score `KongOnKong` today it does not (the slot holds `B`). The set is maintained at the same sites as the slot (replacement settle, discard, kong consumption, `begin_hand` reset) and consumed at added-kong declaration. Keep the existing pins green; add the two-kong-interleave fixture (the documented boundary case) as the new pin.
**Status:** registered from the Epic 4 principal review (N7) — deferred housekeeping, not required for Epic 4 closure.
**Acceptance (tests):** the two-kong-interleave fixture scores `KongOnKong` (8) + `SelfPick` (1) = 9 faan; all existing double-kong / win-on-kong pins unchanged.

**Epic 4 exit:** AC-2 (ron), AC-4, AC-5, AC-6 (remainder).

---

## Epic 5 — Session and queries

*Depends on E3 + E4.*

### Story 5.1 — Match

#### T5.1.1 — `Match` layer (FR-M1–M4)
**Scope:** `src/session.rs`: `Match { rules: Ruleset, scores: [i64; 4]
/*quarter units*/, dealer: Seat, round_wind: Honor, hands_in_wind: u8,
replay_pending: bool }`; `new(rules, initial_dealer, initial_wind,
scores)`; `next_setup(wall: [TileId; 144]) -> HandSetup` (wall is
caller-owned — determinism); `record(&Outcome)`: apply transfers
(Win/FalseWin) to scores; FalseWin sets `replay_pending` (the next
`next_setup` is identical in dealer/wind — the caller must re-supply
the same wall; document); dealer per FR-M2 (dealer win → stays;
non-dealer win → rotates; draw → per flag); wind per FR-M3 (advances
when the current wind has had four distinct deals — implement with
`hands_in_wind` + dealer-stay tracking: the wind advances at the first
hand after the 4th distinct dealer of the wind; dealer stays extend the
wind without resetting); terminal: a full "one East" = 4 winds (≥16
hands) — expose `hands_played()` and `game_over()` (configurable
termination is out of scope; the caller decides when to stop).
**Acceptance (tests):** the AC-8 scenario suite — dealer-win chain
(stays), non-dealer win (rotates), draw under both flag values,
false-win replay (next setup identical, scores as before the hand),
wind advance at exactly the right hand, a 16-hand full-game fixture
with the exact dealer/wind/score trace.

### Story 5.2 — Queries

#### T5.2.1 — `legal_commands` + `tenpai` (FR-C9)
**Scope:** `Engine::legal_commands(seat) -> Vec<Command>`: `InTurn
{Deal|Head|Tail}` → every discard (each of the 14 tiles), a concealed
kong per 4-of-a-kind kind, an added kong per eligible kind, `Tsumo` iff
E2 validation passes; `InTurn { Claim }` → discards only;
`ClaimsOpen`/`RobKongClaims` → the stored eligible claims + `Pass` iff
unanswered; `Terminal` → empty. `Engine::tenpai(seat) -> Vec<TileKind>`:
defined for a 13-tile concealed hand (14 tiles → empty + document:
clients loop over discards); for each of the 34 non-flower kinds, test
hand+kind through E2 (shape **and** minimum fan) — the wait set must
respect `min_fan`.
**Acceptance (tests):** ≥5 known tenpai hands with exact wait sets
(include a min-fan exclusion: a shape-complete wait worth only 2 faan
under `min_fan = 3` is not listed; and a hand whose wait completes
Thirteen Orphans — 13 faan — is listed); `legal_commands` matrix: a
table-driven test per phase (in-turn with 4-of-a-kind and an exposed
pung+4th, in-turn after a claim (discard-only), claims open with mixed
eligibilities, terminal).

**Epic 5 exit:** AC-8, FR-C9.

---

## Epic 6 — Protocol and hardening

*Depends on E1–E5.*

### Story 6.1 — Serde and fixtures

#### T6.1.1 — Serde on the public surface (NFR-4)
**Scope:** `feature = "serde"` (default on) + `serde_json`: derives on
`Command`, `Event`, `Observation`, `Ruleset`, `TileKind`, `Seat`,
`Flower`, `Honor`, `Suit`, `MeldKind`/`Meld` (with the `MeldView`
projection), `FaanTotal`/`FanItem`, `Payout`, `Outcome`, `CommandError`
(server echoes); the fixture harness: `tests/fixture_harness.rs` (or
`examples/fixture_runner.rs` — implementer's choice, record it) loading
`testdata/scoring|game/<name>/` per the Conventions layout; canonical
serde names are snake_case and **stable** (documented in the module
docs of `command.rs`/`event.rs`).
**Acceptance (tests):** round-trip (serialize → deserialize → equality)
for a canonical instance of every public type; a byte-stability
snapshot test: one canonical `Observation` and one `Event` serialized to
committed JSON, compared byte-for-byte (format-drift guard); the
harness runs every fixture present in `testdata/` (skips gracefully
before T6.1.2 adds game fixtures — the scoring fixtures from E2 must
already pass through it).

**Status: A1 DONE (770f6c6, 2026-11-29) — serde on the public
surface. The fixture harness is A2 (T6.1.1 part 2).**

*Changes (A1):*
- `Cargo.toml`: `serde = { version = "1", features = ["derive"],
  optional = true }` behind `feature = "serde"` (default on); `serde_json`
  is a **dev-dependency only** — the library never serializes (JSON
  happens in tests and clients). NFR-6 allow-list: serde, serde_json
  (dev).
- Derives on every listed public wire type — `Command`, `KongKind`,
  `Event`, `EventKind`, `Observation`, `MeldView`, `ClaimOption`,
  `RevealedHand`, `WallCounts`, `Outcome`, `Winner`, `TurnSource`,
  `PhasePublic`, `Ruleset`, `Spicy`, `RonPayer`, `FalseWin`,
  `LiabilityPattern`, `TileKind`, `Suit`, `Honor`, `Flower`, `Seat`,
  `Chow`, `MeldKind`, `Meld`, `Points`, `Payout`, `FaanTotal`,
  `FanName`, `CommandError` — all `cfg_attr(feature = "serde", …)`, so
  `--no-default-features` builds are unaffected. Naming: snake_case
  fields/variants, externally tagged enums — the stable names from
  T6.1.1 onward (a change is a breaking format decision, documented in
  the module docs of `command.rs` / `event.rs` / `observation.rs` and
  per type).

*Custom serde decisions (A1):*
- `TileKind`: the **pinned name string** (`"1d"`, `"W"`, `"Red"`,
  `"Spring"`, …) via `Display`/`FromStr` — the same names the fixtures
  and clients use, not a structural encoding. Invalid names are
  rejected at the boundary.
- `TileId`: the **canonical `u16` ID** (`0..=143`) — lossless physical
  identity; a name would not distinguish interchangeable copies.
  Non-canonical values (`144`, …) are rejected on deserialize.
- `Points`: an **`f64` point value** via the existing `to_json()`
  (exact for every `.25` step); deserialization multiplies by 4 and
  rejects non-quarter-point and out-of-`i64`-quarter-range values —
  no rounding (money arithmetic).
- `Chow`: **three tile-name strings**; deserialization requires
  exactly three parseable names and re-runs `Chow::try_new`, so a chow
  out of the wire is always a legal chow.
- `Liability` (`Ruleset::liability`): the set's own serialization — a
  bare JSON array of snake_case pattern names in sorted order —
  verified against all seven committed scoring fixtures.

*Tests (A1): `tests/serde_roundtrip.rs` (22 tests, behind the serde
feature):* round-trips for canonical instances of every wire type
(including `CommandError`, `PhasePublic`, `Outcome`, and `FanName`
name pinning); byte-stability snapshots vs `testdata/serde/
observation.json` + `event.json` (the canonical tsumo hand from the
demo — East dealer, South round wind, tsumo after four no-claim
discards — terminal state, observed by non-winner North: winner hands
revealed, rivers, flowers, wall counts, scores, `seq: 6`); a privacy
pin — the concealed kong's tile name appears in **no** serialized
observation of a non-konger seat (its `MeldView.tile` serializes as
`null`, the name appears nowhere in the JSON). Engine values built
through the public API only (`begin_hand`/`apply`/`observe`).

*Verification (A1):* `cargo build` ✓; `cargo test` 297 unit + 1 + 22
integration, all ok ✓; `cargo test --release` same ✓; `cargo clippy
--all-targets` zero warnings ✓; `cargo fmt --check` clean ✓;
`RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` clean ✓; `cargo run
--example demo` runs ✓; bonus: `cargo build --no-default-features` and
clippy on that profile clean ✓. No engine/scoring behavior changed.

*Assumptions (A1):*
1. `PhasePublic` belongs on the wire-surface list (it is public and
   carries `Outcome`/`TileId`); it was not in the original task text.
2. The committed fixture shape for `liability` is a bare JSON array of
   pattern names — verified against all seven committed scoring
   fixtures (`["great_dragons","twelve_tile"]`), not an object wrapper.
3. The canonical snapshot hand is the demo's scenario 1 (East dealer,
   South round wind, tsumo after four no-claim discards) — the same
   hand the demo prints and the T3.2.3 acceptance pins.
4. The snapshots are the terminal observation from non-winner North
   (exercises the winner reveal, rivers, flowers, wall counts, and
   scores in one byte-stable file) and the terminal `Event`.
5. `CommandError` serializes with its `by: Seat` fields (server
   echoes, per task text).

*Open questions for the orchestrator (A1):* none blocking. If A2's
fixture harness standardizes output, `testdata/serde/observation.json`
+ `event.json` are the format reference for the stable names.

#### T6.1.2 — End-to-end golden game fixtures (AC-2–AC-8)
**Scope:** author ≥10 `testdata/game/` fixtures covering, at minimum:
the no-claim draw (from T3.2.2); the 4-fan tsumo worked example
(`four-fan-tsumo` — a min-3 hand that scores 4); a ron
under `DiscarderHalf` (exact quarter split); a 一炮多響 game; a 截糊
game; a robbed added-kong game; a false-win + replay two-hand game
(demonstrating `Match` replay with the same wall); a full 16-hand match
(dealer stays/rotates, wind advance, final scores); a limit-hand game
(great dragons or great winds, cap 13 vs cap 10 variants); a full-flush
self-draw with twelve-tile liability; a second-flower-pass deal game.
Each maps to an AC (a comment header in `expected.json` or a table in
the test). The harness asserts the full event stream (seq-ordered), the
terminal outcome, fan breakdowns, and final scores; on mismatch it
prints the first diverging step.
**Acceptance:** all fixtures pass; every AC-1–AC-10 has a named fixture
or test (the mapping table lives in this task's completion report).

### Story 6.2 — Determinism, fuzz, docs

#### T6.2.1 — Determinism + fuzz + perf sanity (NFR-1, NFR-5, AC-9)
**Scope:** determinism test: re-run 3 golden fixtures in fresh engines,
compare serialized event streams byte-for-byte; `fuzz/fuzz_targets/
fuzz_commands.rs` (cargo-fuzz, dev-only) + a seeded unit-test twin
(`tests/fuzz_seeded.rs`, 10k iterations, no nightly needed): random
wall, ≤500 steps, per step pick a random seat and a command — 80% from
that seat's `legal_commands`, 20% random garbage (random tile, wrong
phase, random kind) — assert: no panic, `Err` ⇒ state unchanged
(snapshot), `Ok` ⇒ debug invariants held; `examples/sim.rs`: 1000
random games (legal-command-random AI, seeded) with invariant checks —
a manual/NFR-5 check, not part of the CI bar.
**Acceptance:** determinism test green; seeded fuzz 10k iterations green
(the cargo-fuzz target builds and runs ≥1 minute without findings —
record the run); the sim example completes 1000 games, zero panics.

#### T6.2.2 — Docs, lint pinning, final sweep (NFR-8, FR-E2)
**Scope:** crate-level docs with an end-to-end mini-game example (a
fixture walkthrough, runnable via `cargo test --doc` or as a doctest);
module docs complete; `README.md` quickstart (build/test + pointer to
`docs/`); the FR-E2 invariant audit — every invariant listed in the
Conventions section has a trip test (add missing ones); final lint
sweep (clippy pedantic considered opportunistically, applied only if
zero-cost, record the decision); pin the final `#![warn(...)]` list in
`docs/project_context.md` + `docs/orchestration_notes.md`.
**Acceptance:** full verification bar green on a clean checkout;
`cargo doc --no-deps` clean; the mini-game doctest passes; the
requirements traceability table (requirements.md §8) has no
unimplemented row.

---

## Dependency summary

```
E0 ──► E1 ──┬──────────────► E2 (scoring core) ──┐
            │                                     ▼
            └─► T3.1.1 (deal) ──────────────► E3 (engine, turn loop,
                                                tsumo) ──► E4 (claims, kongs)
                                                            │
                                                            ▼
                                              E5 (match, queries) ──► E6
```

Parallelism: after E1, T3.1.1 (deal) is independent of Epic 2 and can
run on a separate branch/session. Everything else is strictly ordered.

## Task-level assumptions recorded so far (bubbles up if disputed)

1. Jump block = 5 tiles (dealer 1st & 5th; S/W/N the middle three) —
   per Mahjong Logbook/mahjongwiki deal descriptions.
2. Boat rule does not block a robbed kong (different physical tile than
   the passed discard).
3. `tenpai` is defined only for 13-tile concealed hands (14 → empty).
4. Events carry no private tiles; private tiles live only in the
   drawer's observation.
5. Lint groups as in T0.1.1 (veto-able in review).
6. `base_points_3_fan` must be a multiple of 4 (standard stakes qualify).
7. Seven-pairs quadruple-as-two-pairs (FR-S7, Cantonese convention).
8. Double wind = two 1-fan entries, not one 2-fan entry.
9. Mid-deal replacement flowers are transiently "in hand"; the flower
   invariant is checked at phase boundaries.
10. Serde names are snake_case and stable from T6.1.1 onward.

## Open questions

See the register in `docs/orchestration_notes.md` (Q1–Q8). Tasks proceed
under assumptions A1–A8 (requirements.md §6); answering any question
may change task scope — the orchestrator re-briefs the affected tasks.
