# sikwu requirements — Hong Kong (Cantonese) mahjong engine

Requirements for a Rust engine implementing Hong Kong (Cantonese, 廣東)
mahjong on the full 144-tile set: 136 playable tiles (108 suited + 28
honors, four of each) plus 8 flower/season bonus tiles (one each).

Companion documents:

- `docs/architecture.md` — the high-level design this document is the
  requirements for.
- `docs/tasks.md` — the implementation breakdown (epics/stories/tasks);
  every requirement below is traced to tasks in §11.
- `docs/project_context.md` — project state, glossary, design decisions.
- `docs/orchestration_notes.md` — open questions Q1–Q8 (assumptions A1–A8
  below are the answers the design proceeds under until the human rules).

## 1. Context and actors

The engine is a **library**: it holds the authoritative state of a
mahjong game and is driven by **player clients** that send commands. A
future transport wrapper (out of scope here) will connect real
clients; v1 consumers of the engine are tests, fixtures, and that future
wrapper.

Actors:

| Actor | Role |
|---|---|
| Player client (×4) | Sends `Command`s (discard, chow, pung, kong, win, pass); receives per-seat observations and events. |
| Table driver (future server / test harness) | Constructs the `Ruleset`, prepares the wall (all randomness lives here), calls `begin_hand`/`apply`/`observe`, and drives the `Match` across hands. |
| Replay / fixture tooling | Re-applies recorded command streams to verify determinism. |

## 2. Functional requirements

IDs are stable; tasks and tests reference them.

### 2.1 Tiles and wall

- **FR-T1.** The engine models exactly 144 tile instances: 34 kinds ×
  four copies (3 suits × ranks 1–9; 4 winds; 3 dragons) + 8 unique
  flowers (4 plants: plum, orchid, chrysanthemum, bamboo; 4 seasons:
  spring, summer, autumn, winter).
- **FR-T2.** Tile identity is stable, canonical, and documented: a fixed
  ID order (0..144) mapping bijectively to kinds, serializable by name
  (e.g. `"5m"`, `"E"`, `"Spring"`), so fixtures and logs are readable.
- **FR-W1.** The wall is a fully ordered 144-tile sequence supplied by
  the caller at `begin_hand`. The engine never shuffles and never calls
  an RNG.
- **FR-W2.** Normal draws consume from the **head** of the wall;
  replacement draws (flowers, kongs) consume from the **tail** (the dead
  wall / kong end). The two streams never cross.
- **FR-W3.** Dead-wall size is configurable (`Ruleset::dead_wall`,
  default 14 for a 144-tile wall).
- **FR-W4.** The engine reports remaining live and dead tiles; the live
  wall is exhausted when the head reaches the live/dead boundary.

### 2.2 Deal

- **FR-D1.** The deal: three rounds of four tiles each (12 per player),
  then the dealer's "jump": the dealer takes the 1st and 5th tiles of
  the next four-tile block, the other players one tile each — the
  dealer ends with 14 tiles, the others with 13.
- **FR-D2.** Flowers never enter a hand. After the deal, starting with
  the dealer and proceeding in seat order, each player exposes every
  flower and draws a replacement from the tail. If a replacement is
  itself a flower, it is held for the next pass; after all players have
  finished the current pass the dealer starts the next pass. Passes
  repeat until no hand holds a flower.
- **FR-D3.** After flower resolution the dealer is in turn (holds 14).
  Play begins with the dealer's action.

### 2.3 Turn loop

- **FR-L1.** Play proceeds counter-clockwise. A player in turn may
  discard, declare a kong, or (only after a draw) declare a self-drawn
  win.
- **FR-L2.** A normal turn begins with an engine-driven head draw. If
  the drawn tile is a flower, the engine exposes it, tail-draws a
  replacement, and the turn continues without any client input (repeat
  while flowers come from the tail).
- **FR-L3.** A discard goes face-up into the discarding player's river,
  in order.
- **FR-L4.** If the live wall is exhausted (or the final discard is made
  and unclaimed) without a win, the hand ends in a draw: no score
  change, the match proceeds per FR-M2/FR-M3.
