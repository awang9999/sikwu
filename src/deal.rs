//! The deal: 53 head draws into four concealed hands, then the flower
//! passes (FR-D1–FR-D3).
//!
//! [`deal`] is the engine's Dealing phase (architecture §5): it consumes
//! the wall, produces the four concealed hands and each seat's exposed
//! flower rack, and is where the 13/14 hand-size invariant and the
//! "no flowers in a hand" invariant are established.
//!
//! ## The deal (FR-D1)
//!
//! From the **head** stream, in seat order starting from the dealer
//! (counter-clockwise play order):
//!
//! 1. Three rounds of four-tile packets — every seat takes one 4-tile
//!    packet per round (48 tiles).
//! 2. The five-tile **jump block**: the dealer takes the 1st and 5th
//!    tiles, the other three seats take one each in order.
//!
//! The deal consumes exactly 53 head draws, leaving the dealer with 14
//! tiles and the other seats with 13.
//!
//! ## Flower passes (FR-D2)
//!
//! Flowers drawn during the deal are not exposed immediately: they are
//! "in hand" pending the passes. In each pass, every seat in turn —
//! seat order from the dealer — exposes the flowers currently in hand,
//! drawing one **tail** (kong-end) replacement per exposed flower. A
//! replacement that is itself a flower stays in the hand: logically it
//! is still the owner's tile, not yet exposed, and it is handled on
//! the next pass; the remaining seats finish the current pass before a
//! second pass starts.
//!
//! Because [`Hand`] structurally rejects flower
//! kinds, a transiently-in-hand flower is held in a per-seat pending
//! list inside [`deal`] until its next pass; from the owner's point of
//! view it is simply still in the hand. The "no flowers in a hand"
//! invariant is therefore checked at the phase boundary — the end of
//! the deal, after all passes — not mid-pass (assumption A9,
//! `docs/tasks.md`).
//!
//! The passes repeat until a full pass exposes nothing. At most 8
//! passes can ever be needed — the set contains exactly 8 flowers and
//! every pass with a pending flower exposes at least one — so the loop
//! is bounded by 8 and the boundary invariant is asserted.
//!
//! The `FlowerExposed` events emitted at deal time follow the per-seat
//! grouping — each seat's exposures in exposure order (first pass
//! before second-pass replacements), seat by seat in seat order — a
//! deliberate output-ordering choice (T6.1.2 domain review): the pass
//! interleaving above is the deal's logic, and the actual tail
//! replacement draws follow it exactly; the event stream is output,
//! not replay input (NFR-2), so the per-seat grouping never changes
//! a hand.
//!
//! ## Preconditions
//!
//! `deal` has no error path: the engine (`begin_hand`) enforces the
//! deal bounds with `InvalidSetup` — the live bound (`dead ≤ 91`,
//! `InvalidSetup::InsufficientLiveTiles`) and the dead bound
//! (`dead ≥ 8`, `InvalidSetup::DeadWallTooSmall`) — and a direct
//! call with a too-small wall panics in the packet draws. The tail
//! stream is always deep enough for the replacements: at most 8 tail
//! draws happen in total, and 53 head draws plus 8 tail draws never
//! cross the streams.

use crate::hand::{Hand, Seat};
use crate::tile::{Flower, TileKind};
use crate::wall::Wall;

/// The maximum number of flower passes: one per flower in the 144-tile
/// set (8) — every pass with a pending flower exposes at least one, so
/// no deal ever needs more.
const MAX_FLOWER_PASSES: usize = 8;

/// The outcome of a deal: the four concealed hands and each seat's
/// exposed flower rack, both indexed by seat index
/// ([`Seat::index`](crate::hand::Seat::index)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DealResult {
    /// The concealed hands, one per seat. The dealer holds 14 tiles;
    /// the other seats hold 13.
    pub hands: [Hand; 4],
    /// The flowers exposed by each seat during the flower passes, in
    /// the order they were exposed (a seat's first-pass flowers come
    /// before its second-pass replacements). Empty if the seat exposed
    /// no flowers.
    pub flowers: [Vec<Flower>; 4],
}

