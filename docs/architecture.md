# sikwu architecture — Hong Kong (Cantonese) mahjong engine

High-level design for a Rust engine that implements Hong Kong (Cantonese,
廣東) mahjong on the full 144-tile set: 136 playable tiles (108 suited,
28 honors) plus 8 flower/season bonus tiles (one each). The engine keeps
the authoritative state of a game, accepts commands from player clients,
and tracks the full board: the wall (deck), each player's discard river,
concealed hands, exposed melds, and exposed flowers.

Status: **proposal** — resolves the open design decisions in
`docs/project_context.md` (marked below) and opens a small number of new
questions at the end. Sources for the rules: Wikipedia "Hong Kong mahjong
scoring rules", Mahjong Logbook HK rules guide, mahjongwiki, HKMA rules
references (see "Rules references").

## 1. Goals and non-goals

**Goals**

- A pure, deterministic, synchronous game engine: `state + command → new
  state + events`, no I/O, no threads, no hidden RNG.
- A well-defined **command surface** that player clients invoke to play
  their turn (discard, chow, pung, kong, win, pass).
- A per-player **observation** so clients never see other players' hands
  (information hiding is a property of the API, not a convention).
- Pluggable, testable **fan scoring** with house-rule configuration
  (minimum faan, cap, spicy table, payer model, and the common
  Cantonese house rules).
- Full **replay and testability**: a game is a pure function of
  (ruleset, wall, command stream).

**Non-goals (v1)**

- Networking/transport (WebSocket, JSON-lines server) — a later thin
  wrapper crate; the core must stay transport-free.
- AI opponents.
- Matchmaking, accounts, persistence beyond replay logs.
- 3-player variants, 16-tile variants, Riichi, MCR.

## 2. Resolved decisions (from `project_context.md`)

| # | Decision | Resolution |
|---|----------|-----------|
| 1 | Ruleset | **Hong Kong / Cantonese**, full 144-tile set with 8 flowers, 3-faan minimum by default, faan-based scoring with spicy payout tables. |
| 2 | Scope | **Command-driven library engine** for player clients: state machine + command protocol + scoring. No AI in v1. |
| 3 | Determinism | **Injectable wall.** All randomness (dice, shuffle, seat draw) happens *outside* the engine; `begin_hand` receives an ordered 144-tile wall. No `rand` in the core crate. |
| 4 | Testing | **Golden fixtures** under `testdata/` (seeded deal + scripted commands → expected events, faan, payouts) plus invariant and per-fan unit tests (details in §10). |
| 5 | Crate layout | **Single crate `sikwu`** with module boundaries (`tile`, `wall`, `hand`, `scoring`, …). A workspace split (or a separate `sikwu-server`) only when a transport or second ruleset appears. |

## 3. System overview

```
                 ┌────────────────────────────────────────────┐
   player 0      │                 sikwu (core)               │
   client ──────►│  ┌──────────┐   command  ┌──────────────┐  │
                 │  │ Observ.  │◄──────────│   Engine      │  │
   player 1      │  │ (per-    │  events    │ (state       │  │
   client ──────►│  │  seat    │───────────►│  machine)    │  │
                 │  │  view)   │            └──────┬───────┘  │
   player 2      │  └──────────┘                   │          │
   client ──────►│        ▲                        ▼          │
                 │        │              ┌────────────────┐   │
   player 3      │        └──────────────│   GameState    │   │
   client ──────►│    observe(seat)      │ wall, rivers,  │   │
                 │                       │ hands, melds,  │   │
                 │                       │ flowers, phase │   │
                 │                       └────────────────┘   │
                 │  scoring/ (fans, payout, penalties)        │
                 └────────────────────────────────────────────┘
                            ▲
                            │ (later, out of v1 scope)
                     sikwu-server: transport (WebSocket / JSON lines),
                     one Engine per table, per-seat connections
```

- One `Engine` = one table. It processes one **hand** (one deal through
  resolution) at a time.
- A thin `Match` layer (§12) tracks cumulative scores, dealer rotation,
  and the prevailing wind across hands.