- **FR-L5.** Any command that is not legal for the current phase, seat,
  or tile is rejected with a structured `CommandError`; the game state
  is unchanged; the engine never panics on client input.

### 2.4 Commands (the client-facing surface)

- **FR-C1.** `Discard { by, tile }` — legal in-turn; `tile` must be in
  the in-turn player's concealed hand (the 14th tile).
- **FR-C2.** `Tsumo { by }` — legal in-turn after a draw; the hand
  (14 tiles + melds) must form a winning shape **and** reach the
  minimum fan.
- **FR-C3.** `Kong { by, kind, tile }` with
  `kind ∈ {Concealed, Added, Open}`:
  - `Concealed`: in-turn after a draw; four of a kind in the concealed
    hand. The meld is face-down to other players (FR-K4).
  - `Added`: in-turn after a draw; the player has an exposed pung of
    `tile` and holds a fourth in the concealed hand.
  - `Open`: claim on the current discard; a triplet of the discard in
    the concealed hand (not already an exposed pung of that tile).
- **FR-C4.** `Chow { by, run }` — legal only as a claim on the left
  player's discard; `run` is three consecutive tiles of one suit
  including the discard, and the other two are in the claimant's hand.
- **FR-C5.** `Pung { by }` — claim; a pair of the discarded tile in the
  claimant's hand.
- **FR-C6.** `Win { by }` (ron) — claim; the claimant's hand plus the
  discard forms a winning shape reaching the minimum fan, and the claim
  is not blocked by the boat rule (FR-P5).
- **FR-C7.** `Pass { by }` — legal in a claims phase for an eligible
  seat that has not yet answered.
- **FR-C8.** A player may not declare a kong on the same turn they
  chowed or punged; a kong must follow their own draw.
- **FR-C9.** Read-only queries (no state change):
  - `legal_commands(seat) -> Vec<Command>` — the commands the
    dispatcher would accept from that seat in the current phase,
    projected for client UI enablement. The one documented exception:
    `Tsumo` is offered only when the hand wins at `min_fan` —
    declaring it on a sub-minimum hand (a false tsumo) is still
    *accepted* by `apply` and yields a `FalseWin` outcome, not a
    rejection. Every command the projection offers is accepted (it is
    a projection for UI enablement, not a gate).
  - `tenpai(seat) -> Vec<TileKind>` — the tile kinds that would complete
    the seat's hand at or above the minimum fan.

### 2.5 Claims and priority

- **FR-P1.** A discard is claimable from the moment it is discarded
  until claims resolve. Resolution: the engine collects answers until
  every eligible player has responded (claim or pass), or a win claim
  arrives, whichever first. Lower-priority claims that arrive after a
  win are voided silently; later commands from them are
  `CommandError::WrongPhase`.
- **FR-P2.** Priority on one discard: **win > pung/kong > chow**.
- **FR-P3.** Multiple winners on one discard are configurable:
  `multiple_winners = true` → all win (一炮多響; the discarder pays
  each winner); `false` → the nearest player counter-clockwise from the
  discarder wins (截糊).
- **FR-P4.** Chow is claimable only from the player immediately to the
  claimant's left.
- **FR-P5.** Boat rule (過水): a player who passes on a discard they
  could have won may not ron the **same tile kind** again within the
  same go-round (一巡). The block clears when the turn laps back past
  the dealer. Configurable (default on).
- **FR-P6.** Turn hand-off after a claim: after a chow or pung the
  claimant acts next **without drawing** (may only discard — no tsumo,
  no kong, per FR-C8); after an open kong the claimant draws from the
  tail and then acts normally.
- **FR-P7.** Whether claims on the dealer's first discard are allowed is
  configurable (default: allowed).

### 2.6 Kongs

- **FR-K1.** Every kong (concealed, added, open) is followed by a
  replacement draw from the tail, after which the konger acts.
- **FR-K2.** Winning on a kong replacement (or on a flower replacement)
  scores "win on kong" (槓上開花, 1 faan) and counts as a self-draw.
- **FR-K3.** Robbing the kong (搶槓): when a player declares an
  **added** kong, the other three may ron the added tile before the
  replacement is drawn. On a successful rob the hand ends in a win; the
  konger counts as the discarder for payment and liability. A failed rob
  proceeds to the replacement draw.
