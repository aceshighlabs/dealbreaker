//! Stock dealing rounds, waste redeals, fan deals, and low-level stock transfer helpers.

use crate::rules::PileKind;

use super::super::super::deal;
use super::super::super::{Game, Op, State, Stock};

impl Game {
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

    pub(super) fn gather_pile_face_down(&self, s: &mut State, j: &mut Vec<Op>, from: u16, to: u16) {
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

    pub(super) fn needs_redeal_count(&self, s: &State, st: &Stock) -> bool {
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
    pub(super) fn redeal_empty_stock(&self, s: &mut State, j: &mut Vec<Op>, st: &Stock) -> bool {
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
            if st.redeal_shuffle {
                self.shuffle_pile(s, j, st.pile);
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
    pub(super) fn deal_stock_round(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        st: &Stock,
        stock_len: u16,
    ) {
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
    pub(super) fn deal_down(&self, s: &mut State, j: &mut Vec<Op>, from: u16, to: u16) {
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

    pub(super) fn fan_deal(&self, s: &mut State, j: &mut Vec<Op>, st: &Stock, rows_gi: u16) {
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
        let plan = deal::plan_set_aside(sa, step.count.unwrap_or(1), targets.len(), || pack.next());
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
}
