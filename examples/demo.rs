//! A scripted walkthrough of the sikwu engine (Epic 5).
//!
//! Plays three complete hands on fixed, labeled walls — the same
//! walls the T3.2.2/T3.2.3 acceptance tests pin — and prints the
//! full story of each: the deal, a peek at what different seats
//! may see, the event stream, and the terminal outcome with its
//! faan breakdown and point transfers. The discards in those three
//! hands are driven on the no-claim path: if a discard opens a
//! claims phase (Epic 4) the walkthrough passes through it.
//!
//! After the three no-claim hands, a claims section drives five
//! short scenarios — a pung, a chow, a ron, the boat rule, and an
//! open kong — through the live claims phase, each printing the
//! observations that prove the claim landed.
//!
//! Then the match layer: a six-hand match through `Match` (a dealer
//! win that stays, a false win whose penalty is recorded and whose
//! replay re-issues the same hand from the post-penalty scores, and
//! draws walking the deal around until the wind advances), and the
//! read-only queries — `tenpai` (the min-fan-respecting wait set)
//! and `legal_commands` (the per-phase command projection).
//!
//! The engine is deterministic: a game is a pure function of the
//! ruleset, the wall, and the command stream. No RNG, no I/O.
//!
//! Run with: `cargo run --example demo`

#![warn(clippy::all, clippy::perf, clippy::style, clippy::correctness)]

use std::fmt::Write as _;

use sikwu::Match;
use sikwu::command::{Command, KongKind};
use sikwu::engine::{Engine, HandSetup};
use sikwu::event::{Event, EventKind};
use sikwu::hand::{Hand, Seat};
use sikwu::meld::MeldKind;
use sikwu::observation::{ClaimOption, MeldView};
use sikwu::phase::{Outcome, Phase, PhasePublic};
use sikwu::rules::Ruleset;
use sikwu::scoring::payout::Points;
use sikwu::tile::{Honor, TileId, TileKind};

/// A labeled wall with the given position swaps applied in order
/// (the same helper the acceptance tests use — the walls below are
/// documented above each swap list in `src/engine.rs`).
fn swapped_wall(swaps: &[(usize, usize)]) -> [TileId; 144] {
    let mut wall = TileId::all();
    for &(a, b) in swaps {
        wall.swap(a, b);
    }
    wall
}

/// The ron fixture (the same wall the ron acceptance test pins):
/// South's 13-tile hand (2d, 3d, 4d, 5d, 6d, South×3, Red×3, 9d×2)
/// completes to 1-2-3d, 4-5-6d, South pung (seat wind), Red pung,
/// 9-9d pair on East's 1d — concealed hand + seat wind + red
/// dragon = 3 faan, the minimum. East keeps a 1d (his first kind);
/// no other seat may claim the 1d.
const RON_FIXTURE: [(usize, usize); 11] = [
    (5, 8),
    (6, 12),
    (7, 16),
    (21, 112),
    (22, 113),
    (23, 114),
    (36, 124),
    (37, 125),
    (38, 126),
    (39, 32),
    (49, 33),
];

fn setup(rules: Ruleset, round_wind: Honor, wall: [TileId; 144]) -> HandSetup {
    HandSetup {
        rules,
        round_wind,
        dealer: Seat::East,
        wall,
        scores: [Points::new(0); 4],
    }
}

/// The seat currently in turn (the demo only drives live hands).
fn in_turn(engine: &Engine) -> Seat {
    match engine.state().phase {
        Phase::InTurn { seat, .. } => seat,
        _ => panic!("the hand has already ended"),
    }
}

/// The first kind the in-turn seat holds (a deterministic discard,
/// the same convention the acceptance tests use).
fn first_kind(engine: &Engine, seat: Seat) -> TileKind {
    engine.state().players[seat.index()]
        .hand
        .iter()
        .next()
        .expect("the in-turn seat holds a tile")
        .0
}

/// Pass through an open claims phase: every eligible, not-yet-
/// answered seat passes (in seat order) until the phase closes —
/// the discard stands and the next seat draws.
fn pass_open_claims(engine: &mut Engine) -> Vec<Event> {
    let mut events = Vec::new();
    while matches!(engine.state().phase, Phase::ClaimsOpen { .. }) {
        // Read the next eligible, not-yet-answered seat (dropping the
        // borrow before applying), then pass it.
        let next_seat = engine
            .state()
            .claims
            .as_ref()
            .and_then(|claims| {
                (0..4).into_iter().find_map(|i| {
                    let s = Seat::from_index(i).expect("a valid seat");
                    (claims.eligible[s.index()].any() && !claims.answered[s.index()]).then_some(s)
                })
            })
            .expect("an open claims phase has an eligible seat to pass");
        events.extend(
            engine
                .apply(Command::Pass { by: next_seat })
                .expect("a pass on an open claim is always legal"),
        );
    }
    events
}

/// One discard by the in-turn seat, with its events. If the discard
/// opens a claims phase (Epic 4), the demo narrates no-claim games, so
/// it passes through the phase: every eligible seat passes and the
/// game continues on the no-claim path.
fn discard_turn(engine: &mut Engine) -> (Seat, TileKind, Vec<Event>) {
    let seat = in_turn(engine);
    let tile = first_kind(engine, seat);
    let mut events = engine
        .apply(Command::Discard { by: seat, tile })
        .expect("a discard is always legal in turn");
    events.extend(pass_open_claims(engine));
    (seat, tile, events)
}