- **FR-K4.** A concealed kong's tile is not revealed in other players'
  observations. A concealed kong may not be robbed, **except** that
  Thirteen Orphans may rob it (configurable, default on — HKMA).
- **FR-K5.** Win by double-kong (槓上槓, 8 faan, implies self-draw):
  the tile added to an added kong came itself from a kong-replacement
  draw, and the subsequent replacement draw completes the hand.
- **FR-K6.** Win by last catch (海底撈月, 1 faan): the winning tile is
  the last live-wall tile drawn, or the final discard of the hand.

### 2.7 Winning hands

- **FR-V1.** A standard winning hand is four sets (chow, pung, or kong)
  plus one pair. Special winning shapes: seven pairs (configurable,
  default on), Thirteen Orphans, Nine Gates (fully concealed), and
  Four Kongs + pair.
- **FR-V2.** A win requires total faan ≥ `min_fan` (configurable,
  default 3). A hand below the minimum cannot win; declaring one
  triggers the false-win penalty (FR-N1).
- **FR-V3.** Heavenly Hand (天糊, 13 faan, limit): the dealer wins on
  the initial deal, before any discard.
- **FR-V4.** Earthly Hand (地糊, 13 faan, limit): a non-dealer wins on
  the dealer's first discard.
- **FR-V5.** A win ends the hand immediately. The engine emits the full
  faan breakdown (each named fan with its value), the total, the
  cap applied, and the per-player point transfers.
- **FR-V6.** If a 14-tile hand admits multiple decompositions, the hand
  is scored on the best-scoring decomposition.

### 2.8 Scoring

- **FR-S1.** Faan are collected additively from four categories, per
  the Cantonese table in `architecture.md` §9:
  - *Hand shapes*: all chows 1; all pungs 3; mixed one suit 3; full
    flush 7; mixed orphans 1; small dragons 5; great dragons 8; small
    winds 6; seven pairs 4; and the limit hands: all honors 10, four
    concealed pungs 10, all orphans 10, nine gates 10, great winds 13,
    four kongs 13, Thirteen Orphans 13, Heavenly/Earthly 13.
  - *Winds & dragons*: pung of seat wind 1; pung of prevailing wind 1
    (a wind that is both = 2); each dragon pung 1.
  - *Flowers*: no flowers 1; flower of own wind (正花) 1; season of own
    wind 1; all four flowers 2 / all four seasons 2 (not stacked with
    the own-wind variants).
  - *Win conditions*: self-draw 1; fully concealed hand 1 (not awarded
    to inherently concealed shapes: seven pairs, Thirteen Orphans,
    nine gates, four kongs/four-concealed-pungs); rob the kong 1; last
    catch 1; win on kong 1 (implies self-draw); win by double-kong 8;
    Heavenly 13; Earthly 13.
- **FR-S2.** Exclusions: full flush subsumes mixed one suit; small/great
  dragons already include their dragon-pung faan (do not add the dragon
  pungs again); a limit hand is scored on **hand + win conditions only**
  (no wind/dragon/flower faan); if several limit patterns match, only
  the highest applies.
- **FR-S3.** Total faan is capped at `fan_cap` (default 13; common
  house caps 8 and 10).
- **FR-S4.** Points = `spicy_table[total_faan] × (base_points_3_fan / 8)`,
  where full spicy = `2^fan` and half spicy = `2^fan` up to 4 faan, then
  doubling every two faan with odd faan worth 1.5× the previous (3→8,
  5→24, 6→32, …, 13→384).
- **FR-S5.** Payment distribution (always zero-sum; exact in
  quarter-point arithmetic so half-payer splits are never rounded):
  - Ron + discarder-pays-all (default): the discarder pays the full
    amount.
  - Ron + discarder-pays-half: the discarder pays half; the other two
    pay quarters each.
  - Self-draw: each of the other three pays half the amount.
- **FR-S6.** The base stake (value of 3 faan) is configurable: 8 (二五
  雞), 16 (五一), 32 (一二蚊).
- **FR-S7.** Seven pairs: a quadruple counts as two pairs (documented
  assumption — Cantonese convention).

### 2.9 Penalties

