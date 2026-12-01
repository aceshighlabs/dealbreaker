//! Stock dealing, redeals, round deals, fan deals, grid hole-filling, and `can_deal`.

use crate::card::Card;
use crate::rng::Rng;
use crate::rules::{PileKind, RedealHow};

use super::super::counters::AuxCtx;
use super::super::ir::eval_cond;
use super::super::{Game, Group, Op, Redeal, Rounds, State, Stock};

impl Game {
    /// Total redeals allowed for `st` in position `s`, including any dynamic `bonus_redeals`.
    pub(crate) fn effective_redeals(&self, s: &State, st: &Stock) -> u32 {
        let Some(br) = &st.bonus_redeals else {
            return st.redeals;
        };
        let Some(&g0) = br.groups.first() else {
            return st.redeals;
        };
        let n = self.groups[g0 as usize].count;
        let thr = br.threshold as usize;
        let mut bonus = 0u32;
        let mut i = 0u16;
        while i + 1 < n {
            let l1: usize = br
                .groups
                .iter()
                .map(|&gi| s.piles[(self.groups[gi as usize].start + i) as usize].len())
                .sum();
            let l2: usize = br
                .groups
                .iter()
                .map(|&gi| s.piles[(self.groups[gi as usize].start + i + 1) as usize].len())
                .sum();
            if l1 + l2 >= 2 * thr {
                bonus += 2;
            } else if l1 >= thr || l2 >= thr {
                bonus += 1;
            }
            i += 2;
        }
        let total = st.redeals.saturating_add(bonus);
        br.max_redeals.map_or(total, |cap| total.min(cap))
    }

    /// Can secondary stock group `gi` deal one card onto its target's first pile?
    pub(crate) fn can_deal_secondary(&self, s: &State, gi: usize) -> bool {
        let Some(ss) = &self.groups[gi].secondary_stock else {
            return false;
        };
        if s.base_rank.is_none()
            && self
                .choose_base
                .as_ref()
                .is_some_and(|cb| !cb.free_moves || cb.lock_mask >> gi & 1 != 0)
        {
            return false;
        }
        let from = self.groups[gi].start as usize;
        let to = self.groups[ss.to as usize].start as usize;
        let src_len = s.piles[from].len();
        if src_len == 0 {
            return false;
        }
        if ss.unlock_when_to_empty {
            s.piles[to].is_empty() || ss.stay_unlocked_below.is_some_and(|n| src_len < n as usize)
        } else {
            true
        }
    }

    /// Compute the target cells (in deal order) for `StockRules::fill_grid_holes_then_row`.
    pub(crate) fn grid_hole_fill_targets(&self, s: &State, st: &Stock) -> Vec<u16> {
        let stock_len = s.piles[st.pile as usize].len();
        if stock_len == 0 {
            return Vec::new();
        }
        let tg = &self.groups[st.target as usize];
        let cols = tg.columns.unwrap_or(tg.count);
        if cols == 0 {
            return Vec::new();
        }
        let rows = tg.count / cols;
        if rows == 0 {
            return Vec::new();
        }
        if st.fill_grid_holes_repeat {
            return self.grid_hole_fill_targets_repeat(s, tg, cols, stock_len);
        }
        let cell = |r: u16, c: u16| tg.start + r * cols + c;
        let mut heights = Vec::with_capacity(cols as usize);
        for c in 0..cols {
            let h = (0..rows)
                .rev()
                .find(|&r| !s.piles[cell(r, c) as usize].is_empty())
                .map_or(0, |r| r + 1);
            heights.push(h);
        }
        let max_h = heights.iter().copied().max().unwrap_or(0);
        if max_h == 0
            || (heights.iter().all(|&h| h == max_h)
                && (0..cols).all(|c| !s.piles[cell(0, c) as usize].is_empty())
                && max_h < rows)
        {
            return (0..cols).take(stock_len).map(|c| cell(max_h, c)).collect();
        }
        let mut out = Vec::new();
        let mut rem = stock_len;
        let mut phase1_row = vec![None::<u16>; cols as usize];
        // Phase 1: lowest empty cell (r, c) with r < max_h - 1 where (r + 1, c) is non-empty.
        if max_h >= 2 {
            for c in 0..cols {
                if rem == 0 {
                    break;
                }
                if let Some(r) = (0..max_h - 1).rev().find(|&r| {
                    s.piles[cell(r, c) as usize].is_empty()
                        && !s.piles[cell(r + 1, c) as usize].is_empty()
                }) {
                    out.push(cell(r, c));
                    phase1_row[c as usize] = Some(r);
                    rem -= 1;
                }
            }
        }
        // Phase 2: topmost remaining empty cell (r, c) with r < max_h.
        for c in 0..cols {
            if rem == 0 {
                break;
            }
            if let Some(r) = (0..max_h).find(|&r| {
                phase1_row[c as usize] != Some(r) && s.piles[cell(r, c) as usize].is_empty()
            }) {
                out.push(cell(r, c));
                rem -= 1;
            }
        }
        out
    }

    fn grid_hole_fill_targets_repeat(
        &self,
        s: &State,
        tg: &Group,
        cols: u16,
        stock_len: usize,
    ) -> Vec<u16> {
        let rows = tg.count / cols;
        let cell = |r: u16, c: u16| tg.start + r * cols + c;
        let mut filled = vec![false; (rows * cols) as usize];
        for r in 0..rows {
            for c in 0..cols {
                filled[(r * cols + c) as usize] = !s.piles[cell(r, c) as usize].is_empty();
            }
        }
        let counts: Vec<u16> = (0..cols)
            .map(|c| {
                (0..rows)
                    .filter(|&r| filled[(r * cols + c) as usize])
                    .count() as u16
            })
            .collect();
        let max_col = counts.iter().copied().max().unwrap_or(0);
        let top_full = (0..cols).all(|c| filled[c as usize]);
        if top_full && counts.iter().all(|&n| n == max_col) {
            if max_col >= rows {
                return Vec::new();
            }
            return (0..cols)
                .take(stock_len)
                .map(|c| cell(max_col, c))
                .collect();
        }
        let depth = max_col.max(1).min(rows);
        let mut rem = stock_len;
        let mut out = Vec::new();
        loop {
            let mut any = false;
            for c in 0..cols {
                if rem == 0 {
                    break;
                }
                if let Some(top) = (0..depth).find(|&r| filled[(r * cols + c) as usize]) {
                    if top > 0 {
                        filled[((top - 1) * cols + c) as usize] = true;
                        out.push(cell(top - 1, c));
                        rem -= 1;
                        any = true;
                    }
                }
            }
            if !any || rem == 0 {
                break;
            }
        }
        loop {
            let mut any = false;
            for c in 0..cols {
                if rem == 0 {
                    break;
                }
                if let Some(r) = (0..depth).find(|&r| !filled[(r * cols + c) as usize]) {
                    filled[(r * cols + c) as usize] = true;
                    out.push(cell(r, c));
                    rem -= 1;
                    any = true;
                }
            }
            if !any || rem == 0 {
                break;
            }
        }
        out
    }

