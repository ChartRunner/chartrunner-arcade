//! Daily leaderboards on chain ("Server prüft, Chain zählt", Julian 16.12.2026).
//!
//! The app server replays every run (as it does today) and only then writes the verified result here. One board per app
//! and UTC day, delegated to the MagicBlock Ephemeral Rollup while the day runs (writes are instant there) and committed to
//! Solana devnet by the validator at the board's commit frequency; after the day the server closes it (commit + undelegate),
//! so the final board lives on the base layer.
//!
//! Pure merge logic here, tested without a validator; the instructions live in lib.rs.

use anchor_lang::prelude::*;

pub const BOARD_SEED: &[u8] = b"board";
/// Places kept per board.
pub const BOARD_SIZE: usize = 20;
/// Apps that may own a board: 0 Daily Run, 1 Daily Race, 2 Arcade Duel, 3 Chart Rider, 4 Vault Heist, 5..15 reserved.
pub const MAX_APP: u8 = 15;
/// Days are UTC dates written as YYYYMMDD.
pub const MIN_DAY: u32 = 2026_01_01;
pub const MAX_DAY: u32 = 2099_12_31;

pub const FLAG_HARDCORE: u8 = 1;

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq, InitSpace)]
pub struct BoardEntry {
    /// sha256("chartrunner-arcade:player:" + app user id). The app maps it back to a name; no wallet is needed to play.
    pub player: [u8; 32],
    /// Daily Run: score (higher wins). Daily Race: finish tick at 60/s (lower wins).
    pub value: u64,
    pub flags: u8,
}

/// Whether `a` beats `b` on a board.
pub fn beats(a: u64, b: u64, lower_wins: bool) -> bool {
    if lower_wins {
        a < b
    } else {
        a > b
    }
}

/// Merges verified results into a board: one place per player (a better value replaces the older one, a worse one is
/// ignored), sorted best first, earlier arrival first on a tie, cut to `max`. Returns how many entries changed.
pub fn merge(entries: &mut Vec<BoardEntry>, incoming: &[BoardEntry], lower_wins: bool, max: usize) -> u32 {
    let mut changed = 0;
    for e in incoming {
        match entries.iter().position(|x| x.player == e.player) {
            Some(i) => {
                if beats(e.value, entries[i].value, lower_wins) {
                    entries.remove(i);
                    insert(entries, *e, lower_wins);
                    changed += 1;
                }
            }
            None => {
                insert(entries, *e, lower_wins);
                changed += 1;
            }
        }
        entries.truncate(max);
    }
    changed
}

fn insert(entries: &mut Vec<BoardEntry>, e: BoardEntry, lower_wins: bool) {
    let at = entries.iter().position(|x| beats(e.value, x.value, lower_wins)).unwrap_or(entries.len());
    entries.insert(at, e);
}

pub fn valid_day(day: u32) -> bool {
    let (m, d) = ((day / 100) % 100, day % 100);
    (MIN_DAY..=MAX_DAY).contains(&day) && (1..=12).contains(&m) && (1..=31).contains(&d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(p: u8, value: u64) -> BoardEntry {
        BoardEntry { player: [p; 32], value, flags: 0 }
    }

    #[test]
    fn keeps_best_per_player_sorted_and_cut() {
        let mut b = vec![];
        assert_eq!(merge(&mut b, &[e(1, 100), e(2, 300), e(3, 200)], false, 20), 3);
        assert_eq!(b.iter().map(|x| x.value).collect::<Vec<_>>(), vec![300, 200, 100]);
        // Worse result of player 2 is ignored, better one of player 1 moves it up.
        assert_eq!(merge(&mut b, &[e(2, 50), e(1, 400)], false, 20), 1);
        assert_eq!(b.iter().map(|x| (x.player[0], x.value)).collect::<Vec<_>>(), vec![(1, 400), (2, 300), (3, 200)]);
        merge(&mut b, &[e(4, 10)], false, 3);
        assert_eq!(b.len(), 3);
        assert!(b.iter().all(|x| x.player[0] != 4));
    }

    #[test]
    fn race_board_lower_wins_and_ties_keep_arrival_order() {
        let mut b = vec![];
        merge(&mut b, &[e(1, 5000), e(2, 4000), e(3, 5000)], true, 20);
        assert_eq!(b.iter().map(|x| x.player[0]).collect::<Vec<_>>(), vec![2, 1, 3]);
        merge(&mut b, &[e(1, 4500)], true, 20);
        assert_eq!(b.iter().map(|x| x.player[0]).collect::<Vec<_>>(), vec![2, 1, 3]);
        merge(&mut b, &[e(3, 3999)], true, 20);
        assert_eq!(b[0].player[0], 3);
    }

    #[test]
    fn days_are_utc_dates() {
        assert!(valid_day(2026_12_16));
        assert!(!valid_day(2026_13_01));
        assert!(!valid_day(2025_12_31));
        assert!(!valid_day(2026_12_00));
    }
}