- **FR-N1.** False win (詐糊): declaring a win that does not validate
  (shape or minimum fan). Penalty is configurable; default: the
  offender pays the cap amount to **each** of the other three players.
  The hand is replayed with the same wall and dealer (the match layer
  re-deals; FR-M4).
- **FR-N2.** Liability (包牌) — self-drawn wins only; on a ron the
  discarder still pays:
  - *Great dragons*: the player who discarded the tile that completed
    the winner's third (last-completed) dragon pung pays the full
    self-drawn amount. If the third dragon pung was completed by a draw
    (concealed), no liability — the standard three-way split applies.
  - *Twelve-tile (十二章)*: for a full-flush self-draw in which the
    fourth same-suit set is exposed, the player who discarded the tile
    that completed that set pays the full amount.
  - Which liability patterns apply is configurable (default: the two
    above; home extensions — great winds, all honors, full flush in
    general — off).
  - Meld provenance (which seat's discard formed each exposed meld) is
    what makes this computable and must be tracked (FR-B1).

### 2.10 Board state and observations

- **FR-B1.** At every step the engine tracks: the wall (remaining live
  and dead, in draw order); each player's river (ordered); each player's
  concealed hand; each player's exposed melds (kind, tiles, concealed-
  kong opacity, **source seat**); each player's exposed flowers; the
  per-player scores; the current phase and in-turn seat; the lap
  counter; and the monotonic step sequence number.
- **FR-B2.** Tile conservation: at every step, tiles in (wall + hands +
  rivers + melds + exposed flowers) sum to 144. Enforced as a debug
  invariant at every transition and pinned by tests.
- **FR-B3.** `observe(seat)` exposes only: that seat's concealed hand;
  public information (all rivers, all melds with concealed-kong tiles
  hidden, all flowers, wall counts, phase, in-turn seat, the current
  discard under claim, **that seat's** claim options, scores, round
  wind/dealer); and the step sequence number. No other player's
  concealed tile kind may appear in any observation — enforced by
  construction (single builder) and pinned by a dedicated test.
- **FR-B4.** Every engine step increments a monotonic sequence number;
  events carry it. It orders the replay log and supports Heavenly/
  Earthly detection and liability ordering.

### 2.11 Session (multi-hand match)

- **FR-M1.** The match layer tracks cumulative scores across hands and
  applies the point transfers from each terminal outcome.
- **FR-M2.** Dealer rotation: dealer wins → dealer stays (連莊, no
  extra faan in Cantonese); non-dealer wins → the deal passes to the
  next seat counter-clockwise; draw → the dealer stays iff
  `dealer_stays_on_draw` (default true).
- **FR-M3.** Once all four players have dealt once, the prevailing wind
  advances (East → South → West → North). A full game is one "one East"
  (四個 East rounds, at least 16 hands).
- **FR-M4.** After a false win the same hand is replayed: same wall,
  same dealer, post-penalty scores — the penalty transfers are applied
  when the false win is recorded (no rollback, no double application;
  decision D9).

### 2.12 Configuration

- **FR-R1.** Every house rule is a field of one `Ruleset` struct with a
  documented default: `min_fan` (3), `fan_cap` (13), `spicy`
  (Full|Half), `base_points_3_fan` (8), `ron_payer` (DiscarderAll|
  DiscarderHalf), `dealer_stays_on_draw` (true), `multiple_winners`
  (true), `seven_pairs` (true), `concealed_kong_breaks_concealed_hand`
  (false), `orphans_may_rob_concealed_kong` (true), `liability` (great
  dragons + twelve-tile; extensions off), `dead_wall` (14),
  `false_win_penalty` (PayCapToAll), `boat_rule` (true),
  `claim_dealers_first_discard` (true). The engine reads only the
  `Ruleset`; no variant behavior is hard-coded.

### 2.13 Errors

- **FR-E1.** Client-input failures return `CommandError::{WrongPhase,
  NotYourTurn, InvalidTile, ClaimUnavailable, BelowMinimumFaan,
  BoatRuleBlocked, HandNotComplete, InvalidSetup, …}` with context
  (seat, phase, tile). Never a panic, never a silent ignore.