fn tiles(ids: &[TileId]) -> String {
    ids.iter()
        .map(|id| id.kind().to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A river (a seat's discard pile) in one line — "(empty)" if none.
fn river_str(river: &[TileId]) -> String {
    if river.is_empty() {
        "(empty)".to_string()
    } else {
        tiles(river)
    }
}

/// A seat's claim buttons in one line (in the FR-P2 priority order:
/// win, kong, pung, chow, pass) — or a dash when the seat may not
/// claim.
fn claims_line(claims: &[ClaimOption]) -> String {
    if claims.is_empty() {
        return "— (no claim)".to_string();
    }
    claims
        .iter()
        .map(|c| match c {
            ClaimOption::Chow { run } => format!("chow {} {} {}", run[0], run[1], run[2]),
            ClaimOption::Pung => "pung".to_string(),
            ClaimOption::Kong => "kong".to_string(),
            ClaimOption::Win => "win".to_string(),
            ClaimOption::Pass => "pass".to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// One exposed meld as it appears in an observation.
fn meld_str(m: &MeldView) -> String {
    let shape = match &m.kind {
        MeldKind::Chow(chow) => {
            let [a, b, c] = chow.tiles();
            format!("chow {a} {b} {c}")
        }
        MeldKind::Pung => "pung".to_string(),
        MeldKind::Kong { concealed } => {
            if *concealed {
                "kong (face-down)".to_string()
            } else {
                "kong (face-up)".to_string()
            }
        }
    };
    let mut s = match m.tile {
        Some(tile) => {
            if matches!(m.kind, MeldKind::Chow(_)) {
                format!("{shape}, claimed on {tile}")
            } else {
                format!("{shape} of {tile}")
            }
        }
        None => shape,
    };
    if let Some(from) = m.source {
        s = format!("{s} from {from:?}");
    }
    s
}

/// A public phase in one line (what an observation's `phase` holds).
fn phase_str(p: &PhasePublic) -> String {
    match p {
        PhasePublic::InTurn { seat, source } => format!("{seat:?} in turn (via {source:?})"),
        PhasePublic::ClaimsOpen { discard, from } => {
            format!("claims open — {from:?} discarded {}", discard.kind())
        }
        PhasePublic::Terminal(_) => "the hand is over".to_string(),
        _ => "(kong claims open)".to_string(),
    }
}

fn hand_str(hand: &Hand) -> String {
    hand.iter()
        .flat_map(|(kind, count)| std::iter::repeat_n(kind.to_string(), count as usize))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Points (quarter-point newtype) as a plain number: 24, -8, 8192.
fn pts(p: Points) -> String {
    let q = p.quarter_points();
    if q % 4 == 0 {
        (q / 4).to_string()
    } else {
        format!("{:.2}", p.to_json())
    }
}

fn describe_outcome(o: &Outcome) -> String {
    let mut out = String::new();
    match o {
        Outcome::Win { winners, transfers } => {
            for w in winners {
                let fans = w
                    .items
                    .iter()
                    .map(|(name, value)| format!("{name} {value}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(
                    out,
                    "WIN — {:?} wins with {} faan ({fans}) — {} points",
                    w.winner,
                    w.total,
                    pts(w.points)
                );
            }
            let _ = writeln!(
                out,
                "    transfers: {}",
                transfers
                    .iter()
                    .enumerate()
                    .map(|(i, t)| format!("{:?} {}", Seat::from_index(i).unwrap(), pts(*t)))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        Outcome::FalseWin { by, penalty } => {
            let _ = writeln!(
                out,
                "FALSE WIN (詐糊) — {by:?} declared a win that failed validation"
            );
            let _ = writeln!(
                out,
                "    penalty: {}",
                penalty
                    .iter()
                    .enumerate()
                    .map(|(i, t)| format!("{:?} {}", Seat::from_index(i).unwrap(), pts(*t)))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        Outcome::Draw => {
            let _ = writeln!(
                out,
                "DRAW — the wall was exhausted without a win; no score change"
            );
        }
    }
    out
}

fn describe_event(e: &Event) -> String {
    let text = match &e.kind {
        EventKind::HandStarted { dealer, round_wind } => {
            format!("hand starts — dealer {dealer:?}, round wind {round_wind:?}")
        }
        EventKind::FlowerExposed { by, flower } => format!(
            "{by:?} exposes the {flower:?} flower (the tail replacement it drew stays private)"
        ),
        EventKind::Drew { by } => format!("{by:?} draws a tile (the tile itself is private)"),
        EventKind::Discard { by, tile } => format!("{by:?} discards {tile}"),
        EventKind::Pung { by, tile, from } => {
            format!("{by:?} pungs the {tile} discarded by {from:?}")
        }
        EventKind::Chow { by, run, from } => format!(
            "{by:?} chows {} {} {} from {from:?}",
            run[0], run[1], run[2]
        ),
        EventKind::Kong { by, tile, from } => {
            format!("{by:?} kongs the {tile} discarded by {from:?}")
        }
        EventKind::ConcealedKong { by } => {
            format!("{by:?} declares a concealed kong (the konged kind stays private)")
        }
        EventKind::AddedKong { by, tile } => {
            format!("{by:?} adds the {tile} to its exposed pung (a face-up kong)")
        }
        EventKind::Terminal { outcome } => describe_outcome(outcome),
        _ => "(future event)".to_string(),
    };
    format!("  [step {:>2}] {text}", e.seq)
}

fn print_events(events: &[Event], indent: &str) {
    for e in events {
        for line in describe_event(e).lines() {
            println!("{indent}{line}");
        }
    }
}

fn section(title: &str) {
    println!();
    println!("════════════════════════════════════════════════════════════");
    println!("  {title}");
    println!("════════════════════════════════════════════════════════════");
}

/// Scenario 1 — the canonical tsumo (T3.2.3 acceptance 1):
/// East tsumos on a hand with exactly four fans (seat wind, red
/// dragon, self-drawn, concealed) — 4 faan = 16 points, the tsumo
/// split +24/−8/−8/−8.
fn scenario_tsumo_win() {
    section("Scenario 1 — a tsumo win (the canonical 4-fan hand)");
    // The labeled wall, remixed: East's deal slots hold 1d, East×3,
    // 2s, 3s, 1m, 2m, 3m, 6s, Red×3, plus the Bamboo flower in slot
    // 48 whose tail replacement (position 143) is the 4s — East
    // exposes exactly one flower, so no no-flowers fan. East's tsumo
    // draw (head position 56) is the second 6s: it completes the
    // pair. Round wind South: the East pung is the seat wind only.
    let wall = swapped_wall(&[
        (1, 108),
        (2, 109),
        (3, 110),
        (16, 40),
        (17, 44),
        (18, 72),
        (19, 76),
        (32, 80),
        (33, 57),
        (34, 124),
        (35, 125),
        (48, 143),
        (52, 126),
    ]);
    let setup = setup(Ruleset::default(), Honor::South, wall);

    let (mut engine, deal_events) = Engine::begin_hand(setup).expect("a valid setup");

    println!("Deal (East is the dealer and starts with 14 tiles):");
    for i in 0..4 {
        let seat = Seat::from_index(i).unwrap();
        let p = &engine.state().players[i];
        let flowers = if p.flowers.is_empty() {
            String::new()
        } else {
            format!(
                "  flowers: {}",
                p.flowers
                    .iter()
                    .map(|f| format!("{f:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        println!(
            "  {seat:?} ({} tiles): {hand}{flowers}",
            p.hand.iter().map(|(_, c)| c).sum::<u8>(),
            hand = hand_str(&p.hand)
        );
    }
    println!();
    print_events(&deal_events, "  ");

    println!();
    println!("  Information hiding — what each seat's observation contains:");
    let east = engine.observe(Seat::East);
    let north = engine.observe(Seat::North);
    println!("    East sees his own hand:  {}", tiles(&east.hand));
    println!(
        "    North sees only hers:    {}   (East's tiles never appear)",
        tiles(&north.hand)
    );
    println!(
        "    both see the same public state: wall {} live / {} dead, step {}",
        east.wall.live_remaining, east.wall.dead_remaining, east.seq
    );

    println!();
    println!("One full go-round of no-claim discards (each seat throws its first tile):");
    for _ in 0..4 {
        let (seat, tile, events) = discard_turn(&mut engine);
        println!("  {seat:?} discards {tile}");
        print_events(&events, "      ");
    }

    println!();
    println!("  East now holds 14 tiles and declares a tsumo:");
    let events = engine
        .apply(Command::Tsumo { by: Seat::East })
        .expect("the tsumo is legal in turn");
    print_events(&events, "  ");

    println!();
    println!("  Terminal reveal — the winner's full concealed hand becomes public");
    println!("  to every seat's observation (the sole privacy exception):");
    let revealed = engine
        .observe(Seat::North)
        .winner_hand
        .clone()
        .unwrap_or_default();
    println!("    North now sees the winner's hand: {}", tiles(&revealed));
}

/// Scenario 2 — the false win (T3.2.3 acceptance 2): South's tsumo
/// scores exactly 2 faan (self-drawn + concealed) — below the
/// 3-fan minimum — so the hand ends in a FalseWin with the default
/// penalty (PayCapToAll: the offender pays the 13-fan cap to each
/// of the other three).
fn scenario_false_win() {
    section("Scenario 2 — a false win (below the 3-fan minimum)");
    // The labeled wall, remixed: South's deal slots hold 1m×3,
    // West×3, North×3, 2s, 3s, 4s plus the Bamboo flower in slot 49
    // (replaced by the 4s from position 143). South's draw (head
    // position 53) is the second 4s — the completed hand (chow 234s,
    // chow 123m, West pung, North pung, 4s pair) scores exactly
    // self-drawn + concealed hand = 2 faan.
    let wall = swapped_wall(&[
        (36, 40),
        (37, 44),
        (38, 48),
        (4, 72),
        (5, 73),
        (6, 74),
        (7, 116),
        (20, 117),
        (21, 118),
        (22, 120),
        (23, 121),
        (39, 122),
        (49, 143),
        (53, 50),
    ]);
    let (mut engine, deal_events) =
        Engine::begin_hand(setup(Ruleset::default(), Honor::East, wall)).expect("a valid setup");
    print_events(&deal_events, "  ");
    let south = &engine.state().players[1];
    println!(
        "  South's deal ({} tiles): {}",
        south.hand.iter().map(|(_, c)| c).sum::<u8>(),
        hand_str(&south.hand)
    );

    println!();
    let (seat, tile, events) = discard_turn(&mut engine);
    println!("  {seat:?} discards {tile}");
    print_events(&events, "      ");

    println!();
    println!("  South draws and declares a tsumo — but the hand only scores 2 faan:");
    let events = engine
        .apply(Command::Tsumo { by: Seat::South })
        .expect("the tsumo is legal in turn (it just fails to win)");
    print_events(&events, "  ");
    println!("  (The hand ends here; the match layer applies the penalty and");
    println!("   replays the same hand with the same wall — FR-M4.)");
}

/// Scenario 3 — the exhaustion draw (T3.2.2 acceptance, AC-1):
/// nobody ever completes a hand; after 78 discards the live wall is
/// empty and the hand ends in a Draw.
fn scenario_exhaustion_draw() {
    section("Scenario 3 — a no-claim game played out to the wall");
    // The plain labeled wall (no flowers anywhere): the deal and
    // every turn draw are non-flowers.
    let wall = TileId::all();
    let (mut engine, deal_events) =
        Engine::begin_hand(setup(Ruleset::default(), Honor::East, wall)).expect("a valid setup");
    let mut events = deal_events;
    let mut shown = 0;
    while matches!(engine.state().phase, Phase::InTurn { .. }) {
        let (seat, tile, step_events) = discard_turn(&mut engine);
        if shown < 4 {
            println!("  {seat:?} discards {tile}");
            print_events(&step_events, "      ");
            shown += 1;
        }
        events.extend(step_events);
    }

    let state = engine.state();
    println!("  … (73 more discard steps) …");
    println!();
    // The final step emits the 78th discard and the terminal outcome.
    let tail = &events[events.len() - 2..];
    print_events(tail, "  ");

    println!();
    println!(
        "  Summary: {} events, {} total discards, {} laps, wall {} live / {} dead.",
        events.len(),
        [0, 1, 2, 3]
            .iter()
            .map(|&i| state.discards[i].len())
            .sum::<usize>(),
        state.lap,
        state.wall.live_remaining(),
        state.wall.dead_remaining()
    );
    println!("  Scores are unchanged: a draw pays nothing.");
}

/// Scenario 4 — a pung claim (FR-C5): East's first discard (1d) is
/// claimed by South, who holds the pair. The claimed tile leaves
/// East's river, the pung goes face-up with East as its source, and
/// the turn moves to South — a claimed turn: it may only discard
/// (no draw, no tsumo, no kong, FR-C8).
fn scenario_pung_claim() {
    section("Scenario 4 — a pung claim (the river tile becomes the meld)");
    // South's deal holds a pair of 1d (swapped in from East's 1d);
    // no other seat may claim the 1d.
    let wall = swapped_wall(&[(2, 4), (3, 5)]);
    let (mut engine, _) =
        Engine::begin_hand(setup(Ruleset::default(), Honor::East, wall)).expect("a valid setup");

    let one_d: TileKind = "1d".parse().expect("a tile name");
    let events = engine
        .apply(Command::Discard {
            by: Seat::East,
            tile: one_d,
        })
        .expect("the discard is legal in turn");
    print_events(&events, "  ");
    println!();
    println!("  The discard opens a claims phase — what each seat is offered:");
    for i in 0..4 {
        let seat = Seat::from_index(i).unwrap();
        let obs = engine.observe(seat);
        println!("    {seat:?}: {}", claims_line(&obs.my_claims));
    }

    let events = engine
        .apply(Command::Pung { by: Seat::South })
        .expect("the pung is legal");
    print_events(&events, "  ");

    let south = engine.observe(Seat::South);
    println!();
    println!("  The claim landed:");
    println!("    South's meld:   {}", meld_str(&south.melds[0]));
    println!(
        "    South's hand:   {} (the pair left the hand — {} tiles)",
        tiles(&south.hand),
        south.hand.len()
    );
    println!(
        "    East's river:   {} (the 1d was claimed, never discarded)",
        river_str(&south.rivers[Seat::East.index()])
    );
    println!("    phase:          {}", phase_str(&south.phase));

    let (seat, tile, events) = discard_turn(&mut engine);
    println!();
    println!("  The claimed turn may only discard — South throws without drawing:");
    println!("  {seat:?} discards {tile}");
    print_events(&events, "      ");
    println!("    {}", phase_str(&engine.observe(Seat::West).phase));
}

/// Scenario 5 — a chow claim (FR-C4, FR-P4): only the discarder's
/// left seat may chow. East discards the 1d; South — the seat
/// immediately after East — takes it as the 1-2-3d run. West and
/// North are offered nothing at all.
fn scenario_chow_claim() {
    section("Scenario 5 — a chow claim (only the left seat may)");
    // South holds the 2d and a 3d (the 3d swapped in from West);
    // only South — the seat after East — may claim the 1d at all.
    let wall = swapped_wall(&[(8, 6)]);
    let (mut engine, _) =
        Engine::begin_hand(setup(Ruleset::default(), Honor::East, wall)).expect("a valid setup");

    let one_d: TileKind = "1d".parse().expect("a tile name");
    let two_d: TileKind = "2d".parse().expect("a tile name");
    let three_d: TileKind = "3d".parse().expect("a tile name");
    let events = engine
        .apply(Command::Discard {
            by: Seat::East,
            tile: one_d,
        })
        .expect("the discard is legal in turn");
    print_events(&events, "  ");
    println!();
    println!("  The claims — FR-P4 in action: only the seat after the");
    println!("  discarder (East's left, South) may chow; the rest see nothing:");
    for i in 0..4 {
        let seat = Seat::from_index(i).unwrap();
        let obs = engine.observe(seat);
        println!("    {seat:?}: {}", claims_line(&obs.my_claims));
    }

    let events = engine
        .apply(Command::Chow {
            by: Seat::South,
            run: [one_d, two_d, three_d],
        })
        .expect("the chow is legal (South is the seat after East)");
    print_events(&events, "  ");

    let south = engine.observe(Seat::South);
    println!();
    println!("  The claim landed:");
    println!("    South's meld:   {}", meld_str(&south.melds[0]));
    println!(
        "    South's hand:   {} (the 2d and 3d left the hand — {} tiles)",
        tiles(&south.hand),
        south.hand.len()
    );
    println!(
        "    East's river:   {} (the 1d was claimed, never discarded)",
        river_str(&south.rivers[Seat::East.index()])
    );
    println!("    phase:          {}", phase_str(&south.phase));

    let (seat, tile, events) = discard_turn(&mut engine);
    println!();
    println!("  The claimed turn may only discard — South throws without drawing:");
    println!("  {seat:?} discards {tile}");
    print_events(&events, "      ");
    println!("    {}", phase_str(&engine.observe(Seat::West).phase));
}

/// Scenario 6 — a ron (FR-C6): East's 1d is exactly the tile South's
/// waiting hand needs. South's observation offers a win; the win
/// resolves the claims phase immediately and the hand ends — the
/// winner, the faan items, and the payout (the discarder pays in
/// full, the default `RonPayer`).
fn scenario_ron_claim() {
    section("Scenario 6 — a ron (the discarder pays)");
    let wall = swapped_wall(&RON_FIXTURE);
    let (mut engine, _) =
        Engine::begin_hand(setup(Ruleset::default(), Honor::East, wall)).expect("a valid setup");

    let one_d: TileKind = "1d".parse().expect("a tile name");
    let events = engine
        .apply(Command::Discard {
            by: Seat::East,
            tile: one_d,
        })
        .expect("the discard is legal in turn");
    print_events(&events, "  ");
    println!();
    println!(
        "  South's claim buttons: {}",
        claims_line(&engine.observe(Seat::South).my_claims)
    );
    println!("  (the discarder and the other two seats are offered nothing)");

    let events = engine
        .apply(Command::Win { by: Seat::South })
        .expect("the ron is legal");
    print_events(&events, "  ");

    println!();
    println!("  The terminal reveal — South's winning hand is public to every seat:");
    let revealed = engine
        .observe(Seat::North)
        .winner_hand
        .clone()
        .unwrap_or_default();
    println!("    North sees: {}", tiles(&revealed));
}

/// Scenario 7 — the boat rule (FR-P5, D6): a seat that passes on a
/// winnable tile kind may not win on that same kind again in the
/// same lap. South sees East's 1d, could win, and passes anyway —
/// the engine records the kind. West later discards the 1d again in
/// the lap; South's win is rejected `BoatRuleBlocked`. The rejection
/// is stateless: the claims phase is still open, and South must now
/// pass.
fn scenario_boat_rule() {
    section("Scenario 7 — the boat rule (a passed win is a passed kind)");
    // The ron fixture, plus a 1d for West (so West discards 1d as
    // its first kind, in the same lap as East's 1d). South's hand
    // wins on the 1d; it passes the first 1d (recording the kind),
    // then West's 1d is discarded again in the lap — South's ron is
    // blocked.
    let mut wall = swapped_wall(&RON_FIXTURE);
    wall.swap(3, 9);
    let (mut engine, _) =
        Engine::begin_hand(setup(Ruleset::default(), Honor::East, wall)).expect("a valid setup");

    let one_d: TileKind = "1d".parse().expect("a tile name");

    println!("  Act one — East discards the 1d. South is waiting on it,");
    println!("  could win, and passes anyway (the player's choice; the engine");
    println!("  only records the kind passed on):");
    let events = engine
        .apply(Command::Discard {
            by: Seat::East,
            tile: one_d,
        })
        .expect("the discard is legal in turn");
    print_events(&events, "  ");
    println!(
        "    South's claim buttons: {}",
        claims_line(&engine.observe(Seat::South).my_claims)
    );
    let events = engine
        .apply(Command::Pass { by: Seat::South })
        .expect("a pass on an open claim is legal");
    print_events(&events, "  ");

    println!();
    println!("  Act two — South discards the 5s it just drew; East passes it;");
    println!("  West discards the 1d again (its first kind, the same lap). South");
    println!("  tries to win the kind it passed on:");
    let south_tile: TileKind = "5s".parse().expect("a tile name");
    let mut events = engine
        .apply(Command::Discard {
            by: Seat::South,
            tile: south_tile,
        })
        .expect("the discard is legal in turn");
    events.extend(pass_open_claims(&mut engine));
    print_events(&events, "  ");
    let events = engine
        .apply(Command::Discard {
            by: Seat::West,
            tile: one_d,
        })
        .expect("West's repeat 1d is legal in turn");
    print_events(&events, "  ");
    let err = engine
        .apply(Command::Win { by: Seat::South })
        .expect_err("the boat rule must block the repeat ron");
    println!();
    println!("    REJECTED: {err}");
    println!();
    println!("    The boat has sailed: South passed on the 1d earlier in this");
    println!("    lap, so it may not win on the kind again. The rejection");
    println!("    changed nothing — the claims phase is still open:");
    println!(
        "    phase, unchanged: {}",
        phase_str(&engine.observe(Seat::South).phase)
    );
    println!();
    println!("    South cannot even pass: a boat-blocked win is not a");
    println!("    claim, so South is not one of the answering seats.");
    println!("    The phase is still open for East, who holds the 1d");
    println!("    pair and may claim the repeat discard:");
    println!(
        "    East: {}",
        claims_line(&engine.observe(Seat::East).my_claims)
    );
    let events = pass_open_claims(&mut engine);
    print_events(&events, "  ");
    println!("    East passes — the discard stands, and North draws:");
    println!("    {}", phase_str(&engine.observe(Seat::North).phase));
}

/// Scenario 8 — an open kong (FR-C3): East discards the fourth 1d;
/// South, holding the other three copies, kongs it. The kong
/// resolves the claims phase: the meld goes face-up (East as its
/// source), the claimed tile leaves East's river, and South draws
/// its replacement from the tail — the dead wall's eight flowers are
/// exposed and re-replaced first — ending the turn with South
/// (`InTurn` via `Tail`).
fn scenario_open_kong() {
    section("Scenario 8 — an open kong (the tail replacement ends the turn)");
    // South holds the other three 1d (swapped in from East's 2d); no
    // other seat may claim the 1d (East's remaining copy is its own
    // discard — unclaimable).
    let wall = swapped_wall(&[(1, 5), (2, 6), (3, 7)]);
    let (mut engine, _) =
        Engine::begin_hand(setup(Ruleset::default(), Honor::East, wall)).expect("a valid setup");

    let one_d: TileKind = "1d".parse().expect("a tile name");
    let events = engine
        .apply(Command::Discard {
            by: Seat::East,
            tile: one_d,
        })
        .expect("the discard is legal in turn");
    print_events(&events, "  ");
    println!();
    println!("  The claims (kong outranks pung, pung outranks pass):");
    for seat in [Seat::East, Seat::South, Seat::West, Seat::North] {
        println!(
            "    {seat:?}: {}",
            claims_line(&engine.observe(seat).my_claims)
        );
    }

    let events = engine
        .apply(Command::Kong {
            by: Seat::South,
            kind: KongKind::Open,
            tile: one_d,
        })
        .expect("the kong is legal");
    print_events(&events, "  ");

    let south = engine.observe(Seat::South);
    println!();
    println!("  The claim landed:");
    println!("    South's meld:   {}", meld_str(&south.melds[0]));
    println!(
        "    East's river:   {} (the fourth 1d was claimed, never discarded)",
        river_str(&south.rivers[Seat::East.index()])
    );
    println!(
        "    South's hand:   {} (the tail replacement is in it — {} tiles)",
        tiles(&south.hand),
        south.hand.len()
    );
    println!("    phase:          {}", phase_str(&south.phase));

    // South holds the turn via the tail replacement and discards its
    // first kind (2d) — opening South's own claims phase, where East
    // (holding 2d×3 from the deal) is itself offered the kong.
    let seat = in_turn(&engine);
    let tile = first_kind(&engine, seat);
    let events = engine
        .apply(Command::Discard { by: seat, tile })
        .expect("the discard is legal in turn");
    print_events(&events, "  ");
    println!();
    println!("  {seat:?} discards {tile} — and East, holding 2d×3, is itself offered the kong:");
    println!(
        "    East: {}",
        claims_line(&engine.observe(Seat::East).my_claims)
    );
    let events = pass_open_claims(&mut engine);
    print_events(&events, "  ");
    println!("  East passes — the kong stays South's, and the game continues:");
    println!("    {}", phase_str(&engine.observe(Seat::West).phase));
}

/// Drive a hand to its terminal outcome, discarding each turn and
/// passing every claim (the match-layer walkthrough's "play it out"
/// helper — scenario 9 uses it for the drawn hands).
fn play_out(engine: &mut Engine) -> Outcome {
    loop {
        match &engine.state().phase {
            Phase::InTurn { seat, .. } => {
                let tile = first_kind(engine, *seat);
                engine
                    .apply(Command::Discard { by: *seat, tile })
                    .expect("a discard is legal in turn");
            }
            Phase::ClaimsOpen { .. } | Phase::RobKongClaims { .. } => {
                for i in 0..4 {
                    let seat = Seat::from_index(i).expect("seat index in 0..4");
                    let _ = engine.apply(Command::Pass { by: seat });
                }
            }
            Phase::Terminal(outcome) => return outcome.clone(),
            // `Phase` is non-exhaustive; every current variant is
            // named above (the terminal arm returns), so a wildcard
            // here is unreachable.
            _ => unreachable!("every Phase variant is handled above"),
        }
    }
}

/// The scenario-1 wall: East's tsumo win after one no-claim go-round.
fn tsumo_wall() -> [TileId; 144] {
    swapped_wall(&[
        (1, 108),
        (2, 109),
        (3, 110),
        (16, 40),
        (17, 44),
        (18, 72),
        (19, 76),
        (32, 80),
        (33, 57),
        (34, 124),
        (35, 125),
        (48, 143),
        (52, 126),
    ])
}

/// The scenario-2 wall: South's below-minimum tsumo (the false win).
fn false_win_wall() -> [TileId; 144] {
    swapped_wall(&[
        (36, 40),
        (37, 44),
        (38, 48),
        (4, 72),
        (5, 73),
        (6, 74),
        (7, 116),
        (20, 117),
        (21, 118),
        (22, 120),
        (23, 121),
        (39, 122),
        (49, 143),
        (53, 50),
    ])
}

/// Scenario 9 — the match layer (Epic 5, FR-M1..M4): six hands of
/// one "East" game through `Match` — a dealer win (the dealer stays),
/// a false win (penalty at record, the replay re-issues the same
/// hand from the post-penalty scores, D9), and four draws walking
/// the deal around the table until the wind advances.
fn scenario_match() {
    section("Scenario 9 — a six-hand match (the Match layer)");
    // `dealer_stays_on_draw: false` so the deal walks one seat on a
    // draw — all four seats then deal in the East wind, and the wind
    // advances on the first South-wind hand (FR-M3).
    let rules = Ruleset {
        dealer_stays_on_draw: false,
        ..Ruleset::default()
    };
    let mut match_ = Match::new(rules, Seat::East, Honor::East, [Points::new(0); 4]);

    println!("  The table: dealer East, wind East, flat scores, draws rotate.");
    println!("  The match issues each hand's setup; the caller (this");
    println!("  walkthrough) supplies the wall — a game is a pure function of");
    println!("  rules, walls, and commands (NFR-1).");

    // Hand 1 — East deals, East wins: the dealer stays (連莊).
    println!();
    println!("  Hand 1 — wind East, dealer East (the tsumo wall, scenario 1):");
    let (mut engine, _) =
        Engine::begin_hand(match_.next_setup(tsumo_wall())).expect("a valid setup");
    for _ in 0..4 {
        let (seat, tile, _) = discard_turn(&mut engine);
        println!("    {seat:?} discards {tile}");
    }
    let events = engine
        .apply(Command::Tsumo { by: Seat::East })
        .expect("East's tsumo is legal");
    print_events(&events, "    ");
    let outcome = match &engine.state().phase {
        Phase::Terminal(outcome) => outcome.clone(),
        other => panic!("the tsumo ends the hand (got {other:?})"),
    };
    match_.record(&outcome);
    println!(
        "    Recorded: East won → the dealer STAYS (連莊). Scores: E {}, S {}, W {}, N {}",
        pts(match_.scores[0]),
        pts(match_.scores[1]),
        pts(match_.scores[2]),
        pts(match_.scores[3])
    );

    // Hand 2 — East still deals; South's tsumo is below the minimum:
    // a false win. The penalty is applied at record; the replay
    // re-issues the same hand (same wall, same dealer/wind) from the
    // post-penalty scores (D9).
    let wall2 = false_win_wall();
    println!();
    println!("  Hand 2 — wind East, dealer East (the false-win wall, scenario 2):");
    let (mut engine, _) = Engine::begin_hand(match_.next_setup(wall2)).expect("a valid setup");
    let (seat, tile, _) = discard_turn(&mut engine);
    println!("    {seat:?} discards {tile}");
    let events = engine
        .apply(Command::Tsumo { by: Seat::South })
        .expect("the tsumo command is accepted — it just fails to win");
    print_events(&events, "    ");
    let outcome = match &engine.state().phase {
        Phase::Terminal(outcome) => outcome.clone(),
        other => panic!("the false tsumo ends the hand (got {other:?})"),
    };
    match_.record(&outcome);
    println!("    Recorded: false win — the penalty is applied, the dealer/wind do NOT move.");
    println!(
        "    Scores: E {}, S {}, W {}, N {} (South paid the 13-fan cap three times)",
        pts(match_.scores[0]),
        pts(match_.scores[1]),
        pts(match_.scores[2]),
        pts(match_.scores[3])
    );

    // The replay: the same wall, the same dealer and wind, the
    // post-penalty scores. Played out to the draw.
    println!();
    println!("    The replay re-issues the hand (same wall, dealer East, wind East):");
    let replay = match_.next_setup(wall2);
    println!(
        "    Replayed scores: E {}, S {}, W {}, N {} — post-penalty (D9: no rollback)",
        pts(replay.scores[0]),
        pts(replay.scores[1]),
        pts(replay.scores[2]),
        pts(replay.scores[3])
    );
    let (mut engine, _) = Engine::begin_hand(replay).expect("a valid setup");
    let outcome = play_out(&mut engine);
    match_.record(&outcome);
    println!(
        "    Replay drawn — with draws rotating, the deal passes to {:?}.",
        match_.dealer
    );

    // Hands 3–6 — the plain labeled wall, every hand a draw: the deal
    // walks South → West → North → East, and on the fourth distinct
    // dealer's completed hand the wind advances to South (FR-M3).
    let wall_draw = TileId::all();
    for hand_no in 3..=6 {
        let setup = match_.next_setup(wall_draw);
        let (wind, dealer) = (setup.round_wind, setup.dealer);
        let (mut engine, _) = Engine::begin_hand(setup).expect("a valid setup");
        let outcome = play_out(&mut engine);
        match_.record(&outcome);
        println!(
            "  Hand {hand_no} — wind {wind:?}, dealer {dealer:?}: drawn — the deal passes to {:?}.",
            match_.dealer
        );
    }

    println!();
    println!(
        "  After six hands: wind {:?}, dealer {:?}, scores E {}, S {}, W {}, N {}",
        match_.round_wind,
        match_.dealer,
        pts(match_.scores[0]),
        pts(match_.scores[1]),
        pts(match_.scores[2]),
        pts(match_.scores[3])
    );
    println!(
        "  hands_played() = {} (the false hand and its replay each count),",
        match_.hands_played()
    );
    println!(
        "  game_over() = {} — a full game is all FOUR winds (one \"one East\"),",
        match_.game_over()
    );
    println!("  so the match keeps working after this East round completes.");
}

/// Scenario 10 — the read-only queries (Epic 5, FR-C9): `tenpai`
/// (the min-fan-respecting wait set) and `legal_commands` (the
/// per-phase command projection) on the false-win wall, where
/// South's only shape wait scores below the house minimum.
fn scenario_tenpai() {
    section("Scenario 10 — the read-only queries (tenpai + legal_commands)");
    let wall = false_win_wall();
    let (engine, deal_events) =
        Engine::begin_hand(setup(Ruleset::default(), Honor::East, wall)).expect("a valid setup");
    print_events(&deal_events, "  ");

    let south = &engine.state().players[1];
    println!(
        "  South's 13-tile deal (one tile short — the query's domain): {}",
        hand_str(&south.hand)
    );
    println!();
    let waits = engine.tenpai(Seat::South);
    println!(
        "  tenpai(South) = {}",
        if waits.is_empty() {
            "∅ — no wait listed".to_string()
        } else {
            waits
                .iter()
                .map(|k| format!("{k}"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    println!("    — shape-wise South waits on the 4s, but that completion scores");
    println!("    exactly 2 faan (self-drawn + concealed hand — no no-flowers fan:");
    println!("    South exposed the Bamboo flower in the deal) — below the 3-fan");
    println!("    minimum — so the min-fan gate excludes it. The wait set respects");
    println!("    the house rules: a hand that cannot legally win is not tenpai.");

    println!();
    println!(
        "  legal_commands(East) on his 14-tile Deal turn: {} commands",
        engine.legal_commands(Seat::East).len()
    );
    println!("    (14 discards + 3 concealed kongs — East's deal holds three");
    println!("    four-of-a-kinds: 1d, 5d, and 9d — and no winning tsumo).");
    println!("  legal_commands(South) while South is NOT in turn: 0 commands.");

    // South's turn: East discards, South draws the 4s.
    let mut engine = engine;
    let (seat, tile, _) = discard_turn(&mut engine);
    println!();
    println!("  {seat:?} discards {tile}; South draws the 4s and now holds 14 tiles:");
    let cmds = engine.legal_commands(Seat::South);
    println!(
        "  legal_commands(South) = {} discards — and NO Tsumo:",
        cmds.len()
    );
    println!("    the query offers Tsumo only when the hand wins at min_fan (the one");
    println!("    outcome-level exception in the projection). The command itself is");
    println!("    still ACCEPTED — and adjudicated:");
    let events = engine
        .apply(Command::Tsumo { by: Seat::South })
        .expect("the tsumo command is accepted — it just fails to win");
    print_events(&events, "  ");
}

fn main() {
    println!("sikwu — a deterministic HK (Cantonese) mahjong engine");
    println!("Epic 5: deal, turn loop, tsumo, claims, kongs, the match layer, and the");
    println!("read-only queries. Everything below replays bit-identically on every run.");

    scenario_tsumo_win();
    scenario_false_win();
    scenario_exhaustion_draw();

    section("Claims — five scenarios through the live claims phase");

    scenario_pung_claim();
    scenario_chow_claim();
    scenario_ron_claim();
    scenario_boat_rule();
    scenario_open_kong();

    scenario_match();
    scenario_tenpai();

    section("Explore on your own");
    println!("  cargo test                        # 299 unit + 27 integration + 1 doc test");
    println!("  cargo test claim -- --nocapture   # the ron / pung / chow / kong claim tests");
    println!("  cargo test rob -- --nocapture     # the robbing-the-kong tests");
    println!("  cargo test tsumo -- --nocapture   # the win / false-win acceptance tests");
    println!("  cargo test flower -- --nocapture  # the flower-pass tests");
    println!("  cargo test tenpai -- --nocapture  # the tenpai / legal_commands query tests");
    println!("  cargo test --test fixture_harness # the golden JSON fixtures (scoring + game)");
    println!("  cargo test --test determinism     # the byte-identical event-stream pins (NFR-1)");
    println!("  cargo run --example sim           # 1000 random games, legal-command AI (NFR-5)");
    println!("  cargo run --example demo          # this walkthrough");
}