- The wire format (JSON) is serde on the command/event/observation
  types; transport is deliberately not part of the core.

## 4. Module layout (single crate)

```
src/
├── lib.rs          # re-exports, crate-level invariants documented here
├── tile.rs         # TileKind (42 kinds), TileId (0..144), kind↔id maps
├── wall.rs         # Wall: 144-tile order, head/tail pointers, live/dead split
├── deal.rs         # dealing (12+1 jump), flower-replacement passes
├── hand.rs         # concealed hand multiset, win/tenpai detection, decomposition
├── meld.rs         # Meld: chow / pung / kong (concealed|open|added), provenance
├── player.rs       # seat, seat wind, concealed hand, melds, flowers, score
├── rules.rs        # Ruleset (all house-rule configuration, §7)
├── state.rs        # GameState: the complete board + phase
├── phase.rs        # Phase state machine (§5)
├── command.rs      # Command enum + legality checks
├── claims.rs       # claim collection, priority, multiple wins, boat rule
├── engine.rs       # Engine: begin_hand / apply / observe
├── session.rs      # Match: scores, dealer rotation, prevailing wind
└── scoring/
    ├── mod.rs      # score_win() entry point
    ├── fans.rs     # fan definitions as data: predicate + value + exclusions
    ├── decompose.rs# hand decomposition (4 sets + pair, special hands)
    ├── payout.rs   # faan → points (spicy), payers, base stake
    └── penalties.rs# false win, liability (大三元/十二章 etc.)
testdata/           # golden fixtures (JSON), one directory per test game
```

Dependencies: `serde` (+ `serde_json` for fixtures), `thiserror` for
`CommandError`/engine errors. No other runtime deps in v1; `rand` only in
dev-dependencies / a `wall-tools` example for generating fixture walls.

## 5. The state machine

One logical turn is split into explicit phases (modeled on the `riichi`
crate's "one state per turn" simplification, extended for Cantonese
flowers and robbing the kong):

```
              begin_hand (wall, dealer, rules)
                         │
                         ▼
                 ┌───────────────┐
                 │  Dealing      │  engine-internal: 3×4-tile rounds +
                 │  + flowers    │  jump, then flower passes (tail draws)
                 └───────┬───────┘
                         │  (all flowers exposed & replaced)
                         ▼
        ┌───────────────────────────────────────────────┐
        │                 InTurn { seat }                │◄───┐
        │  seat holds 14 tiles (drawn, or post-kong/     │    │
        │  flower replacement); client chooses:          │    │
        │   • discard(t)      • kong(concealed|added)    │    │
        │   • tsumo()  (validate shape + min faan)       │    │
        └──────┬───────────────────────────┬────────────┘    │
               │ discard(t)                │ kong(concealed| │
               ▼                           │  added)         │
        ┌──────────────┐          ┌─────────────────┐        │
        │ ClaimsOpen   │          │ RobKongClaims   │        │
        │ { discard,   │          │ { tile, konger, │        │
        │  eligible }  │          │  added }        │        │
        │              │          │ (others may rob)│        │
        └──────┬───────┘          └───────┬─────────┘        │
   each eligible client sends            │ resolved          │
   chow/pung/kong/ron/pass (a win        │ (pass-all): the   │
   claim resolves immediately, D7;       │ kong forms and its│
   otherwise all must answer)            │ tail replacement  │
               │ resolved                │ draw happen within│
               ▼                         │ the step, then    │
        ┌──────────────┐                 │ InTurn { konger }─┘
        │  next turn:  │
        │  if no claim │
        │  draw for    │  (a flower drawn here is auto-exposed +
        │  next seat → │   tail-replaced inside InTurn, no client input)
        │  InTurn      │
        └──────┬───────┘
               │ last live-wall tile drawn, or last discard made
               ▼ (no win claimed)
        ┌──────────────┐
        │   Terminal   │  Win { winner, tile, source, fans, payout }
        │              │  | Draw
        │              │  | FalseWin { offender, penalty, replay? }
        └──────────────┘
```

