//! The wall: a fully ordered 144-tile sequence with two draw streams
//! (FR-W1–FR-W4).
//!
//! The caller supplies the complete ordering at construction — the
//! engine never shuffles and never calls an RNG (FR-W1). Two streams
//! consume the wall, and they never cross (FR-W2):
//!
//! - The **head** stream draws indices `0, 1, 2, …` up to the live/dead
//!   boundary (`144 - dead`, exclusive). Normal draws use it; the live
//!   wall is exhausted when the head reaches the boundary (FR-W4).
//! - The **tail** stream draws indices `143, 142, …` down to `dead`
//!   (inclusive). Replacement draws (flowers, kongs) use it.
//!
//! The live zone is `[0, 144 - dead)` and the dead zone is
//! `[144 - dead, 144)`. Undrawn tiles are always the single contiguous
//! range `[head, tail]`; a draw fails when its pointer has passed its
//! stream's end or when the pointers would cross.
//!
//! `dead = 0` is allowed and documented: there is no dead wall, the
//! tail stream draws from the far end of the live wall, and the two
//! streams simply split the wall. With `dead > 72` the two streams'
//! ranges stop overlapping and the middle tiles `[144 - dead, dead)`
//! become unreachable — a configuration the rules never use (default
//! dead wall is 14; see `Ruleset::dead_wall`).

use std::fmt;

use crate::tile::{TileId, TileKind, kind_index, kind_of_id};

/// A 144-tile wall with head/tail draw streams.
///
/// The fields are crate-visible (not public) so the engine's debug
/// invariant checks (FR-E2, the wall-pointers monotonicity check in the
/// `state` module) and its tests can inspect or corrupt them; construct
/// a wall via [`Wall::new`] and mutate it only through the draw methods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wall {
    pub(crate) tiles: [TileId; 144],
    /// Next index the head stream would draw; advances 0 → `144 - dead`.
    pub(crate) head: usize,
    /// Last index the tail stream can still draw; retreats 143 → `dead`.
    pub(crate) tail: usize,
    /// Size of the dead wall (`144 - dead` is the live/dead boundary).
    pub(crate) dead: usize,
}

/// The wall could not be constructed (see [`Wall::new`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InvalidWall {
    /// The tiles are not a permutation of [`TileId::all`]: some kind
    /// appears a different number of times than [`TileKind::copies`]
    /// (a duplicate, a missing copy, or an ID outside 0–143).
    NotAPermutation,
    /// `dead >= 144`: the dead wall would consume the entire wall,
    /// leaving no live tiles.
    DeadTooLarge {
        /// The rejected dead-wall size.
        dead: usize,
    },
}

impl fmt::Display for InvalidWall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InvalidWall::NotAPermutation => {
                write!(
                    f,
                    "wall tiles are not a permutation of the 144 canonical tile IDs"
                )
            }
            InvalidWall::DeadTooLarge { dead } => {
                write!(f, "dead wall of {dead} is >= 144 tiles")
            }
        }
    }
}

impl std::error::Error for InvalidWall {}

/// A draw stream is exhausted: its pointer has passed its stream's end
/// or the two pointers have met (FR-W2: the streams never cross).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WallExhausted;

impl fmt::Display for WallExhausted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("wall exhausted: no undrawn tiles remain in the draw stream")
    }
}

impl std::error::Error for WallExhausted {}

impl Wall {
    /// Build a wall from a caller-ordered permutation of the 144
    /// canonical tile IDs (FR-W1) and a dead-wall size.
    ///
    /// Errors: [`InvalidWall::NotAPermutation`] if the tiles are not
    /// exactly the 144 canonical IDs (each kind `copies()` times), and
    /// [`InvalidWall::DeadTooLarge`] if `dead >= 144`. `dead = 0` is
    /// allowed: no dead wall, tail draws come from the far end of the
    /// live wall (see the module docs).
    pub fn new(tiles: [TileId; 144], dead: usize) -> Result<Self, InvalidWall> {
        if dead >= 144 {
            return Err(InvalidWall::DeadTooLarge { dead });
        }
        let mut counts = [0u8; 42];
        for id in tiles {
            let Some(kind) = kind_of_id(id.0) else {
                return Err(InvalidWall::NotAPermutation);
            };
            counts[kind_index(kind)] += 1;
        }
        for kind in TileKind::all() {
            if counts[kind_index(kind)] != kind.copies() {
                return Err(InvalidWall::NotAPermutation);
            }
        }
        Ok(Self {
            tiles,
            head: 0,
            tail: 143,
            dead,
        })
    }

