//! Removal, pair-matching, and contiguous-sum move generation.

use crate::card::Card;
use crate::rules::{Adjacency, RemovalKind, SumLimit};

use super::super::{Action, Game, Move, State};

impl Game {
    /// Generate all legal removal moves in `s`, optionally restricted to removals involving `only`.
    pub(crate) fn gen_removals(&self, s: &State, only: Option<u16>, out: &mut Vec<Move>) {
        for (ri, r) in self.removal.iter().enumerate() {
            if r.needs_latch && s.base_rank.is_none() {
                continue;
            }
            let mut tops: Vec<(u16, Card)> = Vec::new();
            for (p, pile) in s.piles.iter().enumerate() {
                let p = p as u16;
                if r.from & (1 << self.pile_group[p as usize]) == 0 || !self.available(s, p) {
                    continue;
                }
                if let Some(&c) = pile.last() {
                    if c.is_face_up() && !r.exclude_ranks.contains(&c.rank()) {
                        tops.push((p, c));
                    }
                }
            }
            let neighbours = |piles: &[u16]| -> bool {
                let Some((adj, gi)) = r.adjacent else {
                    return true;
                };
                let g = &self.groups[gi as usize];
                let Some(cols) = g.columns.filter(|&c| c > 0) else {
                    debug_assert!(false, "adjacent removal requires grid layout");
                    return false;
                };
                let cols = cols as i32;
                let pos = |p: u16| {
                    let i = (p - g.start) as i32;
                    (i / cols, i % cols)
                };
                piles.windows(2).all(|w| {
                    let ((r1, c1), (r2, c2)) = (pos(w[0]), pos(w[1]));
                    let (dr, dc) = ((r1 - r2).abs(), (c1 - c2).abs());
                    match adj {
                        Adjacency::Eight => dr.max(dc) == 1,
                        Adjacency::Four => dr + dc == 1,
                        Adjacency::SameLine => dr == 0 || dc == 0,
                    }
                })
            };
            let mut emit = |piles: &[u16]| {
                if only.is_none_or(|o| piles.contains(&o)) && neighbours(piles) {
                    out.push(Move::new(removal_action(ri, piles)));
                }
            };
            match &r.kind {
                RemovalKind::PairsSum { total, alone } => {
                    for (i, &(p, c)) in tops.iter().enumerate() {
                        if alone.contains(&c.rank()) {
                            emit(&[p]);
                            continue;
                        }
                        for &(q, d) in &tops[i + 1..] {
                            if c.is_joker() || d.is_joker() || c.rank() + d.rank() == *total {
                                emit(&[p, q]);
                            }
                        }
                    }
                }
                RemovalKind::RankDistance { distances } => {
                    for (i, &(p, c)) in tops.iter().enumerate() {
                        for &(q, d) in &tops[i + 1..] {
                            let gap = (c.rank() as i16 - d.rank() as i16).unsigned_abs() as u8;
                            if c.is_joker() || d.is_joker() || distances.contains(&gap) {
                                emit(&[p, q]);
                            }
                        }
                    }
                }
                RemovalKind::PairsSumOtherSuit { total } => {
                    for (i, &(p, c)) in tops.iter().enumerate() {
                        for &(q, d) in &tops[i + 1..] {
                            let other = c.is_joker() || d.is_joker() || c.suit() != d.suit();
                            if other
                                && (c.is_joker() || d.is_joker() || c.rank() + d.rank() == *total)
                            {
                                emit(&[p, q]);
                            }
                        }
                    }
                }
                RemovalKind::PairsSumSameSuit { total } => {
                    for (i, &(p, c)) in tops.iter().enumerate() {
                        for &(q, d) in &tops[i + 1..] {
                            let suited = c.is_joker() || d.is_joker() || c.suit() == d.suit();
                            if suited
                                && (c.is_joker() || d.is_joker() || c.rank() + d.rank() == *total)
                            {
                                emit(&[p, q]);
                            }
                        }
                    }
                }
                RemovalKind::SameRankIn { ranks } => {
                    for (i, &(p, c)) in tops.iter().enumerate() {
                        for &(q, d) in &tops[i + 1..] {
                            let ok = if c.is_joker() && d.is_joker() {
                                true
                            } else if c.is_joker() {
                                ranks.contains(&d.rank())
                            } else if d.is_joker() {
                                ranks.contains(&c.rank())
                            } else {
                                c.rank() == d.rank() && ranks.contains(&c.rank())
                            };
                            if ok {
                                emit(&[p, q]);
                            }
                        }
                    }
                }
                RemovalKind::SameRank => {
                    for (i, &(p, c)) in tops.iter().enumerate() {
                        for &(q, d) in &tops[i + 1..] {
                            if c.rank() == d.rank() || c.is_joker() || d.is_joker() {
                                emit(&[p, q]);
                            }
                        }
                    }
                }
                RemovalKind::SameSuit => {
                    for (i, &(p, c)) in tops.iter().enumerate() {
                        for &(q, d) in &tops[i + 1..] {
                            if c.suit() == d.suit() || c.is_joker() || d.is_joker() {
                                emit(&[p, q]);
                            }
                        }
                    }
                }
                RemovalKind::LowerOfSuit => {
                    for &(p, c) in tops.iter().filter(|(_, c)| !c.is_joker()) {
                        let ci = self.rank_idx[c.rank() as usize];
                        if tops.iter().any(|&(q, d)| {
                            q != p
                                && !d.is_joker()
                                && d.suit() == c.suit()
                                && self.rank_idx[d.rank() as usize] > ci
                        }) {
                            emit(&[p]);
                        }
                    }
                }
                RemovalKind::RankSet { ranks } => {
                    // Every way of picking one playable card per listed rank, from distinct piles.
                    let mut sets: Vec<Vec<u16>> = Vec::new();
                    let mut pick: Vec<u16> = Vec::new();
                    fn rec(
                        ranks: &[u8],
                        tops: &[(u16, Card)],
                        pick: &mut Vec<u16>,
                        sets: &mut Vec<Vec<u16>>,
                    ) {
                        let Some((&r, rest)) = ranks.split_first() else {
                            let mut v = pick.clone();
                            v.sort_unstable();
                            if !sets.contains(&v) {
                                sets.push(v);
                            }
                            return;
                        };
                        for &(p, c) in tops {
                            if (c.rank() == r || c.is_joker()) && !pick.contains(&p) {
                                pick.push(p);
                                rec(rest, tops, pick, sets);
                                pick.pop();
                            }
                        }
                    }
                    rec(ranks, &tops, &mut pick, &mut sets);
                    for set in sets {
                        emit(&set);
                    }
                }
                RemovalKind::ReachSuitOrRank { distances } => {
                    for (i, &(p, c)) in tops.iter().enumerate() {
                        let pg = self.pile_group[p as usize];
                        for &(q, d) in &tops[i + 1..] {
                            if self.pile_group[q as usize] != pg {
                                continue;
                            }
                            if distances.contains(&q.abs_diff(p))
                                && (c.is_joker()
                                    || d.is_joker()
                                    || c.suit() == d.suit()
                                    || c.rank() == d.rank())
                            {
                                emit(&[p, q]);
                            }
                        }
                    }
                }
                RemovalKind::BetweenMatch { max_len } => {
                    let max_l = (*max_len as usize).min(4);
                    for (gi, g) in self.groups.iter().enumerate() {
                        if r.from & (1 << gi) == 0 {
                            continue;
                        }
                        let start = g.start;
                        let end = g.start + g.count;
                        for len in 1..=max_l {
                            for p in start + 1..end {
                                let right = p as usize + len;
                                if right >= end as usize {
                                    break;
                                }
                                let (Some(&lc), Some(&rc)) =
                                    (s.piles[p as usize - 1].last(), s.piles[right].last())
                                else {
                                    continue;
                                };
                                if !lc.is_face_up() || !rc.is_face_up() {
                                    continue;
                                }
                                let match_lr = lc.is_joker()
                                    || rc.is_joker()
                                    || lc.suit() == rc.suit()
                                    || lc.rank() == rc.rank();
                                if !match_lr {
                                    continue;
                                }
                                let mut buf = [0u16; 4];
                                let mut ok = true;
                                for (k, slot) in buf.iter_mut().enumerate().take(len) {
                                    let q = p + k as u16;
                                    if !self.available(s, q)
                                        || !s.piles[q as usize]
                                            .last()
                                            .is_some_and(|c| c.is_face_up())
                                    {
                                        ok = false;
                                        break;
                                    }
                                    *slot = q;
                                }
                                if ok {
                                    emit(&buf[..len]);
                                }
                            }
                        }
                    }
                }
                RemovalKind::ContiguousSumMultiple { divisor, max_len } => {
                    let div = (*divisor as u32).max(1);
                    let min_l = r.min_len.unwrap_or(1) as usize;
                    let max_l = *max_len as usize;
                    let max_s = r.max_sum.map(|m| m as u32);
                    let face_ten = r.face_ten;
                    let mut buf: Vec<u16> = Vec::with_capacity(max_l);
                    for (gi, g) in self.groups.iter().enumerate() {
                        if r.from & (1 << gi) == 0 {
                            continue;
                        }
                        let start = g.start;
                        let end = g.start + g.count;
                        for p in start..end {
                            let mut sum = 0u32;
                            buf.clear();
                            for k in 0..max_l {
                                let q = p + k as u16;
                                if q >= end || !self.available(s, q) {
                                    break;
                                }
                                let Some(&c) = s.piles[q as usize].last() else {
                                    break;
                                };
                                if !c.is_face_up()
                                    || c.is_joker()
                                    || r.exclude_ranks.contains(&c.rank())
                                {
                                    break;
                                }
                                let val = if face_ten && c.rank() > 10 {
                                    10
                                } else {
                                    c.rank() as u32
                                };
                                sum += val;
                                if max_s.is_some_and(|m| sum > m) {
                                    break;
                                }
                                buf.push(q);
                                let len = k + 1;
                                if len >= min_l
                                    && sum % div == 0
                                    && only.is_none_or(|o| o >= p && o <= q)
                                    && neighbours(&buf)
                                {
                                    let action = if len <= 4 {
                                        removal_action(ri, &buf)
                                    } else {
                                        Action::RemoveRange {
                                            rule: ri as u8,
                                            start: p,
                                            len: len as u16,
                                        }
                                    };
                                    out.push(Move::new(action));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Would a pile holding `have` stay within `sl` after `add` is put on it?
pub(super) fn sum_within(sl: &SumLimit, have: &[Card], add: &[Card], max_cards: u16) -> bool {
    let mut total = 0u16;
    let mut lifted = false;
    for c in have.iter().chain(add) {
        if c.is_joker() {
            return false;
        }
        let r = c.rank();
        if sl.lift_ranks.contains(&r) {
            lifted = true;
        } else if let Some(&v) = sl.values.get((r as usize).saturating_sub(1)) {
            total += v;
        } else {
            return false;
        }
    }
    if lifted && total < sl.target {
        total = sl.target;
    }
    total <= sl.target && (have.len() + add.len() < max_cards as usize || total == sl.target)
}

/// A removal of the top cards of `piles` under rule `rule`.
fn removal_action(rule: usize, piles: &[u16]) -> Action {
    let mut a = [u16::MAX; 4];
    let mut v = piles.to_vec();
    v.sort_unstable();
    let len = v.len().min(4);
    a[..len].copy_from_slice(&v[..len]);
    Action::Remove {
        rule: rule as u8,
        n: len as u8,
        piles: a,
    }
}

#[cfg(test)]
mod sum_tests {
    use super::*;

    fn c(s: &str) -> Card {
        s.parse().unwrap()
    }

    #[test]
    fn totals_cap_lift_and_complete() {
        let sl = SumLimit::new(10, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 0, 0, 0]).lift_ranks(&[10]);
        // 5 + 4 + 1 is fine, and a fourth card must finish the total.
        assert!(sum_within(&sl, &[c("5S"), c("4H")], &[c("AS")], 4));
        assert!(!sum_within(
            &sl,
            &[c("5S"), c("4H"), c("AS")],
            &[c("2S")],
            4
        ));
        assert!(sum_within(&sl, &[c("5S"), c("4H"), c("AS")], &[c("QS")], 4));
        // Over the target.
        assert!(!sum_within(&sl, &[c("9S")], &[c("2H")], 4));
        // A ten lifts a low total to ten, as long as the pips themselves stay within it.
        assert!(sum_within(&sl, &[c("3S")], &[c("10H")], 4));
        assert!(sum_within(&sl, &[c("3S"), c("10H")], &[c("AS")], 4));
        assert!(!sum_within(&sl, &[c("3S"), c("10H")], &[c("9S")], 4));
        assert!(sum_within(&sl, &[c("3S"), c("10H")], &[c("KS")], 4));
    }
}
