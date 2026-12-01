//! Tableau redeals: regroup, shuffle, grid shuffle, compaction, and surplus arrangement.

use crate::card::Card;
use crate::rng::Rng;
use crate::rules::{PileKind, RedealHow};

use super::super::super::{Game, Group, Op, Redeal, State};

impl Game {
    fn redeal_regroup_or_shuffle(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        g: &Group,
        gp: u16,
        per_pile: u16,
        (shuffle, top_up): (bool, bool),
    ) {
        // Last pile first, so the first pile's cards end on top of the gathered stack.
        for p in g.piles().rev() {
            let n = s.piles[p as usize].len() as u16;
            if n > 0 {
                self.push(
                    s,
                    j,
                    Op::Shift {
                        from: p,
                        to: gp,
                        count: n,
                    },
                );
            }
        }
        if shuffle {
            self.shuffle_pile(s, j, gp);
        }
        // More cards than `per_pile` for every pile (a card came back from a foundation):
        // share the surplus out, an equal part to each pile and one more to the first few.
        let per = per_pile as usize;
        let count = g.count as usize;
        let surplus = s.piles[gp as usize].len().saturating_sub(per * count);
        let share = |i: usize| per + surplus / count + usize::from(i < surplus % count);
        if surplus > 0 {
            let sizes: Vec<usize> = (0..count).map(share).collect();
            self.arrange_surplus(s, j, gp, per, &sizes);
        }
        for (i, p) in g.piles().enumerate() {
            let n = share(i).min(s.piles[gp as usize].len()) as u16;
            if n == 0 {
                break;
            }
            if !top_up {
                self.push(
                    s,
                    j,
                    Op::Shift {
                        from: gp,
                        to: p,
                        count: n,
                    },
                );
            } else {
                // Face down, but the top card of a pile of two or more face up.
                let down = if n >= 2 { n - 1 } else { n };
                self.push(
                    s,
                    j,
                    Op::Turn {
                        from: gp,
                        to: p,
                        count: down,
                        up: false,
                    },
                );
                if n > down {
                    self.push(
                        s,
                        j,
                        Op::Turn {
                            from: gp,
                            to: p,
                            count: n - down,
                            up: true,
                        },
                    );
                }
            }
        }
    }