    /// Draw the next tile from the **head** stream (normal draws).
    ///
    /// Succeeds while `head < 144 - dead` (the live/dead boundary,
    /// FR-W4) and the streams have not crossed.
    pub fn draw_head(&mut self) -> Result<TileId, WallExhausted> {
        if self.head >= 144 - self.dead || self.head > self.tail {
            return Err(WallExhausted);
        }
        let tile = self.tiles[self.head];
        self.head += 1;
        Ok(tile)
    }

    /// Draw the next tile from the **tail** stream (replacement draws:
    /// flowers, kongs).
    ///
    /// Succeeds while `tail >= dead` and the streams have not crossed.
    pub fn draw_tail(&mut self) -> Result<TileId, WallExhausted> {
        if self.tail < self.dead || self.tail < self.head {
            return Err(WallExhausted);
        }
        let tile = self.tiles[self.tail];
        self.tail -= 1;
        Ok(tile)
    }

    /// Undrawn tiles remaining in the live zone `[0, 144 - dead)` —
    /// the tiles the head stream can still reach, including any live
    /// tiles the tail stream has not yet drawn. Zero exactly when the
    /// live wall is exhausted (FR-W4).
    pub fn live_remaining(&self) -> usize {
        let live_end = 144 - self.dead;
        self.tail
            .saturating_add(1)
            .min(live_end)
            .saturating_sub(self.head)
    }

    /// Undrawn tiles remaining in the dead zone `[144 - dead, 144)`.
    pub fn dead_remaining(&self) -> usize {
        let live_end = 144 - self.dead;
        self.tail
            .saturating_add(1)
            .saturating_sub(self.head.max(live_end))
    }