    /// Can the stock deal (or the waste be turned back) now?
    pub fn can_deal(&self, s: &State) -> bool {
        if s.piles.len() != self.num_piles() {
            return false;
        }
        if s.base_rank.is_none()
            && self.choose_base.as_ref().is_some_and(|cb| {
                !cb.free_moves
                    || self.stock.as_ref().is_some_and(|st| {
                        cb.lock_mask >> self.pile_group[st.pile as usize] & 1 != 0
                    })
            })
        {
            return false;
        }
        if !self.aux_allows(s, AuxCtx::Deal) {
            return false;
        }
        if let Some(rd) = &self.redeal {
            return self.can_tableau_redeal(s, rd);
        }
        let Some(st) = &self.stock else { return false };
        if st.redeal_switch_to_auto_refill.is_some() && s.redeals_used >= 1 {
            return false;
        }
        if let Some(r) = &self.rounds {
            return !s.piles[r.starter as usize].is_empty()
                && s.piles[st.pile as usize].len() >= self.round_cards(r);
        }
        if let Some(grp_gi) = st.sweep_group_on_waste {
            let to0 = self.groups[st.target as usize].start;
            return !s.piles[st.pile as usize].is_empty()
                || !s.piles[to0 as usize].is_empty()
                || self.groups[grp_gi as usize]
                    .piles()
                    .any(|p| !s.piles[p as usize].is_empty());
        }
        if let Some(rows_gi) = st.fan_rows {
            if !s.piles[st.pile as usize].is_empty() {
                return true;
            }
            return s.redeals_used < st.redeals
                && [st.target, rows_gi].iter().any(|&gi| {
                    self.groups[gi as usize]
                        .piles()
                        .any(|p| !s.piles[p as usize].is_empty())
                });
        }
        if st.reshuffle_at_counter.is_some_and(|n| s.aux[0] >= n) {
            return s.redeals_used < st.redeals;
        }
        if st.fill_empty_or_reshuffle {
            let stock_has = !s.piles[st.pile as usize].is_empty();
            let any_empty = st.targets.iter().any(|&p| s.piles[p as usize].is_empty());
            let any_cards = st.targets.iter().any(|&p| !s.piles[p as usize].is_empty());
            return (stock_has && any_empty)
                || (s.redeals_used < st.redeals && (stock_has || any_cards));
        }
        if st.wrap_mid_deal {
            let stock_len = s.piles[st.pile as usize].len();
            let waste_len = s.piles[self.groups[st.target as usize].start as usize].len();
            if stock_len == 0 && waste_len == 0 {
                return false;
            }
            let ncards = st.deal_count(s.redeals_used) as usize;
            return stock_len >= ncards || s.redeals_used < self.effective_redeals(s, st);
        }
        if !s.piles[st.pile as usize].is_empty() {
            if st.redeal_gather_only {
                return false;
            }
            if !st.face_up
                && s.piles[st.pile as usize]
                    .last()
                    .is_some_and(|c| c.is_face_up())
            {
                return false;
            }
            let stock_len = s.piles[st.pile as usize].len() as u16;
            if st.final_split_to.is_some() && stock_len < 2 {
                return false;
            }
            let rtargets = st.round_targets(s.redeals_used);
            let any_empty = || rtargets.iter().any(|&p| s.piles[p as usize].is_empty());
            let final_to_active = st
                .final_to
                .is_some_and(|ft| stock_len <= self.groups[ft as usize].count);
            if st.max_deals.is_some_and(|m| s.redeals_used >= m) {
                return false;
            }
            if let Some(cond) = &st.can_deal_cond {
                if !eval_cond(cond, s, st.pile, None, self) {
                    return false;
                }
            }
            if st.sweep_to_discard_round1.is_some() {
                if s.redeals_used >= 1 {
                    let dest = self.groups[st.target as usize].start;
                    return s.piles[dest as usize].len() < self.rule(dest).max_cards as usize;
                }
                return true;
            }
            let top_up_active = st.top_up_group_to.is_some_and(|(gi, n)| {
                self.groups[gi as usize]
                    .piles()
                    .any(|p| s.piles[p as usize].len() < n as usize)
            });
            if !top_up_active && st.first_empty && !any_empty() {
                return false;
            }
            if let Some(r) = st.skip_run_with_rank {
                if st
                    .targets
                    .iter()
                    .all(|&p| self.top_run_has_rank(p, &s.piles[p as usize], r))
                {
                    return false;
                }
            }
            if let Some(from) = st.skip_built_from {
                if st
                    .targets
                    .iter()
                    .all(|&p| self.is_built_from(p, &s.piles[p as usize], from))
                {
                    return false;
                }
            }
            if let Some(other_gi) = st.skip_when_same_index_full {
                let final_piles_active = st
                    .final_piles
                    .as_ref()
                    .is_some_and(|fp| stock_len as usize <= fp.len());
                if !final_to_active && !final_piles_active {
                    let tg_start = self.groups[st.target as usize].start;
                    let og_start = self.groups[other_gi as usize].start;
                    if rtargets.iter().all(|&p| {
                        let op = og_start + (p - tg_start);
                        s.piles[op as usize].len() >= self.rule(op).max_cards as usize
                    }) {
                        return false;
                    }
                }
            }
            if !top_up_active && matches!(st.target_kind, PileKind::Waste | PileKind::Foundation) {
                if let Some(&dest) = st.targets.first() {
                    let n = st
                        .deal_count(s.redeals_used)
                        .min(s.piles[st.pile as usize].len() as u16);
                    if s.piles[dest as usize].len() + n as usize
                        > self.rule(dest).max_cards as usize
                    {
                        return false;
                    }
                }
            }
            if st.fill_grid_holes_then_row && self.grid_hole_fill_targets(s, st).is_empty() {
                return false;
            }
            return true;
        }
        if let Some(discard_gi) = st.sweep_to_discard_round1 {
            let discard0 = self.groups[discard_gi as usize].start;
            return s.redeals_used < st.redeals
                && (!s.piles[discard0 as usize].is_empty()
                    || self.groups[st.target as usize]
                        .piles()
                        .any(|p| !s.piles[p as usize].is_empty()));
        }
        if let Some(gi) = st.redeal_bottom_count_from {
            let k: usize = self.groups[gi as usize]
                .piles()
                .map(|p| s.piles[p as usize].len())
                .sum();
            return s.redeals_used < st.redeals
                && k > 0
                && st
                    .targets
                    .first()
                    .is_some_and(|&t| s.piles[t as usize].len() >= k);
        }
        s.redeals_used < st.redeals
            && (self.groups[st.target as usize]
                .piles()
                .any(|p| !s.piles[p as usize].is_empty())
                || st
                    .redeal_from_groups
                    .iter()
                    .chain(st.bookend.iter())
                    .any(|&gi| {
                        self.groups[gi as usize]
                            .piles()
                            .any(|p| !s.piles[p as usize].is_empty())
                    }))
    }