/// Deal the wall into four concealed hands and run the flower passes
/// (FR-D1–FR-D3; architecture §5).
///
/// See the module docs for the exact sequence: three rounds of
/// four-tile packets plus the 5-tile jump block (53 head draws, dealer
/// 14 / others 13), then round-robin flower passes in seat order from
/// the dealer — each exposed flower draws a tail replacement, and a
/// replacement that is itself a flower waits for the next pass.
///
/// Panics if the wall has fewer than 53 live tiles: `deal` has no
/// error path — the engine (`begin_hand`) enforces the deal bounds
/// with `InvalidSetup`; a direct call with a too-small wall panics
/// in the packet draws.
pub fn deal(wall: &mut Wall, dealer: Seat) -> DealResult {
    let mut hands: [Hand; 4] = [Hand::new(); 4];
    // Flowers drawn during the 53 head draws are not yet exposed: they
    // are "in hand" pending the flower passes (module docs).
    let mut pending: [Vec<Flower>; 4] = Default::default();

    // Three rounds of four-tile packets in seat order from the dealer.
    for _round in 0..3 {
        for offset in 0..4 {
            let seat = seat_after(dealer, offset);
            for _tile in 0..4 {
                draw_into(wall, &mut hands, &mut pending, seat);
            }
        }
    }
    // The jump block: the dealer takes the 1st and 5th tiles, the
    // other seats one each in order (architecture §5).
    for offset in [0usize, 1, 2, 3, 0] {
        let seat = seat_after(dealer, offset);
        draw_into(wall, &mut hands, &mut pending, seat);
    }

    // Flower passes: repeat a full round through the seats (in order
    // from the dealer) until a pass exposes nothing.
    let mut flowers: [Vec<Flower>; 4] = Default::default();
    for _pass in 0..MAX_FLOWER_PASSES {
        let mut exposed_any = false;
        for offset in 0..4 {
            let seat = seat_after(dealer, offset);
            // Snapshot the flowers in hand at this seat's visit. A
            // replacement drawn now that is itself a flower is pending
            // for the *next* pass, not exposed here (FR-D2).
            let in_hand = std::mem::take(&mut pending[seat.index()]);
            for flower in in_hand {
                flowers[seat.index()].push(flower);
                exposed_any = true;
                let id = wall
                    .draw_tail()
                    .expect("the tail stream holds every replacement: at most 8 tail draws total");
                match id.kind() {
                    TileKind::Flower(replacement) => {
                        // Stays "in hand" for the next pass.
                        pending[seat.index()].push(replacement);
                    }
                    kind => hands[seat.index()]
                        .add(kind)
                        .expect("a non-flower replacement always enters the hand"),
                }
            }
        }
        if !exposed_any {
            break;
        }
    }
    // Phase boundary (end of deal): no flowers remain in any hand.
    // Unreachable given the 8-pass bound — every pass with a pending
    // flower exposes at least one, and the set holds exactly 8 — but
    // it is the invariant the engine's later phases rely on.
    assert!(
        pending.iter().all(|p| p.is_empty()),
        "flower passes exceeded the 8-pass bound with flowers still in hand"
    );

    DealResult { hands, flowers }
}

/// The seat `offset` places after `from` in counter-clockwise play
/// order (the seat order the deal and the flower passes use).
fn seat_after(from: Seat, offset: usize) -> Seat {
    Seat::from_index((from.index() + offset) % 4).expect("offset is in 0..4")
}