- **FR-E2.** Internal invariant violations (tile conservation, hand
  sizes, single in-turn seat) are detected in debug builds as
  `debug_assert!`-style checks — they indicate engine bugs, not player
  errors — and each has a unit test that trips it on a crafted state.

## 3. Non-functional requirements

- **NFR-1 Determinism.** A game is a pure function of
  `(Ruleset, wall, command stream)`: no RNG, clock, environment, I/O, or
  threads inside the crate. Same inputs → byte-identical event stream.
- **NFR-2 Replayability.** A recorded `(HandSetup, Vec<Command>)` pair
  re-applies to any intermediate state and the terminal outcome; this is
  the fixture mechanism.
- **NFR-3 Testability.** Golden fixtures under `testdata/` are the
  source of truth for rules behavior (seeded wall + command script →
  expected events, faan, transfers); one unit test per fan; invariants
  asserted at every transition in debug builds.
- **NFR-4 Interop.** `Command`, `Event`, `Observation`, `Ruleset`, and
  tile types are `serde`-serializable to JSON with stable, documented
  field names (this is the future wire format).
- **NFR-5 Performance (soft target).** One hand (≤ ~250 transitions)
  simulates in well under 1 ms per 100 transitions on commodity
  hardware; a win evaluation (decompose + faan + payout) and a `tenpai`
  query each under 1 ms; the whole fixture suite under 10 s.
- **NFR-6 Quality bar.** `cargo build`, `cargo test`, `cargo clippy`
  (zero warnings), `cargo fmt --check` all green. Toolchain: rustc ≥
  1.85, edition 2024. Dependencies limited to `serde`, `serde_json`,
  `thiserror` (runtime) and `rand`, `criterion`/`cargo-fuzz` (dev only).
- **NFR-7 Information hiding** is a property of the type system surface
  (single `observe` builder), not a convention — with a test that
  attempts to leak a private tile and fails.
- **NFR-8 Documentation.** All public items documented; crate-level docs
  include an end-to-end mini-game example; `docs/architecture.md` stays
  in sync with the implementation (drift is a review finding).

## 4. Constraints

- Rust, single crate `sikwu`, MIT-licensed.
- The engine is synchronous, pure, and transport-free; a server/transport
  crate is explicitly a later layer (the design is shaped for it:
  serde JSON 1:1 over the command/event/observation types, MJAI-style
  server-driven loop).
- All randomness (shuffles, dice, seat draws) is owned by the table
  driver outside the crate; v1 has no dice/seat-draw feature (A3).

## 5. Out of scope (v1)