    fn redeal_compact(&self, s: &mut State, j: &mut Vec<Op>, g: &Group, refill: Option<u16>) {
        let mut write = g.start;
        for p in g.piles() {
            let n = s.piles[p as usize].len() as u16;
            if n == 0 {
                continue;
            }
            if write != p {
                self.push(
                    s,
                    j,
                    Op::Shift {
                        from: p,
                        to: write,
                        count: n,
                    },
                );
            }
            write += 1;
        }
        if let Some(src) = refill {
            let src_kind = self.groups[src as usize].kind;
            for p in write..g.start + g.count {
                let from = self.groups[src as usize]
                    .piles()
                    .find(|&q| !s.piles[q as usize].is_empty());
                let Some(from) = from else { break };
                if src_kind == PileKind::Stock {
                    self.deal_from_stock(s, j, from, p, 1);
                } else {
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from,
                            to: p,
                            count: 1,
                        },
                    );
                }
            }
        }
    }

    fn fill_empty_cells_row_major(&self, s: &mut State, j: &mut Vec<Op>, g: &Group, src: u16) {
        for p in g.piles() {
            if !s.piles[p as usize].is_empty() {
                continue;
            }
            let Some(from) = self.groups[src as usize]
                .piles()
                .find(|&q| !s.piles[q as usize].is_empty())
            else {
                break;
            };
            self.deal_from_stock(s, j, from, p, 1);
        }
    }

    fn redeal_compact_columns(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        g: &Group,
        refill: Option<u16>,
    ) {
        let Some(cols) = g.columns.filter(|&c| c > 0) else {
            debug_assert!(false, "compact_columns validated grid layout");
            return;
        };
        let rows = g.count / cols;
        for col in 0..cols {
            let mut write_row = 0u16;
            for row in 0..rows {
                let p = g.start + row * cols + col;
                let n = s.piles[p as usize].len() as u16;
                if n == 0 {
                    continue;
                }
                let write_p = g.start + write_row * cols + col;
                if write_p != p {
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: p,
                            to: write_p,
                            count: n,
                        },
                    );
                }
                write_row += 1;
            }
        }
        if let Some(src) = refill {
            self.fill_empty_cells_row_major(s, j, g, src);
        }
    }

    fn redeal_shuffle_redeal(&self, s: &mut State, j: &mut Vec<Op>, g: &Group, gp: u16) {
        for p in g.piles() {
            self.gather_pile_face_down(s, j, p, gp);
        }
        self.shuffle_pile(s, j, gp);
        for step in &self.rules.deal {
            if step.to != g.name {
                continue;
            }
            let piles: Vec<u16> = match &step.piles {
                None => g.piles().collect(),
                Some(ix) => ix.iter().map(|&i| g.start + i).collect(),
            };
            let deal_one = |s: &mut State, j: &mut Vec<Op>, dst: u16| {
                if step.face_up {
                    self.push(
                        s,
                        j,
                        Op::Turn {
                            from: gp,
                            to: dst,
                            count: 1,
                            up: true,
                        },
                    );
                } else {
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: gp,
                            to: dst,
                            count: 1,
                        },
                    );
                }
            };
            if let Some(c) = step.count {
                for _ in 0..c {
                    for &dst in &piles {
                        if s.piles[gp as usize].is_empty() {
                            break;
                        }
                        deal_one(s, j, dst);
                    }
                }
            } else if let Some(cs) = &step.counts {
                let max_c = cs.iter().copied().max().unwrap_or(0);
                for r in 0..max_c {
                    for (&dst, &c) in piles.iter().zip(cs.iter()) {
                        if r < c {
                            if s.piles[gp as usize].is_empty() {
                                break;
                            }
                            deal_one(s, j, dst);
                        }
                    }
                }
            }
        }
    }

    fn redeal_grid_shuffle(&self, s: &mut State, j: &mut Vec<Op>, rd: &Redeal, g: &Group, gp: u16) {
        let Some(cols) = g.columns.filter(|&c| c > 0) else {
            debug_assert!(false, "grid_shuffle validated grid layout");
            return;
        };
        let prefix: Vec<u16> = (0..g.count / cols)
            .map(|row| self.row_prefix(s, rd.group, row) as u16)
            .collect();
        for (row, &k) in prefix.iter().enumerate() {
            for col in k..cols {
                let p = g.start + row as u16 * cols + col;
                let n = s.piles[p as usize].len() as u16;
                if n > 0 {
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: p,
                            to: gp,
                            count: n,
                        },
                    );
                }
            }
        }
        self.shuffle_pile(s, j, gp);
        if rd.how == RedealHow::GridShuffle {
            for (row, &k) in prefix.iter().enumerate() {
                for col in k + 1..cols {
                    if s.piles[gp as usize].is_empty() {
                        break;
                    }
                    let p = g.start + row as u16 * cols + col;
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: gp,
                            to: p,
                            count: 1,
                        },
                    );
                }
            }
        } else if rd.how == RedealHow::GridShuffleEndGaps {
            for (row, &k) in prefix.iter().enumerate() {
                for col in k..cols.saturating_sub(1) {
                    if s.piles[gp as usize].is_empty() {
                        break;
                    }
                    let p = g.start + row as u16 * cols + col;
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: gp,
                            to: p,
                            count: 1,
                        },
                    );
                }
            }
        } else {
            let mut slots: Vec<u16> = Vec::new();
            for (row, &k) in prefix.iter().enumerate() {
                for col in k..cols {
                    slots.push(g.start + row as u16 * cols + col);
                }
            }
            let mut rng =
                Rng::new(s.seed ^ (s.redeals_used as u64 + 1).wrapping_mul(0x517c_c1b7_2722_0a95));
            for i in (1..slots.len()).rev() {
                let k = rng.below(i as u64 + 1) as usize;
                slots.swap(i, k);
            }
            let n_cards = s.piles[gp as usize].len();
            let mut chosen = slots[..n_cards.min(slots.len())].to_vec();
            chosen.sort_unstable();
            for p in chosen {
                if s.piles[gp as usize].is_empty() {
                    break;
                }
                self.push(
                    s,
                    j,
                    Op::Shift {
                        from: gp,
                        to: p,
                        count: 1,
                    },
                );
            }
        }
    }

    /// Gather and redeal the tableau (see [`RedealHow`]).
    pub(super) fn tableau_redeal(&self, s: &mut State, j: &mut Vec<Op>) {
        let Some(rd) = self.redeal.as_ref() else {
            debug_assert!(false, "redeal checked by caller");
            return;
        };
        let g = &self.groups[rd.group as usize];
        let gp = rd.gather;
        match rd.how {
            RedealHow::RotateBottom => {
                for p in g.piles() {
                    let n = s.piles[p as usize].len() as u16;
                    if n > 1 {
                        for i in 0..n - 1 {
                            self.push(
                                s,
                                j,
                                Op::Swap {
                                    pile: p,
                                    i,
                                    j: i + 1,
                                },
                            );
                        }
                    }
                }
            }
            RedealHow::Regroup { per_pile } => {
                self.redeal_regroup_or_shuffle(s, j, g, gp, per_pile, (false, false));
            }
            RedealHow::Shuffle { per_pile } => {
                self.redeal_regroup_or_shuffle(s, j, g, gp, per_pile, (true, false));
            }
            RedealHow::ShuffleTopUp { per_pile } => {
                self.redeal_regroup_or_shuffle(s, j, g, gp, per_pile, (true, true));
            }
            RedealHow::Compact { .. } => {
                self.redeal_compact(s, j, g, rd.refill);
            }
            RedealHow::DealRows => {
                for p in g.piles() {
                    let n = s.piles[p as usize].len();
                    for _ in 0..n {
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: p,
                                to: gp,
                                count: 1,
                            },
                        );
                    }
                }
                while !s.piles[gp as usize].is_empty() {
                    for p in g.piles() {
                        if s.piles[gp as usize].is_empty() {
                            break;
                        }
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: gp,
                                to: p,
                                count: 1,
                            },
                        );
                    }
                }
            }
            RedealHow::DealStaircase => {
                for p in g.piles() {
                    let n = s.piles[p as usize].len();
                    for _ in 0..n {
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: p,
                                to: gp,
                                count: 1,
                            },
                        );
                    }
                }
                let mut skip = 0u16;
                while !s.piles[gp as usize].is_empty() {
                    let from = (g.start + skip).min(g.start + g.count.saturating_sub(1));
                    for p in from..g.start + g.count {
                        if s.piles[gp as usize].is_empty() {
                            break;
                        }
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: gp,
                                to: p,
                                count: 1,
                            },
                        );
                    }
                    skip += 1;
                }
            }
            RedealHow::RedistributePile => {
                let count = g.count as usize;
                let k = (s.redeals_used as usize) % count;
                let src = g.start + k as u16;
                let n = s.piles[src as usize].len();
                if n > 0 {
                    for _ in 0..n {
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: src,
                                to: gp,
                                count: 1,
                            },
                        );
                    }
                    for i in 0..n {
                        let dst = g.start + ((k + i) % count) as u16;
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: gp,
                                to: dst,
                                count: 1,
                            },
                        );
                    }
                }
            }
            RedealHow::ShuffleRedeal => {
                self.redeal_shuffle_redeal(s, j, g, gp);
            }
            RedealHow::ShuffleFill {
                per_pile,
                ref divert_ranks,
                ..
            } => {
                let Some(reserve) = rd.refill else {
                    debug_assert!(false, "shuffle_fill validated reserve");
                    return;
                };
                self.gather_pile_face_down(s, j, reserve, gp);
                for p in g.piles() {
                    self.gather_pile_face_down(s, j, p, gp);
                }
                self.shuffle_pile(s, j, gp);
                for p in g.piles() {
                    while s.piles[p as usize].len() < per_pile as usize {
                        let Some(&top) = s.piles[gp as usize].last() else {
                            break;
                        };
                        let fp = divert_ranks
                            .contains(&top.rank())
                            .then(|| self.find_foundation(s, top.up()))
                            .flatten();
                        self.deal_from_stock(s, j, gp, fp.unwrap_or(p), 1);
                    }
                }
                let left = s.piles[gp as usize].len() as u16;
                if left > 0 {
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: gp,
                            to: reserve,
                            count: left,
                        },
                    );
                }
            }
            RedealHow::GridShuffle
            | RedealHow::GridShuffleRandomGaps
            | RedealHow::GridShuffleEndGaps => {
                self.redeal_grid_shuffle(s, j, rd, g, gp);
            }
            RedealHow::CompactColumns { .. } => {
                self.redeal_compact_columns(s, j, g, rd.refill);
            }
            RedealHow::FillEmpty { .. } => {
                if let Some(src) = rd.refill {
                    self.fill_empty_cells_row_major(s, j, g, src);
                }
            }
        }
        if rd.times != u32::MAX {
            self.push(s, j, Op::Redeal);
        }
    }

    fn arrange_surplus(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        pile: u16,
        per_pile: usize,
        sizes: &[usize],
    ) {
        let cards = s.piles[pile as usize].clone();
        let n = cards.len();
        // The order the cards are dealt in.
        let mut dealt: Vec<Card> = Vec::with_capacity(n);
        let mut end = n;
        while end > 0 {
            let start = end.saturating_sub(per_pile);
            dealt.extend_from_slice(&cards[start..end]);
            end = start;
        }
        // The pile, bottom first, that block moves from the top will cut into those shares.
        let mut want: Vec<Card> = Vec::with_capacity(n);
        let mut cuts = Vec::with_capacity(sizes.len());
        let mut at = 0;
        for &size in sizes {
            let size = size.min(n - at);
            cuts.push(&dealt[at..at + size]);
            at += size;
        }
        for chunk in cuts.iter().rev() {
            want.extend_from_slice(chunk);
        }
        let mut have = cards;
        for t in 0..n {
            if have[t] == want[t] {
                continue;
            }
            let Some(k) = (t + 1..n).find(|&k| have[k] == want[t]) else {
                debug_assert!(false, "arranged surplus must contain the same cards");
                return;
            };
            have.swap(t, k);
            self.push(
                s,
                j,
                Op::Swap {
                    pile,
                    i: t as u16,
                    j: k as u16,
                },
            );
        }
    }
}