    fn can_tableau_redeal(&self, s: &State, rd: &Redeal) -> bool {
        if s.redeals_used >= rd.times {
            return false;
        }
        let g = &self.groups[rd.group as usize];
        let has_refill_cards = |saw_empty: bool| {
            saw_empty
                && rd.refill.is_some_and(|rf| {
                    self.groups[rf as usize]
                        .piles()
                        .any(|p| !s.piles[p as usize].is_empty())
                })
        };
        match &rd.how {
            RedealHow::Compact { .. } => {
                let mut saw_empty = false;
                let mut can_shift = false;
                for p in g.piles() {
                    if s.piles[p as usize].is_empty() {
                        saw_empty = true;
                    } else if saw_empty {
                        can_shift = true;
                        break;
                    }
                }
                can_shift || has_refill_cards(saw_empty)
            }
            RedealHow::CompactColumns { .. } => {
                let cols = g.columns.unwrap_or(g.count);
                if cols == 0 {
                    return false;
                }
                let rows = g.count / cols;
                let mut saw_empty = false;
                let mut can_shift = false;
                for col in 0..cols {
                    let mut saw_empty_col = false;
                    for row in 0..rows {
                        let p = g.start + row * cols + col;
                        if s.piles[p as usize].is_empty() {
                            saw_empty = true;
                            saw_empty_col = true;
                        } else if saw_empty_col {
                            can_shift = true;
                        }
                    }
                }
                can_shift || has_refill_cards(saw_empty)
            }
            RedealHow::FillEmpty { .. } => {
                let has_empty = g.piles().any(|p| s.piles[p as usize].is_empty());
                has_refill_cards(has_empty)
            }
            RedealHow::RotateBottom => g.piles().any(|p| s.piles[p as usize].len() > 1),
            RedealHow::DealRows | RedealHow::DealStaircase | RedealHow::ShuffleRedeal => {
                g.piles().any(|p| !s.piles[p as usize].is_empty())
            }
            _ => true,
        }
    }

    /// Deal `count` cards face up from `from` (a stock pile) onto `to`, preserving exact undo
    /// even when the top of the stock is already face up.
    pub(crate) fn deal_from_stock(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        from: u16,
        to: u16,
        mut count: u16,
    ) {
        while count > 0
            && s.piles[from as usize]
                .last()
                .is_some_and(|c| c.is_face_up())
        {
            self.push(s, j, Op::Shift { from, to, count: 1 });
            count -= 1;
        }
        if count > 0 {
            self.push(
                s,
                j,
                Op::Turn {
                    from,
                    to,
                    count,
                    up: true,
                },
            );
        }
    }

    /// Deal one card from `st.pile` to `dst`, first diverting any matching `divert_ranks` cards
    /// onto foundations. If `flip` is false, the card is shifted without flipping face up.
    fn deal_one_with_divert(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        st: &Stock,
        dst: u16,
        flip: bool,
    ) {
        let place = |s: &mut State, j: &mut Vec<Op>| {
            if flip {
                self.deal_from_stock(s, j, st.pile, dst, 1);
            } else {
                self.push(
                    s,
                    j,
                    Op::Shift {
                        from: st.pile,
                        to: dst,
                        count: 1,
                    },
                );
            }
        };
        if st.divert_ranks.is_empty() {
            place(s, j);
            return;
        }
        while let Some(&top) = s.piles[st.pile as usize].last() {
            let c = top.up();
            if st.divert_ranks.contains(&c.rank()) {
                if let Some(fp) = self.find_foundation(s, c) {
                    self.deal_from_stock(s, j, st.pile, fp, 1);
                    continue;
                }
            }
            place(s, j);
            break;
        }
    }

    #[inline]
    fn deal_one_per_target(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        st: &Stock,
        count: u16,
        targets: &[u16],
    ) {
        for _ in 0..count {
            for &p in targets {
                if s.piles[st.pile as usize].is_empty() {
                    break;
                }
                self.deal_from_stock(s, j, st.pile, p, 1);
            }
        }
    }

    /// Deal the entire stock across `round_targets` in alternating face-down / face-up rows,
    /// finishing with a face-up row.
    fn deal_all_alternating(&self, s: &mut State, j: &mut Vec<Op>, st: &Stock) {
        let targets = st.round_targets(s.redeals_used);
        let n = targets.len();
        if let Some(q) = s.piles[st.pile as usize].len().checked_div(n) {
            let mut flip = (q & 1) != 0;
            while !s.piles[st.pile as usize].is_empty() {
                if s.piles[st.pile as usize].len() <= n {
                    flip = true;
                }
                for &p in targets {
                    if s.piles[st.pile as usize].is_empty() {
                        break;
                    }
                    self.deal_one_with_divert(s, j, st, p, flip);
                }
                flip = !flip;
            }
        }
    }

    fn gather_pile_face_down(&self, s: &mut State, j: &mut Vec<Op>, from: u16, to: u16) {
        while let Some(&top) = s.piles[from as usize].last() {
            if top.is_face_up() {
                self.push(
                    s,
                    j,
                    Op::Turn {
                        from,
                        to,
                        count: 1,
                        up: false,
                    },
                );
            } else {
                self.push(s, j, Op::Shift { from, to, count: 1 });
            }
        }
    }

