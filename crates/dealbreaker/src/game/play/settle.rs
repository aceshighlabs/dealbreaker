//! Automatic post-move settling (`settle_with`): auto-flip, compaction, refills,
//! auto-foundations, flushes, and fission shifts driven by compiled [`SettleEffect`] IR.

use crate::rules::PileKind;

use super::super::counters::AuxCtx;
use super::super::ir::{eval_cond, SettleEffect};
use super::super::{CompiledLeaveRefill, Game, Group, Op, State};

impl Game {
    /// Automatic follow-ups: turn up exposed cards, refill emptied piles, deal to an empty
    /// waste when the stock deals by itself.
    #[inline]
    pub(crate) fn settle(&self, s: &mut State, j: &mut Vec<Op>) {
        self.settle_with(s, j, &[]);
    }

    #[inline]
    fn should_auto_flip(&self, s: &State, p: u16, check_available: bool) -> bool {
        let g = self.group_of(p);
        if !g.settle_effects.is_empty() {
            if let Some(tg) = g.face_down_while_same_index_non_empty {
                let tp = self.groups[tg as usize].start + (p - g.start);
                let want_down = !s.piles[tp as usize].is_empty();
                return s.piles[p as usize]
                    .last()
                    .is_some_and(|c| c.is_face_up() == want_down);
            }
            if !s.piles[p as usize].last().is_some_and(|c| !c.is_face_up()) {
                return false;
            }
            for eff in &g.settle_effects {
                if let SettleEffect::FlipCond { cond, .. } = eff {
                    if !eval_cond(cond, s, p, None, self) {
                        return false;
                    }
                    if g.no_flip {
                        return true;
                    }
                }
            }
        } else if !s.piles[p as usize].last().is_some_and(|c| !c.is_face_up()) {
            return false;
        }
        !g.no_flip
            && g.secondary_stock.is_none()
            && (g.kind != PileKind::Stock || self.stock.as_ref().is_some_and(|st| st.face_up))
            && (!g.flip_only_last || s.piles[p as usize].len() == 1)
            && (!check_available || self.available(s, p))
    }