Key behaviors (all Cantonese-specific, all pinned by tests):

- **The deal** consumes exactly 53 head draws: three rounds of
  four-tile packets (48 tiles) plus the "jump" block of five tiles — the
  dealer takes the 1st and 5th, South/West/North one each — leaving the
  dealer with 14 tiles and the others with 13.
- **Flowers never enter a hand.** Drawn at deal or during play, a flower
  is immediately exposed on its owner's flower rack and a replacement is
  drawn from the **tail** (kong end) of the wall. Post-deal flower
  replacement runs in seat order from the dealer; if a replacement is
  itself a flower, remaining players finish their first pass before a
  second pass starts. During play the replacement happens in the middle
  of the turn (draw flower → replace → continue with your action).
- **Claims** on a discard: chow (left player only), pung, open kong,
  ron — any of them. Priority: **win > pung/kong > chow**. Multiple
  winners: configurable — 一炮多響 (all win) or 截糊 (nearest in
  counter-clockwise order from discarder wins).
- **Chow windows**: a chow command specifies the actual 3-tile run (the
  engine verifies it includes the discard and the other two tiles are in
  the claimant's hand).
- **Kongs** always draw a replacement from the tail. You may not declare
  a kong on the same turn you chowed or punged (it must come after your
  own draw). An **added kong** (pung + 4th tile) can be **robbed**: the
  other three may ron the added tile; the konger then counts as the
  discarder. Concealed kongs are not robable (configurable exception for
  thirteen-orphans under HKMA rules).
- **Boat rule (過水)**: if a player passes on a winning discard, that
  player may not ron the *same tile kind* again within the same
  go-round (一巡). The engine tracks per-seat "passed kinds" for the
  current lap and clears it when the lap completes.
- **Last tile / last discard**: drawing the final live-wall tile or a
  win on the final discard is valid and scores the 海底撈月 faan;
  otherwise the hand ends in a draw.
- **False win (詐糊)**: a win command that fails validation (shape or
  minimum faan) is a penalty, not a no-op — configurable penalty (pay
  cap to all three, or one 例牌 deducted), and the hand replays with the
  same wall. The engine emits a `FalseWin` event; the match layer
  re-deals.
- **Dead hand (相公)**: because the engine performs all replacements
  automatically, tile-count corruption is structurally prevented; the
  engine still asserts hand sizes (13/14) as invariants at every
  transition and treats violations as internal errors (bugs), not
  player errors.

## 6. Core types (signatures, not full code)

```rust
// tile.rs
enum Suit { Dots, Bamboo, Characters }
enum Honor { E, S, W, N, Red, Green, White }
enum Flower { Spring, Summer, Autumn, Winter, Plum, Orchid, Chrysanthemum, Bamboo }
enum TileKind { Suited(Suit, u8 /*1..9*/), Honor(Honor), Flower(Flower) }
struct TileId(u16);              // 0..144; kind() -> TileKind; 34 kinds ×4 + 8 singles
enum Seat { E, S, W, N }         // also used as the 4-player index

// wall.rs
struct Wall {
    tiles: [TileId; 144],        // index 0 = first head draw;
                                 // last `dead` entries = dead wall (tail draws)
    head: usize,                 // next live draw
    tail: usize,                 // next replacement draw
    dead: usize,                 // dead-wall size (Ruleset; default 14)
}
// draw_head() -> Result<TileId, WallExhausted>; draw_tail() -> TileId

// state.rs
struct GameState {
    rules: Ruleset,
    round_wind: Honor,
    players: [Player; 4],        // seat-indexed
    wall: Wall,
    discards: [Vec<TileId>; 4],  // each player's river, in order
    phase: Phase,
    lap: u8,                     // go-round counter (for the boat rule)
    passed_wins: [BTreeSet<TileKind>; 4],
    seq: u64,                    // monotonic step counter (ordering + replay)
}

enum Phase {
    InTurn { seat: Seat },
    ClaimsOpen { discard: TileId, from: Seat, eligible: [bool; 4] },
    RobKongClaims { tile: TileId, konger: Seat },
    Terminal(Outcome),
}

// command.rs — the client-facing surface (§8)
enum Command { Discard{..}, Chow{..}, Pung{..}, Kong{..}, Win{..}, Pass{..} }

// engine.rs
struct Engine;
impl Engine {
    fn begin_hand(&mut self, setup: HandSetup) -> Result<Events, Error>;
    fn apply(&mut self, cmd: Command) -> Result<Events, CommandError>;
    fn observe(&self, seat: Seat) -> Observation;   // per-player view only
    fn state(&self) -> &GameState;                  // full state (server-side only)
}
struct HandSetup { rules: Ruleset, round_wind: Honor, dealer: Seat,
                   wall: [TileId; 144], scores: [i32; 4] }
```

- `apply` validates the command against (a) the current phase, (b) the
  sender's seat, and (c) the content (tile in hand, chow window legal,
  claim eligibility). Failures return `CommandError::{WrongPhase,
  NotYourTurn, InvalidTile, ClaimUnavailable, BelowMinimumFaan,
  BoatRuleBlocked, HandSizeInvariant, …}` — never a panic, never a
  silent ignore.