    /// Whether neither stream can draw any more tiles.
    pub fn is_exhausted(&self) -> bool {
        let head_blocked = self.head >= 144 - self.dead || self.head > self.tail;
        let tail_blocked = self.tail < self.dead || self.tail < self.head;
        head_blocked && tail_blocked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The labeled wall: position `i` holds canonical ID `i`, so the
    /// index a stream draws is exactly the ID it returns.
    fn labeled() -> Wall {
        Wall::new(TileId::all(), 14).expect("canonical order is a valid permutation")
    }

    #[test]
    fn head_draws_in_order_to_the_live_dead_boundary() {
        let mut wall = labeled();
        for i in 0..130u16 {
            assert_eq!(wall.draw_head().expect("live tile remains"), TileId(i));
        }
        // 130th head draw (id 129) succeeded; the 131st fails: the head
        // has reached the live/dead boundary (144 - 14 = 130).
        assert_eq!(wall.draw_head(), Err(WallExhausted));
        assert!(wall.live_remaining() == 0, "FR-W4: live wall exhausted");
        assert_eq!(wall.dead_remaining(), 14);
        assert!(!wall.is_exhausted(), "the dead zone is untouched");
        // The tail stream then takes exactly the 14 dead-zone tiles.
        for i in (130..=143u16).rev() {
            assert_eq!(wall.draw_tail().expect("dead tile remains"), TileId(i));
        }
        assert_eq!(wall.draw_tail(), Err(WallExhausted));
        assert!(wall.is_exhausted());
    }

    #[test]
    fn tail_draws_in_order_down_to_the_dead_index() {
        let mut wall = labeled();
        for i in (14..=143u16).rev() {
            assert_eq!(wall.draw_tail().expect("tile remains"), TileId(i));
        }
        // Last tail draw was index 14; index 13 is below `dead`.
        assert_eq!(wall.draw_tail(), Err(WallExhausted));
        assert_eq!(wall.dead_remaining(), 0);
        // The front 14 live-zone tiles (0..13) are still undrawn and
        // only the head stream can reach them: the tail's lower bound
        // is `dead`, not the live/dead boundary.
        assert_eq!(wall.live_remaining(), 14);
        for i in 0..14u16 {
            assert_eq!(wall.draw_head().expect("live tile remains"), TileId(i));
        }
        assert_eq!(wall.draw_head(), Err(WallExhausted), "crossing");
        assert!(wall.is_exhausted());
    }

    #[test]
    fn interleaved_draws_consume_144_distinct_tiles() {
        let mut wall = labeled();
        let mut drawn = [false; 144];
        for _ in 0..72 {
            let head = wall.draw_head().expect("tile remains");
            let tail = wall.draw_tail().expect("tile remains");
            assert!(!drawn[head.0 as usize]);
            assert!(!drawn[tail.0 as usize]);
            drawn[head.0 as usize] = true;
            drawn[tail.0 as usize] = true;
        }
        // 72 + 72 = 144 distinct tiles: every draw now crosses.
        assert_eq!(wall.draw_head(), Err(WallExhausted));
        assert_eq!(wall.draw_tail(), Err(WallExhausted));
        assert!(drawn.iter().all(|&d| d));
        assert!(wall.is_exhausted());
        assert_eq!(wall.live_remaining() + wall.dead_remaining(), 0);
    }

    #[test]
    fn streams_never_cross_mid_wall() {
        let mut wall = labeled();
        // 120 head draws: head = 120.
        for i in 0..120u16 {
            assert_eq!(wall.draw_head().expect("live tile remains"), TileId(i));
        }
        // The tail retreats 143 -> 121 (23 draws), then may take index
        // 120 exactly (pointers meet), and no further.
        for i in (121..=143u16).rev() {
            assert_eq!(wall.draw_tail().expect("tile remains"), TileId(i));
        }
        assert_eq!(wall.draw_tail().expect("pointers meet"), TileId(120));
        assert_eq!(wall.draw_tail(), Err(WallExhausted));
        assert_eq!(wall.draw_head(), Err(WallExhausted));
        assert!(wall.is_exhausted());
        assert_eq!(wall.live_remaining(), 0);
        assert_eq!(wall.dead_remaining(), 0);
    }

    #[test]
    fn remaining_counts_track_the_contiguous_undrawn_range() {
        let mut wall = labeled();
        assert_eq!((wall.live_remaining(), wall.dead_remaining()), (130, 14));
        for _ in 0..10 {
            wall.draw_head().unwrap();
        }
        assert_eq!((wall.live_remaining(), wall.dead_remaining()), (120, 14));
        for _ in 0..20 {
            wall.draw_tail().unwrap();
        }
        // 20 tail draws: 14 from the dead zone + 6 from the live zone,
        // so 130 - 10 (head) - 6 (tail) = 114 live tiles remain.
        assert_eq!((wall.live_remaining(), wall.dead_remaining()), (114, 0));
        assert!(!wall.is_exhausted());
    }

    #[test]
    fn zero_dead_wall_is_allowed() {
        let mut wall = Wall::new(TileId::all(), 0).expect("dead = 0 is allowed");
        assert_eq!((wall.live_remaining(), wall.dead_remaining()), (144, 0));
        // Head takes the first 72, tail the last 72: the wall splits.
        for i in 0..72u16 {
            assert_eq!(wall.draw_head().expect("tile remains"), TileId(i));
        }
        for i in (72..144u16).rev() {
            assert_eq!(wall.draw_tail().expect("tile remains"), TileId(i));
        }
        assert!(wall.is_exhausted());
        assert_eq!((wall.live_remaining(), wall.dead_remaining()), (0, 0));
    }

    #[test]
    fn a_shuffled_permutation_is_accepted() {
        let mut tiles = TileId::all();
        tiles.reverse();
        let mut wall = Wall::new(tiles, 14).expect("reversal is still a permutation");
        assert_eq!(wall.draw_head().expect("first tile"), TileId(143));
        assert_eq!(wall.draw_tail().expect("last tile"), TileId(0));
    }

    #[test]
    fn duplicate_or_missing_tiles_rejected() {
        let mut tiles = TileId::all();
        tiles[143] = TileId(0); // now 1d x5 and no Bamboo
        assert_eq!(Wall::new(tiles, 14), Err(InvalidWall::NotAPermutation));
    }

    #[test]
    fn out_of_range_ids_rejected() {
        let mut tiles = TileId::all();
        tiles[143] = TileId(144);
        assert_eq!(Wall::new(tiles, 14), Err(InvalidWall::NotAPermutation));
    }

    #[test]
    fn dead_wall_too_large_rejected() {
        assert_eq!(
            Wall::new(TileId::all(), 144),
            Err(InvalidWall::DeadTooLarge { dead: 144 })
        );
        assert_eq!(
            Wall::new(TileId::all(), 10_000),
            Err(InvalidWall::DeadTooLarge { dead: 10_000 })
        );
    }

    #[test]
    fn error_messages_name_the_cause() {
        let mut tiles = TileId::all();
        tiles[143] = TileId(0);
        assert_eq!(
            Wall::new(tiles, 14).unwrap_err().to_string(),
            "wall tiles are not a permutation of the 144 canonical tile IDs"
        );
        assert_eq!(
            Wall::new(TileId::all(), 144).unwrap_err().to_string(),
            "dead wall of 144 is >= 144 tiles"
        );
        assert_eq!(
            WallExhausted.to_string(),
            "wall exhausted: no undrawn tiles remain in the draw stream"
        );
    }
}
