//! Stock dealing, redeals, round deals, fan deals, grid hole-filling, and `can_deal`.

mod deal;
mod redeal;
mod rounds;

use crate::rules::{PileKind, RedealHow};

use super::super::counters::AuxCtx;
use super::super::ir::eval_cond;
use super::super::{Game, Group, Op, Redeal, State, Stock};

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