- `Events` is a small `Vec<Event>` (a single command may produce several,
  e.g. a flower replacement chain, or a kong + replacement +
  claims-open for a rob).

## 7. `Ruleset` — every house rule is a field

```rust
struct Ruleset {
    min_fan: u8,                  // default 3 (起糊)
    fan_cap: u8,                  // default 13; commonly 8 or 10 (封頂)
    spicy: Spicy,                 // Full (2^fan) | Half (doubles every 2 faan >4)
    base_points_3_fan: i32,       // 8 (二五雞) | 16 (五一) | 32 (一二蚊)
    ron_payer: RonPayer,          // DiscarderAll (全銃, default) | DiscarderHalf (半銃)
    dealer_stays_on_draw: bool,   // default true (home tables)
    multiple_winners: bool,       // true = 一炮多響, false = 截糊
    seven_pairs: bool,            // default true (played by most HK tables)
    concealed_kong_breaks_concealed: bool,  // false (home) vs true (HKMA)
    orphans_may_rob_concealed_kong: bool,   // HKMA exception, default true
    liability: Liability,         // which hands trigger 包牌 (see §9.3)
    dead_wall: usize,             // default 14 for 144 tiles
    false_win_penalty: FalseWin,  // PayCapToAll | OneLimitHand
    boat_rule: bool,              // default true (過水)
    claim_dealers_first_discard: bool, // default true; some tables forbid
}
```

Defaults follow the most common home-table Cantonese rules; every field
is documented with its source. The scoring code reads *only* the
`Ruleset` — no hard-coded variant behavior.

## 8. Command surface (what clients invoke)