/// Draw one head tile into `seat`'s hand, parking flower tiles in
/// `pending` for the flower passes.
fn draw_into(wall: &mut Wall, hands: &mut [Hand; 4], pending: &mut [Vec<Flower>; 4], seat: Seat) {
    let id = wall
        .draw_head()
        .expect("the wall must hold at least 53 live tiles for the deal (dead <= 91)");
    match id.kind() {
        TileKind::Flower(flower) => pending[seat.index()].push(flower),
        kind => hands[seat.index()]
            .add(kind)
            .expect("a non-flower tile always enters the hand"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::TileId;

    /// Build a [`Hand`] from (name, count) pairs — the test fixtures
    /// are written in fixture tile names.
    fn expected(pairs: &[(&str, u8)]) -> Hand {
        let mut hand = Hand::new();
        for (name, count) in pairs {
            let tile: TileKind = name
                .parse()
                .unwrap_or_else(|e| panic!("test tile name {name:?}: {e}"));
            for _ in 0..*count {
                hand.add(tile).expect("test hands hold no flowers");
            }
        }
        hand
    }

    /// Tile conservation (FR-B2): hands + exposed flowers + undrawn
    /// wall = 144.
    fn conservation(result: &DealResult, wall: &Wall) -> usize {
        result.hands.iter().map(Hand::len).sum::<usize>()
            + result.flowers.iter().map(Vec::len).sum::<usize>()
            + wall.live_remaining()
            + wall.dead_remaining()
    }

    /// Phase-boundary invariant: no flower in any hand after the deal.
    fn no_flowers_in_hands(result: &DealResult) {
        for (seat, hand) in result.hands.iter().enumerate() {
            for flower in [
                Flower::Spring,
                Flower::Summer,
                Flower::Autumn,
                Flower::Winter,
                Flower::Plum,
                Flower::Orchid,
                Flower::Chrysanthemum,
                Flower::Bamboo,
            ] {
                assert_eq!(
                    hand.get(TileKind::Flower(flower)),
                    0,
                    "seat {seat} holds a {flower:?} after the deal"
                );
            }
        }
    }

    /// A labeled wall: position `i` holds canonical ID `i`, so a draw
    /// from position `p` is `TileId(p)`. The live zone of a labeled
    /// wall (positions 0–129) holds only suited tiles — all 8 flowers
    /// sit in the dead zone.
    fn labeled() -> Wall {
        Wall::new(TileId::all(), 14).expect("canonical order is a valid permutation")
    }

    #[test]
    fn labeled_wall_deals_exact_hands_with_dealer_east() {
        let mut wall = labeled();
        let result = deal(&mut wall, Seat::East);

        // Hand-computed fixture. Packet rounds (E,S,W,N × 3) then the
        // jump block (E,S,W,N,E):
        //   E: 0-3, 16-19, 32-35, 48, 52
        //   S: 4-7, 20-23, 36-39, 49
        //   W: 8-11, 24-27, 40-43, 50
        //   N: 12-15, 28-31, 44-47, 51
        // Dots are rank-major 4-copies (id/4 = rank-1); bamboo starts
        // at 36: 48-51 = 4s, 52 = 5s.
        assert_eq!(
            result.hands[0],
            expected(&[("1d", 4), ("5d", 4), ("9d", 4), ("4s", 1), ("5s", 1)])
        );
        assert_eq!(
            result.hands[1],
            expected(&[("2d", 4), ("6d", 4), ("1s", 4), ("4s", 1)])
        );
        assert_eq!(
            result.hands[2],
            expected(&[("3d", 4), ("7d", 4), ("2s", 4), ("4s", 1)])
        );
        assert_eq!(
            result.hands[3],
            expected(&[("4d", 4), ("8d", 4), ("3s", 4), ("4s", 1)])
        );

        // Dealer 14, the others 13.
        assert_eq!(result.hands[0].len(), 14);
        for (seat, hand) in result.hands.iter().enumerate().skip(1) {
            assert_eq!(hand.len(), 13, "seat {seat} holds 13");
        }

        // No flower reached a hand: no passes at all.
        assert!(result.flowers.iter().all(Vec::is_empty));

        // Conservation: hands + flowers + wall = 144.
        assert_eq!(conservation(&result, &wall), 144);
        no_flowers_in_hands(&result);

        // Exactly 53 head draws consumed the wall, the tail untouched:
        // the next head draw is position 53, the next tail 143.
        assert_eq!(wall.draw_head().expect("live tiles remain"), TileId(53));
        assert_eq!(wall.draw_tail().expect("tail untouched"), TileId(143));
    }

    #[test]
    fn the_deal_follows_the_dealer_seat() {
        let mut wall = labeled();
        let result = deal(&mut wall, Seat::West);

        // Seat order from the dealer: W, N, E, S. West takes the
        // 0-3/16-19/32-35 packet runs plus jump tiles 48 and 52.
        assert_eq!(
            result.hands[2],
            expected(&[("1d", 4), ("5d", 4), ("9d", 4), ("4s", 1), ("5s", 1)])
        );
        assert_eq!(
            result.hands[3],
            expected(&[("2d", 4), ("6d", 4), ("1s", 4), ("4s", 1)])
        );
        assert_eq!(
            result.hands[0],
            expected(&[("3d", 4), ("7d", 4), ("2s", 4), ("4s", 1)])
        );
        assert_eq!(
            result.hands[1],
            expected(&[("4d", 4), ("8d", 4), ("3s", 4), ("4s", 1)])
        );
        assert_eq!(result.hands[2].len(), 14, "the dealer holds 14");
        for seat in [0, 1, 3] {
            assert_eq!(result.hands[seat].len(), 13, "seat {seat} holds 13");
        }
        assert_eq!(conservation(&result, &wall), 144);
        no_flowers_in_hands(&result);
    }

    /// The second-pass wall (dealer East), dead 14. Position → ID:
    ///
    /// - `0` → 136 (Spring): the dealer's 1st tile — a flower in hand.
    /// - `8` → 138 (Autumn): West's 1st tile — a flower in hand.
    /// - `143` → 139 (Winter): 1st tail draw (dealer's 1st-pass
    ///   replacement) — a flower.
    /// - `142` → 140 (Plum): 2nd tail draw (West's 1st-pass
    ///   replacement) — a flower.
    /// - `141` → 128 (Green): 3rd tail draw (dealer's 2nd-pass
    ///   replacement) — not a flower.
    /// - `140` → 135 (White): 4th tail draw (West's 2nd-pass
    ///   replacement) — not a flower.
    /// - `136..=139` → the remaining four flowers, parked undrawn in
    ///   the dead zone; every other position holds a non-flower in ID
    ///   order.
    fn second_pass_wall() -> Wall {
        let mut tiles = [TileId(0); 144];
        for (position, slot) in tiles.iter_mut().enumerate() {
            let id = match position {
                0 => 136,
                8 => 138,
                136..=139 => [137, 141, 142, 143][position - 136],
                140 => 135,
                141 => 128,
                142 => 140,
                143 => 139,
                1..=7 => position as u16 - 1,
                9..=129 => position as u16 - 2,
                130..=135 => position as u16 - 1,
                _ => unreachable!("positions are 0..=143"),
            };
            *slot = TileId(id);
        }
        Wall::new(tiles, 14).expect("a permutation of the 144 IDs")
    }

    #[test]
    fn second_pass_dealer_and_west_flowers_pass_round_robin() {
        let mut wall = second_pass_wall();
        let result = deal(&mut wall, Seat::East);

        // Pass 1 (E, S, W, N): East exposes Spring → tail 143 = Winter
        // (a flower: stays in East's hand for pass 2). South and North
        // hold no flower. West exposes Autumn → tail 142 = Plum (a
        // flower: stays in West's hand for pass 2).
        // Pass 2: East exposes Winter → tail 141 = Green. West exposes
        // Plum → tail 140 = White. Pass 3 exposes nothing: done.
        //
        // This pins the round-robin ordering: West's first-pass
        // replacement (the Plum, 2nd tail draw) happens *before*
        // East's second-pass replacement (the Green, 3rd tail draw) —
        // the dealer's second pass happens after everyone's first.
        // Under a per-seat chained resolution East would re-expose the
        // Winter before West's visit, and the Plum would land on East's
        // rack instead of West's.
        assert_eq!(
            result.flowers[0],
            vec![Flower::Spring, Flower::Winter],
            "East: 1st-pass flower, then its 1st-pass replacement on pass 2"
        );
        assert!(result.flowers[1].is_empty());
        assert_eq!(
            result.flowers[2],
            vec![Flower::Autumn, Flower::Plum],
            "West: 1st-pass flower, then its 1st-pass replacement on pass 2"
        );
        assert!(result.flowers[3].is_empty());

        assert_eq!(
            result.hands[0],
            expected(&[
                ("1d", 3),
                ("4d", 2),
                ("5d", 2),
                ("8d", 2),
                ("9d", 2),
                ("3s", 1),
                ("4s", 1),
                ("Green", 1),
            ])
        );
        assert_eq!(
            result.hands[1],
            expected(&[
                ("1d", 1),
                ("2d", 3),
                ("5d", 2),
                ("6d", 2),
                ("9d", 2),
                ("1s", 2),
                ("3s", 1),
            ])
        );
        assert_eq!(
            result.hands[2],
            expected(&[
                ("2d", 1),
                ("3d", 2),
                ("6d", 2),
                ("7d", 2),
                ("1s", 2),
                ("2s", 2),
                ("4s", 1),
                ("White", 1),
            ])
        );
        assert_eq!(
            result.hands[3],
            expected(&[
                ("3d", 2),
                ("4d", 2),
                ("7d", 2),
                ("8d", 2),
                ("2s", 2),
                ("3s", 2),
                ("4s", 1),
            ])
        );

        // Replacements restored the sizes: dealer 14, others 13.
        assert_eq!(result.hands[0].len(), 14);
        for (seat, hand) in result.hands.iter().enumerate().skip(1) {
            assert_eq!(hand.len(), 13, "seat {seat} holds 13");
        }

        // Conservation: hands (53) + flowers (4) + wall (87) = 144.
        assert_eq!(conservation(&result, &wall), 144);
        no_flowers_in_hands(&result);

        // 53 head draws + 4 tail draws: the next head is position 53
        // (ID 51), the next tail position 139 (Bamboo).
        assert_eq!(wall.draw_head().expect("live tiles remain"), TileId(51));
        assert_eq!(wall.draw_tail().expect("dead tiles remain"), TileId(143));
    }

    #[test]
    fn conservation_holds_for_a_flowerless_deal() {
        let mut wall = labeled();
        let result = deal(&mut wall, Seat::South);
        // Hands (53) + flowers (0) + wall (91) = 144.
        assert_eq!(conservation(&result, &wall), 144);
        assert_eq!(wall.live_remaining(), 130 - 53);
        assert_eq!(wall.dead_remaining(), 14);
    }
}
