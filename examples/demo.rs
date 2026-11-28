//! A scripted walkthrough of the sikwu engine (Epic 4).
//!
//! Plays three complete hands on fixed, labeled walls — the same
//! walls the T3.2.2/T3.2.3 acceptance tests pin — and prints the
//! full story of each: the deal, a peek at what different seats
//! may see, the event stream, and the terminal outcome with its
//! faan breakdown and point transfers. The discards below are
//! driven on the no-claim path: if a discard opens a claims phase
//! (Epic 4) the walkthrough passes through it.
//!
//! The engine is deterministic: a game is a pure function of the
//! ruleset, the wall, and the command stream. No RNG, no I/O.
//!
//! Run with: `cargo run --example demo`

#![warn(clippy::all, clippy::perf, clippy::style, clippy::correctness)]

use std::fmt::Write as _;

use sikwu::command::Command;
use sikwu::engine::{Engine, HandSetup};
use sikwu::event::{Event, EventKind};
use sikwu::hand::{Hand, Seat};
use sikwu::phase::{Outcome, Phase};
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
    (seat, tile, events)
}

fn tiles(ids: &[TileId]) -> String {
    ids.iter()
        .map(|id| id.kind().to_string())
        .collect::<Vec<_>>()
        .join(" ")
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

fn main() {
    println!("sikwu — a deterministic HK (Cantonese) mahjong engine");
    println!("Epic 4: deal, turn loop, tsumo, claims (ron/pung/chow), per-seat observations.");
    println!("All three hands below replay bit-identically on every run.");

    scenario_tsumo_win();
    scenario_false_win();
    scenario_exhaustion_draw();

    section("Explore on your own");
    println!("  cargo test                        # 244 unit + 1 integration tests");
    println!("  cargo test claim -- --nocapture   # the ron / pung / chow / kong claim tests");
    println!("  cargo test rob -- --nocapture     # the robbing-the-kong tests");
    println!("  cargo test tsumo -- --nocapture   # the win / false-win acceptance tests");
    println!("  cargo test flower -- --nocapture  # the flower-pass tests");
    println!("  cargo run --example demo          # this walkthrough");
}