| Command | When legal | Effect |
|---|---|---|
| `Discard { by, tile }` | `InTurn`, `by` is the in-turn seat, tile in concealed hand (the 14th) | Tile to river; phase → `ClaimsOpen` (or next turn if no one *can* claim — eligibility is computed, not predicted) |
| `Tsumo { by }` | `InTurn`, `by` in turn, hand validates **and** reaches `min_fan` | Hand ends in a self-drawn win (1 faan 自摸; extra faan if win-on-kong/last-tile) |
| `Kong { by, kind: Concealed \| Added, tile }` | `InTurn`, `by` in turn; Concealed: 4 of a kind in concealed hand; Added: exposed pung of `tile` + 4th tile drawn | Meld exposed; tail replacement drawn; back to `InTurn` (Added: first a `RobKongClaims` phase for the other three) |
| `Pass { by }` | `ClaimsOpen` / `RobKongClaims`, `by` eligible and not yet answered | Records the pass (feeds the boat rule for wins); when all eligible have answered, resolve |
| `Chow { by, run: [TileKind; 3] }` | `ClaimsOpen`, `by` is the seat immediately after the discarder in turn order (the discarder sits to the claimant's left, FR-P4), `run` contains the discard, other two tiles in hand | Chow meld (left-claim only); in-turn seat becomes `by`; no draw (discard next) |
| `Pung { by }` | `ClaimsOpen`, `by` eligible, pair of the discard in hand | Pung meld; `by` discards next |
| `Kong { by, kind: Open }` | `ClaimsOpen`, `by` eligible, triplet of the discard in hand (and not already an exposed pung) | Open kong meld; tail draw; `by` back to `InTurn` |
| `Win { by }` (ron) | `ClaimsOpen` / `RobKongClaims`, `by` eligible, hand + discard validates & reaches `min_fan`, not blocked by boat rule | Hand ends in a discard win; the discarder (or konger) is the "dealer-in" (出銃) for payment and liability |

Design notes:

- Commands carry `by` because a real server multiplexes several
  connections per table; the engine is connection-agnostic.
- Claim resolution is **collect-then-commit**: the engine holds the
  discard until every eligible player has answered (or a win claim
  arrives, which short-circuits and cancels lower claims). This keeps
  the engine a pure function of the command stream and matches the
  physical rule that a discard is claimable "at the moment it is
  discarded, until the next player draws".
- Read-only queries for client UIs (no state change):
  `legal_commands(seat) -> Vec<Command>` (everything the seat may send
  right now — drives buttons in a client) and
  `tenpai(seat) -> Vec<TileKind>` (winning tiles, respecting `min_fan`).
  Both are pure derivations from `observe(seat)`.

## 9. Scoring pipeline

`score_win(WinContext, Ruleset) -> Payout`, where `WinContext` carries:
completed hand (concealed tiles + melds with provenance), winning tile,
source (`Tsumo | Ron{discarder} | KongRob{konger} | KongReplacement |
KongOnKong | LastWallTile | LastDiscard | Heavenly | Earthly`),
seat/round winds, the winner's exposed flowers, and the wall position.

1. **Decompose** the 14 tiles into candidate shapes: standard
   4-sets+1-pair (recursive over the sorted multiset — the state space is
   tiny), plus special shapes (seven pairs, thirteen orphans, nine
   gates, all-kongs). Score the **best** decomposition.
2. **Collect fan** from the data-driven fan table (`fans.rs`): each fan
   is `(name, value, predicate, exclusions)`.
   - *Hand fan*: all-chows 1, all-pungs 3, mixed one suit 3, full flush 7,
     mixed orphans 1, small dragons 5, great dragons 8, small winds 6,
     seven pairs 4, and the limit hands (all honors 10, four concealed
     pungs 10, all orphans 10, nine gates 10, great winds 13, all kongs
     13, thirteen orphans 13, heavenly/earthly hand 13).
   - *Wind & dragon fan*: seat wind 1, prevailing wind 1 (double wind = 2),
     each dragon pung 1.
   - *Flower fan*: no flowers 1, flower of own wind 1 (正花), season of own
     wind 1, all flowers 2 / all seasons 2 (not stacked with the
     own-wind variants). (Optional house rule: 7 flowers = instant 3-faan
     win, 8 = 13 faan — off by default.)
   - *Winning-condition fan*: self-pick 1, fully concealed 1 (門前清, not
     for inherently concealed hands), rob-kong 1, last-tile 1,
     win-on-kong 1 (implies self-pick), win-on-kong-of-kong 8, heavenly
     hand 13, earthly hand 13.
   - *Exclusions*: full flush subsumes mixed one suit; great/small
     dragons subsume their dragon-pung fan; limit hands are scored on
     hand + winning-condition fan only (no wind/dragon/flower fan).
3. **Clamp**: `total = min(total, fan_cap)`; a win below `min_fan` is
   rejected (it is a `CommandError` at apply time, or a false-win
   penalty if declared in error).
4. **Convert to points**: `points = spicy_table[total] × (base_points_3_fan / 8)`.
   - Full spicy: `2^fan` (0→1, 3→8, 13→8192).
   - Half spicy: same to 4 faan, then doubles every two faan, odd faan =
     1.5× previous (3→8, 5→24, 13→384).
5. **Distribute** (zero-sum; computed in exact **quarter-point units**
   internally so `DiscarderHalf` splits at low faan are never rounded —
   `base_points_3_fan` is validated to be a multiple of 4, which the
   standard stakes 8/16/32 satisfy):
   - Ron + `DiscarderAll`: discarder pays full.
   - Ron + `DiscarderHalf`: discarder pays half, the other two pay
     quarters.
   - Tsumo: each of the other three pays half the base amount
     (winner receives 1.5× total).
   - Penalties (§9.3) can redirect self-drawn payments to the liable
     player.
6. **Record**: `Payout { fans: Vec<FanItem>, total_fan, points,
   transfers: [i32; 4] }` — the full fan breakdown is part of the event
   so clients can render the score sheet and tests can pin it exactly.

### 9.1 Heavenly / earthly hand

Heavenly (天糊): the dealer wins on the initial deal (before any
discard). Earthly (地糊): a non-dealer wins on the dealer's first
discard. Both are 13-faan limit hands; the engine detects them from
`seq`/turn position, no client input involved.

### 9.2 Flower scoring details

Flowers are owned by whoever exposed them (tracked in the player's
flower rack). 正花 (own wind): a flower whose number matches the winner's
seat wind (East=1, South=2, West=3, North=4) — for seasons the
spring/summer/autumn/winter number; for flowers plum=1 … bamboo=4.

### 9.3 Penalties and liability (包牌)

- **False win**: declaring a non-winning hand → penalty per
  `Ruleset::false_win_penalty`; the hand replays with the same wall.
- **Liability** (self-drawn wins only; on ron the discarder still pays)
  uses meld provenance (`Meld { tile, source: Option<Seat> }`, where
  `source` is the seat that discarded the claimed tile; melds are kept in
  completion order). Default set (HKMA-style):
  - *Great dragons*: let T be the winner's **last-completed** dragon
    pung. If T was completed by claiming a discard, that discarder pays
    the full self-drawn amount in place of the three-way split. If T was
    completed by a draw (concealed), no liability — the standard split
    applies. (Assumption A8 — see open question Q8.)
  - *Twelve-tile liability (十二章)*: for a full-flush self-draw whose
    fourth (last-completed) same-suit set is exposed, the discarder of
    the tile that completed it pays the full amount.
  - Optional home extensions (off by default): great winds, all honors,
    full flush.

## 10. Testing strategy

- **Golden fixtures** (`testdata/<name>/`): `wall.json` (seeded,
  committed), `commands.json` (full command stream), `expected.json`
  (events + terminal outcome + fan breakdown + transfers). One fixture
  per interesting behavior: a plain win, each claim type, a rob-kong, a
  boat-rule block, a false win, a draw, a limit hand, each penalty.
  Fixtures are the source of truth for the rules (domain review checks
  them, not comments).
- **Per-fan unit tests**: one test per fan in the table with a concrete
  hand — the fan list is data, so a test generator can assert every
  entry has coverage.
- **Invariants** (asserted at every engine transition in debug builds):
  tile conservation (144 tiles accounted for across wall + hands +
  rivers + melds + flowers), hand sizes 13/14, zero-sum score transfers,
  flowers never in concealed hands, exactly one in-turn seat.
- **Determinism property test**: same `HandSetup` + same command stream
  → byte-identical event stream; two independent runs replay to the same
  terminal state.
- **Fuzz**: a `no_std`-free integration fuzz (cargo-fuzz, dev-only) feeds
  random-but-seeded command streams (including illegal ones) and asserts
  the engine never panics, invariants hold at every step, and illegal
  commands always produce `CommandError`.
- Verification bar per `docs/orchestration_notes.md`: `cargo build`,
  `cargo test`, `cargo clippy` (zero warnings), `cargo fmt`.

## 11. Information hiding (the observation API)

`Engine::observe(seat) -> Observation` is the only way a client sees the
game:

```rust
struct Observation {
    seat: Seat,
    dealer: Seat,                    // FR-B3
    round_wind: Honor,
    phase: PhasePublic,              // whose turn / what's claimable / terminal?
    hand: Vec<TileId>,               // ONLY this seat's concealed tiles
    winner_hand: Option<Vec<TileId>>,        // terminal reveal (first winner / false-winner)
    winner_hands: Option<Vec<RevealedHand>>, // terminal reveal, one entry per winner (FR-V5)
    melds: Vec<MeldView>,            // per-seat view of all four players' melds
    rivers: [Vec<TileId>; 4],        // all discard rivers (public)
    flowers: [Vec<Flower>; 4],       // all exposed flowers (public)
    wall: { live_remaining: usize, dead_remaining: usize },
    current_discard: Option<(Seat, TileId)>,  // while ClaimsOpen
    my_claims: Vec<ClaimOption>,     // what THIS seat may send right now
    scores: [Points; 4],             // quarter points (exact, no rounding)
    seq: u64,
}
```

Two opacity rules are pinned by tests:

- Other seats' **concealed tiles** appear in no public type; the
  compiler enforces this because `Observation` is built by a single
  `observe` function that has no access to other hands by construction
  (it takes `seat` and picks).
- **Concealed kongs**: `MeldView.tile` is `Option<TileKind>` — a
  concealed kong is `None` for the other three seats and `Some` for its
  owner; open/added kongs and chows/pungs are always public. During a
  robbed-concealed-kong claim (thirteen orphans), the tile remains
  `None` to non-orphans; eligibility is computed engine-side.

A test asserts a serialized observation for seat X contains no tile kind
that only seat Y could know in a crafted scenario (including a concealed
kong).

**Event visibility.** Events never carry private tiles: a draw or a
kong/flower replacement is announced without the tile
(`Event::Drew { by }`); the tile itself is visible only in the drawer's
own `Observation`. Public events (discards, claims, melds, wins,
flowers, terminal outcomes) carry their data for all seats.

## 12. Session layer (multi-hand match)

`Match` owns what survives a hand: cumulative `scores`, the dealer seat,
the prevailing wind, and hand count. After a terminal `Outcome`:

- Dealer win → dealer stays (連莊, no extra faan in Cantonese).
- Non-dealer win → deal passes counter-clockwise.
- Draw → dealer stays iff `Ruleset::dealer_stays_on_draw`.
- Once all four players have dealt, the prevailing wind advances
  (East round → South → West → North); a full game = one 東 (4 rounds,
  ≥16 hands).

`Match` is a small pure state machine over `Outcome`s; it calls
`Engine::begin_hand` with the next `HandSetup`. v1 exposes it as a
convenience wrapper, not a required layer (a test can drive a single
hand without it).

## 13. Later transport (out of v1, designed for)

The command/event/observation types are `serde`-serializable JSON. A
future `sikwu-server` binary maps transport frames 1:1 onto them — the
shape proven by the MJAI protocol (server pushes events, clients send
small command JSON, one connection per player receiving only its
`Observation`). One `Engine` per table, serialized behind a single task
or mutex; no engine change needed because `apply` is synchronous and
deterministic.

## 14. Rules references

- Wikipedia, *Hong Kong mahjong scoring rules* (fan tables, spicy
  tables, payer models, penalties).
- Mahjong Logbook, *How to play Hong Kong mahjong* (full game flow:
  seats, dice, wall break, dealing, flower passes, claims, boat rule,
  liability, dealer rotation).
- mahjongwiki.com, *Hong Kong mahjong rules* (tile set, flow summary).
- hkmahjong.org (HKMA rules — competition variant: concealed kong breaks
  門前清, dealer doesn't stay on draw, orphans rob concealed kong, 10-faan
  cap).
- `riichi` crate (docs.rs) — reference architecture: State/Action/
  Reaction, injected wall, serde + history for replay.
- MJAI protocol (mjai.app) — reference wire protocol for
  server-driven commands + events.

## 15. Milestones (suggested task order)

Each milestone is independently verifiable against the bar in §10.
Ordering note: the win path (tsumo/ron) depends on minimum-faan
validation, so the **scoring core precedes the engine win path** —
scoring is the largest rules-risk area and is the most testable in
isolation (pure functions over static hands). Full task breakdown with
per-task acceptance criteria: `docs/tasks.md`.

1. **M0 — Bootstrap**: crate scaffolding, lint bar pinned.
2. **M1 — Model core**: `tile`, `wall`, `hand` (multiset), `meld`,
   `rules` (Ruleset), invariants + conservation primitives. *Acceptance*:
   the 144-tile model is exact; wall head/tail streams never cross.
3. **M2 — Scoring core** (pure): decomposition (standard + special
   shapes), full fan table with exclusions/limits/cap/minimum, spicy
   payout with exact quarter-point splits, penalties + liability.
   *Acceptance*: one test per fan; a published worked example (二五雞,
   3 faan, self-drawn 12/4/4/4) matches exactly.
4. **M3 — Engine & turn loop**: `GameState`/`Phase`/`Engine`,
   observation with information hiding, deal + flower passes, discard →
   draw loop, tsumo win (validated), false win, draw at exhaustion.
   *Acceptance*: a no-claim seeded game runs to `Draw` with the exact
   expected turn count; observations hide other hands.
5. **M4 — Claims & kongs**: chow/pung/kong/ron, priority, multiple-
   winner modes, rob-kong, boat rule, kong-replacement turns, last-
   tile/last-discard and heavenly/earthly handling, liability on wins.
   *Acceptance*: one golden fixture per behavior.
6. **M5 — Session & queries**: `Match` (dealer rotation, prevailing
   wind, false-win replay, cumulative scores), `legal_commands`,
   `tenpai`.
7. **M6 — Protocol & hardening**: serde on the public surface with
   stable names, end-to-end golden game fixtures, determinism test,
   fuzz harness, docs, final clippy sweep.

## 16. Open questions (for the human)

Each states the assumption that would be made if left unanswered.

- **[Q1] Canonical fan table.** Several published HK fan tables differ
  in details (seven pairs standard or not; nine gates at 10 vs not
  played; all-flowers as 2 faan vs 1 per flower; HKMA's 10-faan cap vs
  13). **Assumption if unanswered**: the Wikipedia "Hong Kong mahjong
  scoring rules" table as written in §9, with the HKMA-specific
  differences behind `Ruleset` flags (seven pairs on, cap 13).
- **[Q2] Dead wall size.** 14 tiles is the common convention for a
  144-tile wall; some tables use 13+1. **Assumption**: 14, configurable
  via `Ruleset::dead_wall`.
- **[Q3] Dice and seat draw in v1.** The physical ritual (drawing wind
  tiles for seats, three dice for dealer and wall break) is
  player-facing setup, not game logic. **Assumption**: `begin_hand`
  accepts dealer + pre-ordered wall; a small optional `dice` utility
  (seeded) can be added later for flavor.
- **[Q4] Liability scope.** Default = HKMA (great dragons + twelve-tile)
  with optional home extensions (great winds, all honors, full flush)
  behind flags. **Assumption**: as stated, extensions off by default.
- **[Q5] Seven pairs and kongs.** Some seven-pairs tables disallow kongs
  in the hand; most HK tables allow it. **Assumption**: kongs allowed,
  configurable.
- **[Q6] Claim on the dealer's first discard.** Some tables forbid
  claims on it. **Assumption**: claims allowed (configurable flag).
- **[Q7] 一炮多響 vs 截糊 default.** **Assumption**: multiple winners
  allowed (一炮多響), configurable — it is the more common home-table
  rule and friendlier for a multi-client engine.
- **[Q8] Great-dragons liability algorithm.** "The player who gave up
  the third dragon pung pays" admits two readings (the one who exposed
  a dragon pung — which is arithmetically impossible in a great-dragons
  win, since the winner holds all nine dragon tiles — vs. the one who
  discarded the tile the winner claimed to complete the third dragon
  pung). **Assumption (A8)**: the latter — on a self-drawn great-
  dragons win, if the last-completed dragon pung was completed by
  claiming a discard, that discarder pays the full amount; if it was
  completed by a draw, the standard three-way split applies.