    fn settle_compact(&self, s: &mut State, j: &mut Vec<Op>) -> bool {
        let mut changed = false;
        for g in self.groups.iter().filter(|g| !g.settle_effects.is_empty()) {
            for eff in &g.settle_effects {
                if matches!(eff, SettleEffect::Compact) {
                    if let Some(cond) = &g.compact_cond {
                        if !eval_cond(cond, s, g.start, None, self) {
                            continue;
                        }
                    }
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
                            changed = true;
                        }
                        write += 1;
                    }
                }
            }
        }
        for g in self.groups.iter().filter(|g| !g.settle_effects.is_empty()) {
            for eff in &g.settle_effects {
                if matches!(eff, SettleEffect::CompactFaceUp) {
                    for p in g.start..g.start + g.count.saturating_sub(1) {
                        if s.piles[p as usize].is_empty() && !s.piles[p as usize + 1].is_empty() {
                            let n = self.movable(s, p + 1) as u16;
                            if n > 0 {
                                self.push(
                                    s,
                                    j,
                                    Op::Shift {
                                        from: p + 1,
                                        to: p,
                                        count: n,
                                    },
                                );
                                changed = true;
                            }
                        }
                    }
                }
            }
        }
        changed
    }

    /// The first group in `g.refill_from` with a card to give; within it, the pile chosen by
    /// `refill_same_index`, `refill_nearest`, `refill_largest`, or lowest index.
    fn find_refill_source(&self, s: &State, g: &Group, dst: u16) -> Option<u16> {
        g.refill_from.iter().find_map(|&rg| {
            let rg = &self.groups[rg as usize];
            let eligible = |q: u16| {
                s.piles[q as usize].last().is_some_and(|c| {
                    c.is_face_up() || rg.kind == PileKind::Stock || rg.flip_only_last || rg.no_flip
                })
            };
            if g.refill_same_index {
                let idx = dst - g.start;
                if idx < rg.count {
                    let q = rg.start + idx;
                    eligible(q).then_some(q)
                } else {
                    None
                }
            } else if g.refill_nearest {
                if rg.count == 0 {
                    return None;
                }
                let si = (dst - g.start) % rg.count;
                let q0 = rg.start + si;
                if eligible(q0) {
                    return Some(q0);
                }
                for d in 1..rg.count {
                    if si + d < rg.count {
                        let q = rg.start + si + d;
                        if eligible(q) {
                            return Some(q);
                        }
                    }
                    if si >= d {
                        let q = rg.start + si - d;
                        if eligible(q) {
                            return Some(q);
                        }
                    }
                }
                None
            } else if g.refill_largest {
                let mut best: Option<(u16, usize)> = None;
                for q in rg.piles() {
                    if eligible(q) {
                        let len = s.piles[q as usize].len();
                        if best.is_none_or(|(_, bl)| len > bl) {
                            best = Some((q, len));
                        }
                    }
                }
                best.map(|(q, _)| q)
            } else {
                rg.piles().find(|&q| eligible(q))
            }
        })
    }

    fn refill_pile(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        g: &Group,
        dst: u16,
        next_emptied: &mut Vec<u16>,
    ) -> bool {
        let mut changed = false;
        let mut moved = 0u16;
        while moved < g.refill_count {
            let Some(q) = self.find_refill_source(s, g, dst) else {
                break;
            };
            let need = g.refill_count - moved;
            if self.group_of(q).kind == PileKind::Stock {
                let stock_gi = self.pile_group[q as usize];
                let via_waste = self.stock.as_ref().and_then(|st| {
                    let waste_before_stock = g
                        .refill_from
                        .iter()
                        .position(|&x| x == st.target)
                        .zip(g.refill_from.iter().position(|&x| x == stock_gi))
                        .is_some_and(|(wi, si)| wi < si);
                    if st.pile == q && st.target_kind == PileKind::Waste && waste_before_stock {
                        let c = st.deal_count(s.redeals_used);
                        (c > 1).then_some((self.groups[st.target as usize].start, c))
                    } else {
                        None
                    }
                });
                if let Some((waste, c)) = via_waste {
                    let n = c.min(s.piles[q as usize].len() as u16);
                    self.deal_from_stock(s, j, q, waste, n);
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: waste,
                            to: dst,
                            count: 1,
                        },
                    );
                    moved += 1;
                } else if g.refill_first_face_down && moved == 0 {
                    if s.piles[q as usize].len() > 1 {
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: q,
                                to: dst,
                                count: 1,
                            },
                        );
                    } else {
                        self.deal_from_stock(s, j, q, dst, 1);
                    }
                    moved += 1;
                } else {
                    let n = need.min(s.piles[q as usize].len() as u16);
                    self.deal_from_stock(s, j, q, dst, n);
                    moved += n;
                }
            } else {
                let rg = self.group_of(q);
                let mut sub = 0u16;
                while moved < g.refill_count {
                    let Some(&top) = s.piles[q as usize].last() else {
                        break;
                    };
                    if g.refill_divert_ranks.contains(&top.rank()) {
                        if let Some(fp) = self.find_foundation(s, top.up()) {
                            self.deal_from_stock(s, j, q, fp, 1);
                            sub += 1;
                            continue;
                        }
                    }
                    if top.is_face_up() {
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: q,
                                to: dst,
                                count: 1,
                            },
                        );
                    } else if rg.flip_only_last || rg.no_flip {
                        self.push(
                            s,
                            j,
                            Op::Turn {
                                from: q,
                                to: dst,
                                count: 1,
                                up: true,
                            },
                        );
                    } else {
                        break;
                    }
                    moved += 1;
                    sub += 1;
                }
                if s.piles[q as usize].is_empty() {
                    next_emptied.push(q);
                }
                if sub == 0 {
                    break;
                }
            }
            changed = true;
        }
        changed
    }

    fn settle_refills(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        emptied: &[u16],
        next_emptied: &mut Vec<u16>,
    ) -> bool {
        let mut changed = false;
        for (gi, g) in self.groups.iter().enumerate() {
            if !g
                .settle_effects
                .iter()
                .any(|e| matches!(e, SettleEffect::RefillFrom { .. }))
            {
                continue;
            }
            if !self.aux_allows(s, AuxCtx::Refill { group: gi as u16 }) {
                continue;
            }
            if let Some(cond) = &g.refill_cond {
                if !cond.depends_on_self_pile() && !eval_cond(cond, s, g.start, None, self) {
                    continue;
                }
            }
            for p in g.piles() {
                if !s.piles[p as usize].is_empty()
                    || !self.available(s, p)
                    || (g.refill_on_empty && !emptied.contains(&p))
                {
                    continue;
                }
                if let Some(cond) = &g.refill_cond {
                    if cond.depends_on_self_pile() && !eval_cond(cond, s, p, None, self) {
                        continue;
                    }
                }
                if self.refill_pile(s, j, g, p, next_emptied) {
                    changed = true;
                }
            }
        }
        changed
    }

    fn settle_auto_foundations(&self, s: &mut State, j: &mut Vec<Op>, g: &Group, rank: u8) -> bool {
        let mut changed = false;
        // One card goes at a time, and the search starts again from the first pile.
        'again: loop {
            for p in g.piles() {
                let Some(&c) = s.piles[p as usize].last() else {
                    continue;
                };
                if !(c.is_face_up() && (rank == 0 || c.rank() == rank)) {
                    continue;
                }
                let Some(f) = self.find_foundation_from(s, c, Some(p)) else {
                    continue;
                };
                self.push(
                    s,
                    j,
                    Op::Shift {
                        from: p,
                        to: f,
                        count: 1,
                    },
                );
                changed = true;
                continue 'again;
            }
            break;
        }
        changed
    }

    fn settle_group_effect(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        g: &Group,
        eff: &SettleEffect,
        next_emptied: &mut Vec<u16>,
    ) -> bool {
        match eff {
            SettleEffect::ClearTops => {
                let Some((to_g, sum)) = g.clear_tops else {
                    return false;
                };
                if !g.piles().all(|p| !s.piles[p as usize].is_empty()) {
                    return false;
                }
                let total: u16 = g
                    .piles()
                    .filter_map(|p| s.piles[p as usize].last().map(|c| u16::from(c.rank())))
                    .sum();
                if total != sum {
                    return false;
                }
                let to = self.groups[to_g as usize].start;
                for p in g.piles() {
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: p,
                            to,
                            count: 1,
                        },
                    );
                }
                true
            }
            SettleEffect::ClearWhenFull => {
                let Some(to_g) = g.clear_when_full else {
                    return false;
                };
                let full = g.count > 0 && g.piles().all(|p| !s.piles[p as usize].is_empty());
                let same_rank = !g.clear_same_rank || {
                    let r0 = s.piles[g.start as usize].first().map(|c| c.rank());
                    g.piles()
                        .all(|p| s.piles[p as usize].first().map(|c| c.rank()) == r0)
                };
                if !(full && same_rank) {
                    return false;
                }
                let to = self.groups[to_g as usize].start;
                for p in g.piles() {
                    let count = s.piles[p as usize].len() as u16;
                    self.push(s, j, Op::Shift { from: p, to, count });
                }
                true
            }
            SettleEffect::SpillWhenHollow => {
                let Some(sp) = self.stock_pile else {
                    return false;
                };
                let mut changed = false;
                let n = g.count as usize;
                for p in g.piles() {
                    let pile = &s.piles[p as usize];
                    if n == 0 || pile.len() != n - 1 || pile.iter().any(|c| c.is_face_up()) {
                        continue;
                    }
                    for q in g.piles().filter(|&q| q != p) {
                        self.push(s, j, Op::Flip(p));
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: p,
                                to: q,
                                count: 1,
                            },
                        );
                    }
                    for _ in 0..n - 1 {
                        if s.piles[sp as usize].is_empty() {
                            break;
                        }
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: sp,
                                to: p,
                                count: 1,
                            },
                        );
                    }
                    if !s.piles[sp as usize].is_empty() {
                        self.deal_from_stock(s, j, sp, p, 1);
                    }
                    changed = true;
                }
                changed
            }
            SettleEffect::Staging => {
                let Some(stg) = &g.staging else {
                    return false;
                };
                let mut changed = false;
                let to = self.groups[stg.to as usize].start;
                for p in g.piles() {
                    if stg.clears(&s.piles[p as usize]) {
                        let count = s.piles[p as usize].len() as u16;
                        self.push(s, j, Op::Shift { from: p, to, count });
                        if !next_emptied.contains(&p) {
                            next_emptied.push(p);
                        }
                        changed = true;
                    }
                }
                changed
            }
            SettleEffect::TieredSet => {
                let Some(ts) = g.tiered_set else {
                    return false;
                };
                let mut changed = false;
                let to = self.groups[ts.to as usize].start;
                for p in g.piles() {
                    let up = s.piles[p as usize]
                        .iter()
                        .filter(|c| c.is_face_up())
                        .count();
                    if up >= super::super::TIERED_SET_LEN {
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: p,
                                to,
                                count: up as u16,
                            },
                        );
                        if !next_emptied.contains(&p) {
                            next_emptied.push(p);
                        }
                        changed = true;
                    }
                }
                changed
            }
            SettleEffect::PairFlush => {
                let mut changed = false;
                for p in g.piles() {
                    let pile = &s.piles[p as usize];
                    if pile.len() != 2 || !pile.iter().all(|c| c.is_face_up()) {
                        continue;
                    }
                    let (bottom, top) = (pile[0], pile[1]);
                    let Some(pf) = g
                        .pair_flush
                        .iter()
                        .find(|pf| pf.bottom_ranks.contains(&bottom.rank()))
                    else {
                        continue;
                    };
                    let pos = pf.suit_pos[bottom.suit() as usize];
                    if pos == u8::MAX {
                        continue;
                    }
                    let to = self.groups[pf.to as usize].start + u16::from(pos);
                    let flip = pf.first.is_some_and(|r| top.rank() == r);
                    if flip {
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: p,
                                to,
                                count: 1,
                            },
                        );
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: p,
                                to,
                                count: 1,
                            },
                        );
                    } else {
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: p,
                                to,
                                count: 2,
                            },
                        );
                    }
                    if !next_emptied.contains(&p) {
                        next_emptied.push(p);
                    }
                    changed = true;
                }
                changed
            }
            SettleEffect::FlushAtLen => {
                let Some(flush) = g.flush_at_len else {
                    return false;
                };
                let mut changed = false;
                let flush_to = self.groups[flush.to as usize].start;
                for p in g.piles() {
                    if s.piles[p as usize].len() == flush.len as usize {
                        if let Some(src_gi) = flush.pull_from {
                            let src_p = self.groups[src_gi as usize].start;
                            if !s.piles[src_p as usize].is_empty() {
                                self.deal_from_stock(s, j, src_p, p, 1);
                                if s.piles[src_p as usize].is_empty()
                                    && !next_emptied.contains(&src_p)
                                {
                                    next_emptied.push(src_p);
                                }
                            }
                        }
                        let total = s.piles[p as usize].len() as u16;
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: p,
                                to: flush_to,
                                count: total,
                            },
                        );
                        if !next_emptied.contains(&p) {
                            next_emptied.push(p);
                        }
                        changed = true;
                    }
                }
                changed
            }
            _ => false,
        }
    }

    /// Run post-move settling with `initial_emptied` piles tracked for `refill_on_empty` / `fission_shift`.
    pub(crate) fn settle_with(&self, s: &mut State, j: &mut Vec<Op>, initial_emptied: &[u16]) {
        if self.simple_settle {
            if !self.rules.auto_flip {
                return;
            }
            if !self.has_covers && !initial_emptied.is_empty() {
                for &p in initial_emptied {
                    if self.should_auto_flip(s, p, false) {
                        self.push(s, j, Op::Flip(p));
                    }
                }
                return;
            }
            for p in 0..s.piles.len() as u16 {
                if self.should_auto_flip(s, p, true) {
                    self.push(s, j, Op::Flip(p));
                }
            }
            return;
        }
        let mut emptied: Vec<u16> = initial_emptied.to_vec();
        let max_iters = s.piles.len().saturating_mul(16).max(256);
        for iter in 0..max_iters {
            let mut changed = false;
            for g in self.groups.iter().filter(|g| !g.settle_effects.is_empty()) {
                for eff in &g.settle_effects {
                    if matches!(eff, SettleEffect::AutoFoundationRank) {
                        if let Some(rank) = g.auto_foundation_rank {
                            if self.settle_auto_foundations(s, j, g, rank) {
                                changed = true;
                            }
                        }
                    }
                }
            }
            if self.settle_compact(s, j) {
                changed = true;
            }
            for &p in emptied.iter().rev() {
                let g = self.group_of(p);
                if !g
                    .settle_effects
                    .iter()
                    .any(|e| matches!(e, SettleEffect::FissionShift))
                    || !s.piles[p as usize].is_empty()
                {
                    continue;
                }
                let Some(cols) = g.columns.filter(|&c| c > 0) else {
                    debug_assert!(false, "fission_shift validated grid layout");
                    continue;
                };
                let mut k = 0usize;
                let mut cur = p;
                while cur - g.start >= cols {
                    cur -= cols;
                    if s.piles[cur as usize].is_empty() {
                        break;
                    }
                    k += 1;
                }
                let shift = k / 2;
                for step in 0..shift {
                    let dst = p - (step as u16) * cols;
                    let src = dst - cols;
                    let n = s.piles[src as usize].len() as u16;
                    self.push(
                        s,
                        j,
                        Op::Shift {
                            from: src,
                            to: dst,
                            count: n,
                        },
                    );
                    changed = true;
                }
            }
            let mut next_emptied: Vec<u16> = Vec::new();
            if self.settle_refills(s, j, &emptied, &mut next_emptied) {
                changed = true;
            }
            if !(self.choose_base.as_ref().is_some_and(|cb| !cb.free_moves)
                && s.base_rank.is_none())
            {
                if let Some(st) = self.stock.as_ref().filter(|st| st.auto) {
                    let target = self.groups[st.target as usize].start;
                    if st.sweep_to_discard_round1.is_some() {
                        if s.redeals_used == 0
                            && !s.piles[st.pile as usize].is_empty()
                            && self.groups[st.target as usize]
                                .piles()
                                .all(|p| s.piles[p as usize].is_empty())
                        {
                            for p in self.groups[st.target as usize].piles() {
                                if s.piles[st.pile as usize].is_empty() {
                                    break;
                                }
                                self.deal_from_stock(s, j, st.pile, p, 1);
                            }
                            changed = true;
                        }
                    } else if st.target_kind == PileKind::Waste
                        && s.piles[target as usize].is_empty()
                        && !s.piles[st.pile as usize].is_empty()
                        && st.auto_for_empty.is_none_or(|gi| {
                            iter == 0
                                && emptied.iter().any(|&q| {
                                    self.pile_group[q as usize] == gi
                                        && s.piles[q as usize].is_empty()
                                })
                        })
                    {
                        let n = st
                            .deal_count(s.redeals_used)
                            .min(s.piles[st.pile as usize].len() as u16);
                        self.aux_update(s, j, AuxCtx::Deal);
                        self.deal_from_stock(s, j, st.pile, target, n);
                        changed = true;
                        if let Some(gi) = st.auto_for_empty {
                            // The emptied piles are then refilled from what this deal left.
                            for &q in &emptied {
                                if self.pile_group[q as usize] == gi
                                    && s.piles[q as usize].is_empty()
                                    && !next_emptied.contains(&q)
                                {
                                    next_emptied.push(q);
                                }
                            }
                        }
                    }
                }
                if let Some(st) = self
                    .stock
                    .as_ref()
                    .filter(|st| s.redeals_used >= 1 && st.redeal_switch_to_auto_refill.is_some())
                {
                    if let Some(gi) = st.redeal_switch_to_auto_refill {
                        let to0 = self.groups[st.target as usize].start;
                        if s.piles[to0 as usize].is_empty() && !s.piles[st.pile as usize].is_empty()
                        {
                            self.deal_from_stock(s, j, st.pile, to0, 1);
                            changed = true;
                        }
                        for p in self.groups[gi as usize].piles() {
                            if s.piles[st.pile as usize].is_empty() {
                                break;
                            }
                            if s.piles[p as usize].is_empty() && self.available(s, p) {
                                self.deal_from_stock(s, j, st.pile, p, 1);
                                changed = true;
                            }
                        }
                    }
                }
            }
            for g in self.groups.iter().filter(|g| !g.settle_effects.is_empty()) {
                for eff in &g.settle_effects {
                    if self.settle_group_effect(s, j, g, eff, &mut next_emptied) {
                        changed = true;
                    }
                }
            }
            if self.rules.auto_flip {
                for p in 0..s.piles.len() as u16 {
                    if self.should_auto_flip(s, p, true) {
                        self.push(s, j, Op::Flip(p));
                        changed = true;
                    }
                }
            }
            if let Some(h) = &self.hooks {
                for (from, to, count) in h.auto_moves(self, s) {
                    if count > 0 && s.piles[from as usize].len() >= count as usize {
                        self.push(s, j, Op::Shift { from, to, count });
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
            emptied = next_emptied;
        }
    }

    /// Deal one card onto each empty pile of `lr.group`; if the stock runs out first, shuffle the
    /// reshuffle group back into it and carry on.
    pub(super) fn refill_on_leave(&self, s: &mut State, j: &mut Vec<Op>, lr: CompiledLeaveRefill) {
        let Some(sp) = self.stock_pile else { return };
        let group = &self.groups[lr.group as usize];
        for pass in 0..2 {
            for p in group.piles() {
                if s.piles[sp as usize].is_empty() {
                    break;
                }
                if s.piles[p as usize].is_empty() {
                    self.deal_from_stock(s, j, sp, p, 1);
                }
            }
            let still_empty = group.piles().any(|p| s.piles[p as usize].is_empty());
            let Some(rg) = lr.reshuffle_from.filter(|_| pass == 0 && still_empty) else {
                break;
            };
            let discard = self.groups[rg as usize].start;
            let n = s.piles[discard as usize].len() as u16;
            if n == 0 {
                break;
            }
            self.push(
                s,
                j,
                Op::Turn {
                    from: discard,
                    to: sp,
                    count: n,
                    up: false,
                },
            );
            self.shuffle_pile(s, j, sp);
            self.push(s, j, Op::Redeal);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::card::Card;
    use crate::game::{Action, Game, Move};
    use crate::presets;

    #[test]
    fn auto_flip_turns_exposed_card_and_undoes() {
        let g = Game::new(presets::klondike1()).unwrap();
        let mut s = g.deal(1);
        let tab1 = g.pile_index("tableau", 1).unwrap();
        let found0 = g.pile_index("foundation", 0).unwrap();

        // Put a face-down card under an Ace of Spades on tab1.
        s.piles[tab1 as usize] = vec![
            "7H".parse::<Card>().unwrap().down(),
            "AS".parse::<Card>().unwrap(),
        ];
        s.piles[found0 as usize].clear();
        let before = s.clone();

        let mut j = Vec::new();
        g.apply(
            &mut s,
            Move::new(Action::Transfer {
                from: tab1,
                to: found0,
                count: 1,
            }),
            &mut j,
        );
        assert_eq!(s.piles[tab1 as usize].len(), 1);
        assert!(s.piles[tab1 as usize][0].is_face_up());

        g.undo_to(&mut s, &mut j, 0);
        assert_eq!(s, before);
    }

    #[test]
    fn canfield_reserve_auto_refills_empty_tableau_and_undoes() {
        let g = Game::new(presets::canfield()).unwrap();
        let mut s = g.deal(5);
        let res = g.pile_index("reserve", 0).unwrap();
        let tab0 = g.pile_index("tableau", 0).unwrap();
        let tab1 = g.pile_index("tableau", 1).unwrap();

        // Set up a legal 1-card move from tab0 -> tab1 so tab0 empties and refills from reserve.
        let top_res = *s.piles[res as usize].last().unwrap();
        let res_len = s.piles[res as usize].len();
        s.piles[tab0 as usize] = vec!["5S".parse().unwrap()];
        s.piles[tab1 as usize] = vec!["6H".parse().unwrap()];
        let before = s.clone();

        let mut j = Vec::new();
        g.apply(
            &mut s,
            Move::new(Action::Transfer {
                from: tab0,
                to: tab1,
                count: 1,
            }),
            &mut j,
        );
        assert_eq!(s.piles[tab0 as usize], vec![top_res]);
        assert_eq!(s.piles[res as usize].len(), res_len - 1);

        g.undo_to(&mut s, &mut j, 0);
        assert_eq!(s, before);
    }

    #[test]
    fn monte_carlo_compact_deal_shifts_cards_and_undoes() {
        let g = Game::new(presets::monte_carlo()).unwrap();
        let mut s = g.deal(1);
        let grid0 = g.pile_index("tableau", 0).unwrap() as usize;
        let grid1 = grid0 + 1;
        // Clear the first slot so Monte Carlo's compact redeal pulls grid1 into grid0.
        s.piles[grid0].clear();
        let card1 = s.piles[grid1][0];
        let before = s.clone();

        let mut j = Vec::new();
        assert!(g.can_deal(&s));
        g.apply(&mut s, Move::new(Action::Deal), &mut j);
        assert_eq!(s.piles[grid0].first().copied(), Some(card1));

        g.undo_to(&mut s, &mut j, 0);
        assert_eq!(s, before);
    }
}