- Networking, authentication, rooms, persistence beyond replay logs.
- AI opponents and analysis tooling.
- Three-player variants, 16-tile variants, Riichi, MCR, American.
- The physical dice/seat-draw ritual (A3), sound/UI concerns.
- Multi-table concurrency (one `Engine` per table is the unit; running
  many is the server's job).

## 6. Assumptions (open questions in the register)

The design proceeds under these until the human rules; each maps to an
open question in `docs/orchestration_notes.md`.

| # | Assumption | Question |
|---|---|---|
| A1 | The Wikipedia "Hong Kong mahjong scoring rules" fan table (as written in `architecture.md` §9) is canonical; HKMA-specific differences sit behind `Ruleset` flags. | Q1 |
| A2 | Dead wall = 14 tiles for a 144-tile wall (configurable). | Q2 |
| A3 | No dice/seat-draw in v1: `begin_hand` receives dealer + ordered wall. | Q3 |
| A4 | Liability = great dragons + twelve-tile (algorithm in FR-N2), home extensions off. | Q4 |
| A5 | Kongs are allowed in a seven-pairs hand. | Q5 |
| A6 | Claims on the dealer's first discard are allowed. | Q6 |
| A7 | Multiple winners (一炮多響) is the default; 截糊 configurable. | Q7 |
| A8 | Great-dragons liability: the discarder of the tile that completed the third (last-completed) dragon pung pays a self-drawn win in full; if that pung was completed by a draw, no liability. | Q8 |

## 7. System-level acceptance criteria

The engine is "done" for v1 when all of these hold (each is a named
test or fixture in `testdata/`):

1. **AC-1.** A seeded full hand with only discards runs to a draw with
   exactly the expected number of turns and an empty score delta.
2. **AC-2.** A fixture win (ron and tsumo variants, under both payer
   modes and both spicy tables) produces the exact expected faan
   breakdown, cap, points, and zero-sum transfers, matching a published
   worked example (二五雞, 3 faan = 8, self-draw split 4/4/4).
3. **AC-3.** Every fan in the table has a fixture or unit test where it
   scores, and a negative test where a near-miss does not.
4. **AC-4.** Claims: each priority case (win over pung over chow), a
   一炮多響 game and a 截糊 game, a robbed added kong, a boat-rule
   block that clears on the next lap.
5. **AC-5.** Kong lifecycle: concealed (hidden in other observations),
   added (with and without rob), open, win-on-kong and double-kong
   scoring, no-kong-on-claim-turn.
6. **AC-6.** Flowers: a deal where every player draws flowers (including
   a second-pass case) resolves correctly; a mid-turn flower keeps the
   same seat in turn; win on a flower replacement scores win-on-kong.
7. **AC-7.** A false win applies the penalty, re-deals the same hand,
   and the replayed hand can win or draw normally.
8. **AC-8.** A full multi-hand match (dealer wins, non-dealer wins,
   draw, false-win replay, wind advance) tracks dealer, prevailing wind,
   and scores exactly per FR-M1–FR-M4.
9. **AC-9.** Determinism: any golden fixture run twice produces
   identical event streams; a fuzz campaign (seeded random legal +
   illegal command streams) produces no panics and never violates a
   debug invariant.
10. **AC-10.** Information hiding: for every fixture step, each seat's
    serialized observation contains no other player's concealed tile.

## 8. Traceability (requirement → epic/task in `tasks.md`)

| Requirement group | Epic / tasks |
|---|---|
| FR-T1/T2 | E1 / T1.1.1 |
| FR-W1–W4 | E1 / T1.2.1 |
| (hand multiset support) | E1 / T1.3.1 |
| FR-D1–D3 | E3 / T3.1.1 |
| FR-L1–L5 (turn loop) | E3 / T3.2.1, T3.2.2 |
| FR-C1–C9 (commands & queries) | E3 / T3.2.1–T3.2.3; E4 / T4.1.1–T4.2.1; E5 / T5.2.1 |
| FR-P1–P7 (claims) | E4 / T4.1.1 |
| FR-K1–K6 (kongs) | E4 / T4.2.1, T4.3.1 |
| FR-V1–V6 (winning shapes & wins) | E2 / T2.1.x (shapes, faan); E3 / T3.2.3 (tsumo); E4 / T4.3.1 (ron) |
| FR-S1–S7 (scoring) | E2 / T2.2.1–T2.2.3, T2.3.1 |
| FR-N1–N2 (penalties) | E2 / T2.3.2 (payout side); E3 / T3.2.3 (false win); E4 / T4.3.1 (liability on ron) |
| FR-B1–B4 (state & observations) | E3 / T3.2.1 (state, observe, invariants) |
| FR-M1–M4 (session) | E5 / T5.1.1 |
| FR-R1 (ruleset) | E1 / T1.3.3 + E2/E4 tasks (fields as used) |
| FR-E1–E2 (errors & invariants) | across E3–E4 tasks; final sweep E6 / T6.2.2 |
| NFR-1/2 + AC-9 (determinism, replay, fuzz) | E6 / T6.2.1 |
| NFR-3 (fixtures) | E2–E5 fixtures + E6 / T6.1.2 |
| NFR-4 (serde) | E6 / T6.1.1 |
| NFR-5 (performance, soft target) | E6 / T6.2.1 (the sim, `examples/sim.rs`) |
| NFR-6 (quality bar) | E0 / T0.1.1; final pin in E6 / T6.2.2 |
| NFR-7 (information hiding) | E3 / T3.2.1 (the `observe` surface); E4 / T4.1.1–T4.2.1 (claim/kong observations); E6 / T6.1.1 (the wire privacy pin) |
| NFR-8 (documentation) | across epics (module docs as tasks land); final form E6 / T6.2.2 (crate-doc mini-game doctest, README quickstart, invariant audit) |