    fn needs_redeal_count(&self, s: &State, st: &Stock) -> bool {
        st.redeals != u32::MAX
            || (s.redeals_used as usize) + 1 < st.count_per_round.len()
            || (s.redeals_used as usize) + 1 < st.piles_per_round.len()
            || st
                .can_deal_cond
                .as_ref()
                .is_some_and(|c| c.round_still_changes(s.redeals_used))
            || (s.redeals_used == 0
                && (st.redeal_switch_to_auto_refill.is_some()
                    || st.sweep_to_discard_round1.is_some()
                    || self.groups.iter().any(|gr| !gr.first_round_bans.is_empty())))
            || self.groups.iter().any(|gr| {
                [
                    &gr.can_accept_cond,
                    &gr.can_empty_accept_cond,
                    &gr.can_leave_cond,
                    &gr.flip_cond,
                    &gr.refill_cond,
                    &gr.compact_cond,
                ]
                .into_iter()
                .flatten()
                .any(|c| c.round_still_changes(s.redeals_used))
            })
    }

    /// Gather cards back into an empty stock. Returns `true` if the talon step is complete
    /// (already settled) and should not also deal a round.
    fn redeal_empty_stock(&self, s: &mut State, j: &mut Vec<Op>, st: &Stock) -> bool {
        let tg = &self.groups[st.target as usize];
        if st.redeal_redistribute_reverse {
            let count = tg.count as usize;
            let idx = count - 1 - (s.redeals_used as usize % count);
            let src = tg.start + idx as u16;
            let n = s.piles[src as usize].len() as u16;
            if n > 0 {
                self.push(
                    s,
                    j,
                    Op::Turn {
                        from: src,
                        to: st.pile,
                        count: n,
                        up: false,
                    },
                );
                for i in 0..n as usize {
                    let dst = tg.start + ((idx + i) % count) as u16;
                    self.deal_from_stock(s, j, st.pile, dst, 1);
                }
            }
            self.push(s, j, Op::Redeal);
            self.settle(s, j);
            return true;
        }
        if let Some(discard_gi) = st.sweep_to_discard_round1 {
            let discard0 = self.groups[discard_gi as usize].start;
            for p in tg.piles() {
                self.gather_pile_face_down(s, j, p, discard0);
            }
            self.gather_pile_face_down(s, j, discard0, st.pile);
            if self.needs_redeal_count(s, st) {
                self.push(s, j, Op::Redeal);
            }
            self.settle(s, j);
            return true;
        }
        if let Some(gi) = st.redeal_bottom_count_from {
            let k: usize = self.groups[gi as usize]
                .piles()
                .map(|p| s.piles[p as usize].len())
                .sum();
            let w = tg.start;
            let reverse = |this: &Self, s: &mut State, j: &mut Vec<Op>| {
                let n = s.piles[w as usize].len();
                for i in 0..n / 2 {
                    this.push(
                        s,
                        j,
                        Op::Swap {
                            pile: w,
                            i: i as u16,
                            j: (n - 1 - i) as u16,
                        },
                    );
                }
            };
            // Reversed, the bottom card is on top; peel the bottom `k` off one by one.
            reverse(self, s, j);
            for _ in 0..k {
                self.push(
                    s,
                    j,
                    Op::Turn {
                        from: w,
                        to: st.pile,
                        count: 1,
                        up: false,
                    },
                );
            }
            reverse(self, s, j);
            self.push(s, j, Op::Redeal);
            return false;
        }
        if st.target_kind == PileKind::Waste {
            let n = s.piles[tg.start as usize].len() as u16;
            if st.redeal_waste_onto_group {
                if n > 0 {
                    if let Some(&fg) = st.redeal_from_groups.first() {
                        let first = self.groups[fg as usize].start;
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: tg.start,
                                to: first,
                                count: 1,
                            },
                        );
                    }
                }
            } else if n > 0 {
                self.push(
                    s,
                    j,
                    Op::Turn {
                        from: tg.start,
                        to: st.pile,
                        count: n,
                        up: false,
                    },
                );
            }
            for &rgi in &st.redeal_from_groups {
                for p in self.groups[rgi as usize].piles().rev() {
                    self.gather_pile_face_down(s, j, p, st.pile);
                }
            }
            // With unlimited redeals the count can't matter, and tracking it would make every
            // pass through the stock a new position.
            if self.needs_redeal_count(s, st) {
                self.push(s, j, Op::Redeal);
            }
            if let Some(gi) = st
                .redeal_switch_to_auto_refill
                .filter(|_| s.redeals_used == 1)
            {
                if !s.piles[st.pile as usize].is_empty() {
                    self.deal_from_stock(s, j, st.pile, tg.start, 1);
                }
                for p in self.groups[gi as usize].piles() {
                    if s.piles[st.pile as usize].is_empty() {
                        break;
                    }
                    self.deal_from_stock(s, j, st.pile, p, 1);
                }
            }
            if !self.simple_settle || st.face_up || self.has_covers {
                self.settle(s, j);
            }
            return true;
        }
        let gather: Vec<u16> = if st.redeal_reverse {
            tg.piles().rev().collect()
        } else {
            tg.piles().collect()
        };
        for p in gather {
            while let Some(&top) = s.piles[p as usize].last() {
                if top.is_face_up() != (st.face_up || st.redeal_gather_only) {
                    self.push(
                        s,
                        j,
                        Op::Turn {
                            from: p,
                            to: st.pile,
                            count: 1,
                            up: st.face_up || st.redeal_gather_only,
                        },
                    );
                } else {
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: p,
                            to: st.pile,
                            count: 1,
                        },
                    );
                }
            }
        }
        for &rgi in &st.redeal_from_groups {
            for p in self.groups[rgi as usize].piles().rev() {
                self.gather_pile_face_down(s, j, p, st.pile);
            }
        }
        if let Some(bg) = st.bookend {
            for p in self.groups[bg as usize].piles() {
                self.gather_pile_face_down(s, j, p, st.pile);
            }
        }
        if st.redeal_flip_stock {
            let n = s.piles[st.pile as usize].len();
            for i in 0..n / 2 {
                self.push(
                    s,
                    j,
                    Op::Swap {
                        pile: st.pile,
                        i: i as u16,
                        j: (n - 1 - i) as u16,
                    },
                );
            }
        }
        if st.redeal_shuffle {
            self.shuffle_pile(s, j, st.pile);
        }
        if self.needs_redeal_count(s, st) {
            self.push(s, j, Op::Redeal);
        }
        if let Some(gi) = st
            .redeal_switch_to_auto_refill
            .filter(|_| s.redeals_used == 1)
        {
            if !s.piles[st.pile as usize].is_empty() {
                self.deal_from_stock(s, j, st.pile, tg.start, 1);
            }
            for p in self.groups[gi as usize].piles() {
                if s.piles[st.pile as usize].is_empty() {
                    break;
                }
                self.deal_from_stock(s, j, st.pile, p, 1);
            }
            self.settle(s, j);
            return true;
        }
        if st.redeal_gather_only {
            self.settle(s, j);
            return true;
        }
        if st.redeal_deal_all_alternating {
            self.deal_all_alternating(s, j, st);
            self.settle(s, j);
            return true;
        }
        false
    }

    /// Deal one regular (or final) round from a non-empty stock.
    fn deal_stock_round(&self, s: &mut State, j: &mut Vec<Op>, st: &Stock, stock_len: u16) {
        if let Some(discard_gi) = st.sweep_to_discard_round1 {
            let tg = &self.groups[st.target as usize];
            if s.redeals_used == 0 {
                let discard0 = self.groups[discard_gi as usize].start;
                for p in tg.piles() {
                    self.gather_pile_face_down(s, j, p, discard0);
                }
                for p in tg.piles() {
                    if s.piles[st.pile as usize].is_empty() {
                        break;
                    }
                    self.deal_from_stock(s, j, st.pile, p, 1);
                }
            } else {
                self.deal_from_stock(s, j, st.pile, tg.start, 1);
            }
            return;
        }
        if let Some((gi, target_len)) = st.top_up_group_to {
            let tg = &self.groups[gi as usize];
            if tg
                .piles()
                .any(|p| s.piles[p as usize].len() < target_len as usize)
            {
                loop {
                    let mut dealt_any = false;
                    for p in tg.piles() {
                        if s.piles[st.pile as usize].is_empty() {
                            return;
                        }
                        if s.piles[p as usize].len() < target_len as usize {
                            self.deal_from_stock(s, j, st.pile, p, 1);
                            dealt_any = true;
                        }
                    }
                    if !dealt_any {
                        break;
                    }
                }
                return;
            }
        }
        if st.fill_grid_holes_then_row {
            for p in self.grid_hole_fill_targets(s, st) {
                self.deal_from_stock(s, j, st.pile, p, 1);
            }
            return;
        }
        let count = st.deal_count(s.redeals_used);
        let round_targets = st.round_targets(s.redeals_used);
        if let Some(bg) = st.bookend {
            let bgr = &self.groups[bg as usize];
            let (first, last) = (bgr.start, bgr.start + bgr.count.saturating_sub(1));
            let bracketed = s.redeals_used < st.redeals;
            if bracketed && !s.piles[st.pile as usize].is_empty() {
                self.deal_from_stock(s, j, st.pile, first, 1);
            }
            self.deal_one_per_target(s, j, st, count, round_targets);
            if bracketed && !s.piles[st.pile as usize].is_empty() {
                self.deal_from_stock(s, j, st.pile, last, 1);
            }
            return;
        }
        if let Some(ft) = st
            .final_to
            .filter(|&ft| stock_len <= self.groups[ft as usize].count)
        {
            let fg = &self.groups[ft as usize];
            for p in fg.piles() {
                if s.piles[st.pile as usize].is_empty() {
                    break;
                }
                self.deal_from_stock(s, j, st.pile, p, 1);
            }
            return;
        }
        if let Some(fp) = st
            .final_piles
            .as_ref()
            .filter(|fp| stock_len as usize <= fp.len())
        {
            for &p in fp {
                if s.piles[st.pile as usize].is_empty() {
                    break;
                }
                self.deal_from_stock(s, j, st.pile, p, 1);
            }
            return;
        }
        let skip_full = |s: &State, p: u16| -> bool {
            st.skip_when_same_index_full.is_some_and(|ogi| {
                let idx = p - self.groups[st.target as usize].start;
                let op = self.groups[ogi as usize].start + idx;
                s.piles[op as usize].len() >= self.rule(op).max_cards as usize
            })
        };
        match st.target_kind {
            PileKind::Waste | PileKind::Foundation => {
                if let Some(&dst) = round_targets.first() {
                    let n = count.min(stock_len);
                    self.deal_from_stock(s, j, st.pile, dst, n);
                }
            }
            _ if st.first_empty => {
                if let Some(p) = round_targets
                    .iter()
                    .copied()
                    .find(|&p| !skip_full(s, p) && s.piles[p as usize].is_empty())
                {
                    let n = count.min(stock_len);
                    self.deal_from_stock(s, j, st.pile, p, n);
                }
            }
            _ if st.open_next_on_rank.is_some() => {
                if let (Some(r), Some(&fallback)) = (st.open_next_on_rank, round_targets.first()) {
                    for _ in 0..count {
                        let Some(&top) = s.piles[st.pile as usize].last() else {
                            break;
                        };
                        let last_non_empty = round_targets
                            .iter()
                            .rev()
                            .copied()
                            .find(|&p| !s.piles[p as usize].is_empty());
                        let dst = if !top.is_joker() && top.rank() == r {
                            round_targets
                                .iter()
                                .copied()
                                .find(|&p| s.piles[p as usize].is_empty())
                                .or(last_non_empty)
                                .unwrap_or(fallback)
                        } else {
                            last_non_empty.unwrap_or(fallback)
                        };
                        self.deal_from_stock(s, j, st.pile, dst, 1);
                    }
                }
            }
            _ if st.skip_run_with_rank.is_some() => {
                if let Some(r) = st.skip_run_with_rank {
                    let targets: Vec<u16> = round_targets
                        .iter()
                        .copied()
                        .filter(|&p| {
                            !skip_full(s, p) && !self.top_run_has_rank(p, &s.piles[p as usize], r)
                        })
                        .collect();
                    self.deal_one_per_target(s, j, st, count, &targets);
                }
            }
            _ if st.skip_built_from.is_some() => {
                if let Some(from) = st.skip_built_from {
                    let targets: Vec<u16> = round_targets
                        .iter()
                        .copied()
                        .filter(|&p| {
                            !skip_full(s, p) && !self.is_built_from(p, &s.piles[p as usize], from)
                        })
                        .collect();
                    self.deal_one_per_target(s, j, st, count, &targets);
                }
            }
            _ if st.skip_empty => {
                let mut targets: Vec<u16> = round_targets
                    .iter()
                    .copied()
                    .filter(|&p| !skip_full(s, p) && !s.piles[p as usize].is_empty())
                    .collect();
                if targets.is_empty() {
                    if let Some(&first_ok) = round_targets.iter().find(|&&p| !skip_full(s, p)) {
                        targets.push(first_ok);
                    }
                }
                self.deal_one_per_target(s, j, st, count, &targets);
            }
            _ if st.deal_empty_first => {
                let empties: Vec<u16> = round_targets
                    .iter()
                    .copied()
                    .filter(|&p| !skip_full(s, p) && s.piles[p as usize].is_empty())
                    .collect();
                let targets: Vec<u16> = if empties.is_empty() {
                    round_targets
                        .iter()
                        .copied()
                        .filter(|&p| !skip_full(s, p))
                        .collect()
                } else {
                    empties
                };
                self.deal_one_per_target(s, j, st, count, &targets);
            }
            _ if st.deal_per_pile => {
                for &p in round_targets {
                    if skip_full(s, p) {
                        continue;
                    }
                    let rem = s.piles[st.pile as usize].len() as u16;
                    if rem == 0 {
                        break;
                    }
                    let n = count.min(rem);
                    self.deal_from_stock(s, j, st.pile, p, n);
                }
            }
            _ => {
                if let Some(drop_gi) = st.drop_to_before_deal {
                    let tg_start = self.groups[st.target as usize].start;
                    let dg_start = self.groups[drop_gi as usize].start;
                    for &p in round_targets {
                        if !s.piles[p as usize].is_empty() {
                            let dst = dg_start + (p - tg_start);
                            self.push(
                                s,
                                j,
                                Op::Shift {
                                    from: p,
                                    to: dst,
                                    count: 1,
                                },
                            );
                        }
                    }
                }
                for r in 0..count {
                    let face_up = !(st.deal_down_then_up && r == 0);
                    for &p in round_targets {
                        if s.piles[st.pile as usize].is_empty() {
                            break;
                        }
                        if skip_full(s, p) {
                            continue;
                        }
                        self.deal_one_with_divert(s, j, st, p, face_up);
                    }
                }
            }
        }
    }

    /// Deal one card from the stock face down.
    fn deal_down(&self, s: &mut State, j: &mut Vec<Op>, from: u16, to: u16) {
        if s.piles[from as usize]
            .last()
            .is_some_and(|c| c.is_face_up())
        {
            self.push(
                s,
                j,
                Op::Turn {
                    from,
                    to,
                    count: 1,
                    up: false,
                },
            );
        } else {
            self.push(s, j, Op::Shift { from, to, count: 1 });
        }
    }

    /// The stock deals a round: the last round (if scored) is swept to the discard pile, then
    /// the crib's face-down cards and the first hand are dealt.
    fn round_deal(&self, s: &mut State, j: &mut Vec<Op>, r: &Rounds) {
        let Some(sp) = self.stock_pile else {
            debug_assert!(false, "rounds need a stock");
            return;
        };
        let sweep = |this: &Game, s: &mut State, j: &mut Vec<Op>, p: u16| {
            let n = s.piles[p as usize].len() as u16;
            if n > 0 {
                this.push(
                    s,
                    j,
                    Op::Shift {
                        from: p,
                        to: r.discard,
                        count: n,
                    },
                );
            }
        };
        if !s.piles[r.starter as usize].is_empty() {
            for &h in r.hands.iter().rev() {
                for p in self.groups[h as usize].piles().rev() {
                    sweep(self, s, j, p);
                }
            }
            for p in self.groups[r.crib as usize].piles().rev() {
                sweep(self, s, j, p);
            }
            sweep(self, s, j, r.starter);
        }
        let crib = self.groups[r.crib as usize].start;
        for k in 0..r.crib_down {
            if !s.piles[sp as usize].is_empty() {
                self.deal_down(s, j, sp, crib + k);
            }
        }
        let hand = self.groups[r.hands[0] as usize].start;
        for k in 0..r.hand_size {
            if !s.piles[sp as usize].is_empty() {
                self.deal_from_stock(s, j, sp, hand + k, 1);
            }
        }
    }

    /// Cards in the stock a round's deal needs.
    pub(crate) fn round_cards(&self, r: &Rounds) -> usize {
        r.crib_down as usize + r.hands.len() * r.hand_size as usize + 1
    }

    /// What follows a move in a round game: the second hand is dealt once its time comes, and a
    /// round whose crib and hands are full is scored.
    pub(super) fn round_after_move(&self, s: &mut State, j: &mut Vec<Op>, r: &Rounds) {
        let Some(sp) = self.stock_pile else {
            debug_assert!(false, "rounds need a stock");
            return;
        };
        let crib: Vec<u16> = self.groups[r.crib as usize].piles().collect();
        if r.hands.len() == 2 {
            let h2 = self.groups[r.hands[1] as usize].start;
            let n = r.next_hand_after as usize;
            if crib[..n].iter().all(|&p| !s.piles[p as usize].is_empty())
                && crib[n..].iter().all(|&p| s.piles[p as usize].is_empty())
                && s.piles[h2 as usize].is_empty()
            {
                for k in 0..r.hand_size {
                    if !s.piles[sp as usize].is_empty() {
                        self.deal_from_stock(s, j, sp, h2 + k, 1);
                    }
                }
            }
        }
        let full = crib.iter().all(|&p| !s.piles[p as usize].is_empty())
            && r.hands.iter().all(|&h| {
                let start = self.groups[h as usize].start;
                (0..r.keep).all(|k| !s.piles[(start + k) as usize].is_empty())
            });
        if !full || !s.piles[r.starter as usize].is_empty() || s.piles[sp as usize].is_empty() {
            return;
        }
        for &p in &crib {
            if s.piles[p as usize].last().is_some_and(|c| !c.is_face_up()) {
                self.push(s, j, Op::Flip(p));
            }
        }
        self.deal_from_stock(s, j, sp, r.starter, 1);
        let Some(&starter) = s.piles[r.starter as usize].last() else {
            debug_assert!(false, "starter card was just dealt");
            return;
        };
        let top = |p: u16| s.piles[p as usize].last().copied();
        let line = |piles: Vec<u16>| -> Vec<Card> { piles.into_iter().filter_map(top).collect() };
        let mut points =
            crate::score::cribbage_hand(&r.points, &line(crib.clone()), Some(starter), true);
        for &h in &r.hands {
            let start = self.groups[h as usize].start;
            points += crate::score::cribbage_hand(
                &r.points,
                &line((start..start + r.keep).collect()),
                Some(starter),
                true,
            );
        }
        if starter.rank() == 11 {
            points += r.points.heels;
        }
        let was = s.aux[0];
        let now = was.saturating_add(points.min(i16::MAX as u32) as i16);
        self.push(s, j, Op::SetAux { slot: 0, was, now });
    }

    fn fan_deal(&self, s: &mut State, j: &mut Vec<Op>, st: &Stock, rows_gi: u16) {
        let fan = &self.groups[st.target as usize];
        let rows = &self.groups[rows_gi as usize];
        let open = s.aux[0];
        if open >= 0 {
            let dst = rows.start + open as u16;
            for p in fan.piles() {
                while !s.piles[p as usize].is_empty() {
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: p,
                            to: dst,
                            count: 1,
                        },
                    );
                }
            }
        }
        if !s.piles[st.pile as usize].is_empty() {
            self.deal_from_stock(s, j, st.pile, fan.start, 1);
            let Some(&c) = s.piles[fan.start as usize].last() else {
                debug_assert!(false, "card was just dealt to fan");
                return;
            };
            let now = i16::from(c.rank()) - 1;
            let was = s.aux[0];
            self.push(s, j, Op::SetAux { slot: 0, was, now });
            let row = rows.start + now as u16;
            let room = fan.count.saturating_sub(1);
            let n = s.piles[row as usize].len() as u16;
            let extra = n.saturating_sub(room);
            for i in 0..extra {
                let to = fan.start + room - i;
                self.push(
                    s,
                    j,
                    Op::Shift {
                        from: row,
                        to,
                        count: 1,
                    },
                );
            }
            let m = n - extra;
            for i in 0..m {
                let to = fan.start + m - i;
                self.push(
                    s,
                    j,
                    Op::Shift {
                        from: row,
                        to,
                        count: 1,
                    },
                );
            }
            return;
        }
        // Stock out: gather the piles and deal them out again.
        for p in rows.piles().rev() {
            self.gather_pile_face_down(s, j, p, st.pile);
        }
        if self.needs_redeal_count(s, st) {
            self.push(s, j, Op::Redeal);
        }
        let was = s.aux[0];
        if was != -1 {
            self.push(
                s,
                j,
                Op::SetAux {
                    slot: 0,
                    was,
                    now: -1,
                },
            );
        }
        let Some((step, sa)) = self.rules.deal.iter().find_map(|d| {
            (d.to == rows.name)
                .then(|| d.set_aside.as_ref().map(|sa| (d, sa)))
                .flatten()
        }) else {
            debug_assert!(false, "fan_rows validated set-aside deal step");
            return;
        };
        let targets: Vec<u16> = match &step.piles {
            None => rows.piles().collect(),
            Some(ix) => ix.iter().map(|&i| rows.start + i).collect(),
        };
        let mut pack = s.piles[st.pile as usize].iter().rev().copied();
        let plan =
            super::super::deal::plan_set_aside(sa, step.count.unwrap_or(1), targets.len(), || {
                pack.next()
            });
        for (dest, _) in plan {
            match dest {
                Some(i) => self.deal_from_stock(s, j, st.pile, targets[i], 1),
                None => self.push(
                    s,
                    j,
                    Op::Shift {
                        from: st.pile,
                        to: fan.start,
                        count: 1,
                    },
                ),
            }
        }
        let n = s.piles[fan.start as usize].len() as u16;
        if n > 0 {
            self.push(
                s,
                j,
                Op::Shift {
                    from: fan.start,
                    to: st.pile,
                    count: n,
                },
            );
        }
    }

    /// One stock action: deal, or turn the waste back. Returns false if neither is possible.
    pub(crate) fn talon_step(&self, s: &mut State, j: &mut Vec<Op>) -> bool {
        if !self.can_deal(s) {
            return false;
        }
        if let Some(r) = &self.rounds {
            self.round_deal(s, j, r);
            self.settle(s, j);
            return true;
        }
        let counter_before = s.aux[0];
        self.aux_update(s, j, AuxCtx::Deal);
        if self.redeal.is_some() {
            self.tableau_redeal(s, j);
            self.settle(s, j);
            return true;
        }
        let Some(st) = self.stock.as_ref() else {
            debug_assert!(false, "can_deal verified stock exists");
            return false;
        };
        if st.reshuffle_at_counter.is_some_and(|n| counter_before >= n) {
            for &p in &st.targets {
                self.gather_pile_face_down(s, j, p, st.pile);
            }
            self.shuffle_pile(s, j, st.pile);
            self.push(s, j, Op::Redeal);
        }
        if let Some(grp_gi) = st.sweep_group_on_waste {
            let to0 = self.groups[st.target as usize].start;
            if s.piles[to0 as usize].is_empty() && !s.piles[st.pile as usize].is_empty() {
                self.deal_from_stock(s, j, st.pile, to0, 1);
            } else {
                let Some(scratch) = st.sweep_scratch else {
                    debug_assert!(false, "sweep_group_on_waste validated scratch pile");
                    return false;
                };
                let rem = s.piles[st.pile as usize].len() as u16;
                if rem > 0 {
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: st.pile,
                            to: scratch,
                            count: rem,
                        },
                    );
                }
                for p in self.groups[grp_gi as usize].piles().rev() {
                    self.gather_pile_face_down(s, j, p, st.pile);
                }
                if rem > 0 {
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: scratch,
                            to: st.pile,
                            count: rem,
                        },
                    );
                }
                for p in self.groups[grp_gi as usize].piles() {
                    if !s.piles[to0 as usize].is_empty() {
                        self.deal_from_stock(s, j, to0, p, 1);
                    } else if !s.piles[st.pile as usize].is_empty() {
                        self.deal_from_stock(s, j, st.pile, p, 1);
                    } else {
                        break;
                    }
                }
                if !s.piles[st.pile as usize].is_empty() {
                    self.deal_from_stock(s, j, st.pile, to0, 1);
                }
            }
            self.settle(s, j);
            return true;
        }
        if let Some(rows_gi) = st.fan_rows {
            self.fan_deal(s, j, st, rows_gi);
            self.settle(s, j);
            return true;
        }
        if st.wrap_mid_deal {
            let waste = self.groups[st.target as usize].start;
            let ncards = st.deal_count(s.redeals_used) as usize;
            let mut dealt = 0usize;
            let mut counted_redeal = false;
            while dealt < ncards {
                let avail = s.piles[st.pile as usize].len();
                let take = avail.min(ncards - dealt);
                if take > 0 {
                    self.deal_from_stock(s, j, st.pile, waste, take as u16);
                    dealt += take;
                }
                if dealt < ncards && !s.piles[waste as usize].is_empty() {
                    let wlen = s.piles[waste as usize].len() as u16;
                    self.push(
                        s,
                        j,
                        Op::Turn {
                            from: waste,
                            to: st.pile,
                            count: wlen,
                            up: false,
                        },
                    );
                    if !counted_redeal {
                        if self.needs_redeal_count(s, st) {
                            self.push(s, j, Op::Redeal);
                        }
                        counted_redeal = true;
                    }
                } else if take == 0 {
                    break;
                }
            }
            self.settle(s, j);
            return true;
        }
        if st.fill_empty_or_reshuffle {
            let gaps: Vec<u16> = st
                .targets
                .iter()
                .copied()
                .filter(|&p| s.piles[p as usize].is_empty())
                .collect();
            let reshuffle = gaps.is_empty() || s.piles[st.pile as usize].is_empty();
            if reshuffle {
                for &p in &st.targets {
                    self.gather_pile_face_down(s, j, p, st.pile);
                }
                self.shuffle_pile(s, j, st.pile);
            }
            let rows = if reshuffle { st.targets.clone() } else { gaps };
            for &p in &rows {
                let n = st.count.min(s.piles[st.pile as usize].len() as u16);
                if n > 0 {
                    self.deal_from_stock(s, j, st.pile, p, n);
                }
            }
            if reshuffle {
                self.push(s, j, Op::Redeal);
            }
            self.settle(s, j);
            return true;
        }
        if s.piles[st.pile as usize].is_empty() && self.redeal_empty_stock(s, j, st) {
            return true;
        }
        let stock_len = s.piles[st.pile as usize].len() as u16;
        if stock_len > 0 && !(st.final_split_to.is_some() && stock_len <= 2) {
            self.deal_stock_round(s, j, st, stock_len);
            if let Some(fa) = st.final_also_to {
                let extra = &self.groups[fa as usize];
                if stock_len == self.groups[st.target as usize].count + extra.count {
                    for p in extra.piles() {
                        if !s.piles[st.pile as usize].is_empty() {
                            self.deal_from_stock(s, j, st.pile, p, 1);
                        }
                    }
                }
            }
            if st.max_deals.is_some() {
                self.push(s, j, Op::Redeal); // counts this deal
            }
        }
        if let Some(split_dest) = st.final_split_to {
            if s.piles[st.pile as usize].len() == 2 {
                self.deal_from_stock(s, j, st.pile, split_dest, 1);
                if s.piles[st.pile as usize]
                    .last()
                    .is_some_and(|c| !c.is_face_up())
                {
                    self.push(s, j, Op::Flip(st.pile));
                }
            }
        }
        if !self.simple_settle
            && !(self.compress_talon
                && st.target_kind == PileKind::Waste
                && !st.auto
                && !st.face_up
                && !self.has_covers)
            || st.target_kind != PileKind::Waste
            || st.face_up
            || self.has_covers
        {
            self.settle(s, j);
        }
        true
    }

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
    fn tableau_redeal(&self, s: &mut State, j: &mut Vec<Op>) {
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

#[cfg(test)]
mod tests {
    use crate::game::{Action, Game, Move};
    use crate::presets;

    fn sorted_faces(s: &crate::game::State) -> Vec<u8> {
        let mut v: Vec<u8> = s.piles.iter().flatten().map(|c| c.face()).collect();
        v.sort_unstable();
        v
    }

    #[test]
    fn klondike_draw1_and_vegas_redeal_limits_and_undo() {
        // Draw-1 unlimited redeals: cycling through stock + redealing restores stock.
        let g = Game::new(presets::klondike1()).unwrap();
        let mut s = g.deal(3);
        let before = s.clone();
        let sp = g.pile_index("stock", 0).unwrap() as usize;
        let wp = g.pile_index("waste", 0).unwrap() as usize;
        let init_stock = s.piles[sp].len();

        let mut j = Vec::new();
        for _ in 0..init_stock {
            assert!(g.can_deal(&s));
            g.apply(&mut s, Move::new(Action::Deal), &mut j);
        }
        assert!(s.piles[sp].is_empty());
        assert_eq!(s.piles[wp].len(), init_stock);
        assert!(g.can_deal(&s));
        g.apply(&mut s, Move::new(Action::Deal), &mut j);
        assert_eq!(s.piles[sp].len(), init_stock);
        assert!(s.piles[wp].is_empty());
        g.undo_to(&mut s, &mut j, 0);
        assert_eq!(s, before);

        // Klondike Vegas (finite redeals): exhausting all passes disables can_deal.
        let gv = Game::new(presets::preset("klondike-vegas").unwrap()).unwrap();
        let mut sv = gv.deal(3);
        let mut jv = Vec::new();
        let mut deals = 0usize;
        while gv.can_deal(&sv) {
            gv.apply(&mut sv, Move::new(Action::Deal), &mut jv);
            deals += 1;
            assert!(deals < 200, "finite-redeal stock should eventually exhaust");
        }
        assert!(deals > 0);
        assert!(!gv.can_deal(&sv));
    }

    #[test]
    fn spider_stock_blocks_on_empty_column_and_undoes() {
        let g = Game::new(presets::spider(4)).unwrap();
        let mut s = g.deal(2);
        let tab0 = g.pile_index("tableau", 0).unwrap() as usize;
        let sp = g.pile_index("stock", 0).unwrap() as usize;
        let before = s.clone();

        // With all 10 columns non-empty, dealing moves 10 cards from stock to tableau.
        assert!(g.can_deal(&s));
        let mut j = Vec::new();
        g.apply(&mut s, Move::new(Action::Deal), &mut j);
        assert_eq!(s.piles[sp].len(), before.piles[sp].len() - 10);
        assert_eq!(s.piles[tab0].len(), before.piles[tab0].len() + 1);
        g.undo_to(&mut s, &mut j, 0);
        assert_eq!(s, before);

        // Emptying a column blocks dealing while >=10 tableau cards exist.
        s.piles[tab0].clear();
        assert!(!g.can_deal(&s));
    }

    #[test]
    fn tableau_redeals_preserve_multiset_and_undo() {
        for rules in [
            presets::cruel(),
            presets::la_belle_lucie(),
            presets::montana(),
        ] {
            let g = Game::new(rules).unwrap();
            let mut s = g.deal(4);
            // Force a card off if needed, or deal directly when legal.
            if !g.can_deal(&s) {
                continue;
            }
            let before = s.clone();
            let before_faces = sorted_faces(&s);
            let mut j = Vec::new();
            g.apply(&mut s, Move::new(Action::Deal), &mut j);
            assert_eq!(sorted_faces(&s), before_faces, "game={}", g.name());
            // Unlimited redeals (Cruel) omit redeals_used; finite redeals increment it.
            let expected_redeals = if g.redeal.as_ref().is_some_and(|r| r.times == u32::MAX) {
                before.redeals_used
            } else {
                before.redeals_used + 1
            };
            assert_eq!(s.redeals_used, expected_redeals, "game={}", g.name());
            g.undo_to(&mut s, &mut j, 0);
            assert_eq!(s, before, "undo game={}", g.name());
        }
    }
}
