//! Reversible state transitions, talon/redeal execution, settling, and win checks.

use crate::card::Card;
use crate::rng::Rng;
use crate::rules::*;

use super::counters::AuxCtx;
use super::{Action, Game, IllegalMove, Move, Op, Rounds, State, Win};

impl Game {
    // ----- Playing --------------------------------------------------------------------------

    pub(crate) fn do_op(&self, s: &mut State, op: Op) {
        match op {
            Op::Shift { from, to, count } => {
                let (from, to) = (from as usize, to as usize);
                if count == 1 {
                    let c = s.piles[from].pop().expect("shift from empty pile");
                    s.piles[to].push(c);
                } else {
                    let at = s.piles[from].len() - count as usize;
                    if from < to {
                        let (left, right) = s.piles.split_at_mut(to);
                        let src = &mut left[from];
                        right[0].extend_from_slice(&src[at..]);
                        src.truncate(at);
                    } else {
                        let (left, right) = s.piles.split_at_mut(from);
                        let src = &mut right[0];
                        left[to].extend_from_slice(&src[at..]);
                        src.truncate(at);
                    }
                }
            }
            Op::Turn {
                from,
                to,
                count,
                up,
            } => {
                for _ in 0..count {
                    let c = s.piles[from as usize].pop().expect("turn from empty pile");
                    s.piles[to as usize].push(if up { c.up() } else { c.down() });
                }
            }
            Op::Pick { from, to, index } => {
                let c = s.piles[from as usize].remove(index as usize);
                s.piles[to as usize].push(c);
            }
            Op::Flip(p) => {
                let c = s.piles[p as usize].last_mut().expect("flip empty pile");
                *c = c.flipped();
            }
            Op::Redeal => s.redeals_used += 1,
            Op::SetBaseRank(r) => s.base_rank = Some(r),
            Op::SetLatch { now, .. } => s.base_rank = now.then_some(1),
            Op::Swap { pile, i, j } => s.piles[pile as usize].swap(i as usize, j as usize),
            Op::SwapPiles(a, b) => s.piles.swap(a as usize, b as usize),
            Op::SetAux { slot, now, .. } => s.aux[slot as usize] = now,
        }
    }

    fn undo_op(&self, s: &mut State, op: Op) {
        match op {
            Op::Shift { from, to, count } => self.do_op(
                s,
                Op::Shift {
                    from: to,
                    to: from,
                    count,
                },
            ),
            Op::Turn {
                from,
                to,
                count,
                up,
            } => self.do_op(
                s,
                Op::Turn {
                    from: to,
                    to: from,
                    count,
                    up: !up,
                },
            ),
            Op::Pick { from, to, index } => {
                let c = s.piles[to as usize]
                    .pop()
                    .expect("pick undo from empty pile");
                s.piles[from as usize].insert(index as usize, c);
            }
            Op::Flip(p) => self.do_op(s, Op::Flip(p)),
            Op::Redeal => s.redeals_used -= 1,
            Op::SetBaseRank(_) => s.base_rank = None,
            Op::SetLatch { was, .. } => s.base_rank = was.then_some(1),
            Op::Swap { .. } => self.do_op(s, op),
            Op::SwapPiles(a, b) => s.piles.swap(a as usize, b as usize),
            Op::SetAux { slot, was, .. } => s.aux[slot as usize] = was,
        }
    }

    pub(super) fn push(&self, s: &mut State, j: &mut Vec<Op>, op: Op) {
        self.do_op(s, op);
        j.push(op);
    }

    /// Undo journal entries back to `mark`.
    pub(crate) fn undo_to(&self, s: &mut State, j: &mut Vec<Op>, mark: usize) {
        while j.len() > mark {
            let op = j.pop().unwrap();
            self.undo_op(s, op);
        }
    }

    /// Deal `count` cards face up from `from` (a stock pile) onto `to`, preserving exact undo
    /// even when the top of the stock is already face up.
    fn deal_from_stock(&self, s: &mut State, j: &mut Vec<Op>, from: u16, to: u16, mut count: u16) {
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
        st: &super::Stock,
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

    /// Deal the entire stock across `round_targets` in alternating face-down / face-up rows,
    /// finishing with a face-up row.
    fn deal_all_alternating(&self, s: &mut State, j: &mut Vec<Op>, st: &super::Stock) {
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

    fn needs_redeal_count(&self, s: &State, st: &super::Stock) -> bool {
        st.redeals != u32::MAX
            || (s.redeals_used as usize) + 1 < st.count_per_round.len()
            || (s.redeals_used as usize) + 1 < st.piles_per_round.len()
            || (s.redeals_used == 0
                && (st.only_when_empty_first_round
                    || st.redeal_switch_to_auto_refill.is_some()
                    || st.sweep_to_discard_round1.is_some()
                    || self
                        .groups
                        .iter()
                        .any(|gr| gr.accept_first_round_only || !gr.first_round_bans.is_empty())))
    }

    /// Gather cards back into an empty stock. Returns `true` if the talon step is complete
    /// (already settled) and should not also deal a round.
    fn redeal_empty_stock(&self, s: &mut State, j: &mut Vec<Op>, st: &super::Stock) -> bool {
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
                    let first = self.groups[st.redeal_from_groups[0] as usize].start;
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
    fn deal_stock_round(&self, s: &mut State, j: &mut Vec<Op>, st: &super::Stock, stock_len: u16) {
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
            let (first, last) = (bgr.start, bgr.start + bgr.count - 1);
            let bracketed = s.redeals_used < st.redeals;
            if bracketed && !s.piles[st.pile as usize].is_empty() {
                self.deal_from_stock(s, j, st.pile, first, 1);
            }
            for _ in 0..count {
                for &p in round_targets {
                    if s.piles[st.pile as usize].is_empty() {
                        break;
                    }
                    self.deal_from_stock(s, j, st.pile, p, 1);
                }
            }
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
                let n = count.min(stock_len);
                self.deal_from_stock(s, j, st.pile, round_targets[0], n);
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
                if round_targets.is_empty() {
                    return;
                }
                let r = st.open_next_on_rank.unwrap();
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
                            .unwrap_or(round_targets[0])
                    } else {
                        last_non_empty.unwrap_or(round_targets[0])
                    };
                    self.deal_from_stock(s, j, st.pile, dst, 1);
                }
            }
            _ if st.skip_run_with_rank.is_some() => {
                let r = st.skip_run_with_rank.unwrap();
                let targets: Vec<u16> = round_targets
                    .iter()
                    .copied()
                    .filter(|&p| {
                        !skip_full(s, p) && !self.top_run_has_rank(p, &s.piles[p as usize], r)
                    })
                    .collect();
                for _ in 0..count {
                    for &p in &targets {
                        if s.piles[st.pile as usize].is_empty() {
                            break;
                        }
                        self.deal_from_stock(s, j, st.pile, p, 1);
                    }
                }
            }
            _ if st.skip_built_from.is_some() => {
                let from = st.skip_built_from.unwrap();
                let targets: Vec<u16> = round_targets
                    .iter()
                    .copied()
                    .filter(|&p| {
                        !skip_full(s, p) && !self.is_built_from(p, &s.piles[p as usize], from)
                    })
                    .collect();
                for _ in 0..count {
                    for &p in &targets {
                        if s.piles[st.pile as usize].is_empty() {
                            break;
                        }
                        self.deal_from_stock(s, j, st.pile, p, 1);
                    }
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
                for _ in 0..count {
                    for &p in &targets {
                        if s.piles[st.pile as usize].is_empty() {
                            break;
                        }
                        self.deal_from_stock(s, j, st.pile, p, 1);
                    }
                }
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
                for _ in 0..count {
                    for &p in &targets {
                        if s.piles[st.pile as usize].is_empty() {
                            break;
                        }
                        self.deal_from_stock(s, j, st.pile, p, 1);
                    }
                }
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

    /// A fan deal (see `StockRules::fan_rows`).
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
        let sp = self.stock_pile.expect("rounds need a stock");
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
    fn round_after_move(&self, s: &mut State, j: &mut Vec<Op>, r: &Rounds) {
        let sp = self.stock_pile.expect("rounds need a stock");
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
        let starter = *s.piles[r.starter as usize].last().expect("the starter");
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

    fn fan_deal(&self, s: &mut State, j: &mut Vec<Op>, st: &super::Stock, rows_gi: u16) {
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
            let c = *s.piles[fan.start as usize]
                .last()
                .expect("the card just dealt");
            let now = i16::from(c.rank()) - 1;
            let was = s.aux[0];
            self.push(s, j, Op::SetAux { slot: 0, was, now });
            let row = rows.start + now as u16;
            let room = fan.count - 1;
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
        let step = self
            .rules
            .deal
            .iter()
            .find(|d| d.to == rows.name && d.set_aside.is_some())
            .expect("fan_rows validated the set-aside deal step");
        let sa = step.set_aside.as_ref().expect("found by set_aside");
        let targets: Vec<u16> = match &step.piles {
            None => rows.piles().collect(),
            Some(ix) => ix.iter().map(|&i| rows.start + i).collect(),
        };
        let mut pack = s.piles[st.pile as usize].iter().rev().copied();
        let plan =
            super::deal::plan_set_aside(sa, step.count.unwrap_or(1), targets.len(), || pack.next());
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
        let st = self.stock.as_ref().expect("can_deal verified stock exists");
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
                let scratch = st
                    .sweep_scratch
                    .expect("sweep_group_on_waste validated scratch pile");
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
        g: &super::Group,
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

    fn redeal_compact(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        g: &super::Group,
        refill: Option<u16>,
    ) {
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

    fn fill_empty_cells_row_major(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        g: &super::Group,
        src: u16,
    ) {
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
        g: &super::Group,
        refill: Option<u16>,
    ) {
        let cols = g.columns.expect("compact_columns validated grid layout");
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

    fn redeal_shuffle_redeal(&self, s: &mut State, j: &mut Vec<Op>, g: &super::Group, gp: u16) {
        for p in g.piles() {
            while let Some(&top) = s.piles[p as usize].last() {
                if top.is_face_up() {
                    self.push(
                        s,
                        j,
                        Op::Turn {
                            from: p,
                            to: gp,
                            count: 1,
                            up: false,
                        },
                    );
                } else {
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

    fn redeal_grid_shuffle(
        &self,
        s: &mut State,
        j: &mut Vec<Op>,
        rd: &super::Redeal,
        g: &super::Group,
        gp: u16,
    ) {
        let cols = g.columns.expect("grid_shuffle validated grid layout");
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
        let rd = self.redeal.as_ref().expect("redeal checked by caller");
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
                    let from = (g.start + skip).min(g.start + g.count - 1);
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
                let reserve = rd.refill.expect("shuffle_fill validated reserve");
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

    /// Shuffle a pile with the game's play seed, as a series of swaps.
    /// Reorder the gathered cards of a redeal that has more cards than `per_pile` for every pile,
    /// so that dealing `sizes[i]` cards from the top to each pile in turn (as blocks) gives every
    /// pile a run of the cards dealt in order: blocks of `per_pile` taken from the top, each kept
    /// in its own order, then cut into the piles' shares. Dealing `per_pile` to each pile in turn
    /// is already this order, so only a surplus needs it.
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
            let k = (t + 1..n)
                .find(|&k| have[k] == want[t])
                .expect("the same cards, rearranged");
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

    /// A joker has left `pile`: its remaining cards go face down back to the stock, which is
    /// then shuffled. The shuffle depends on the seed and on the stock's contents only, so
    /// states that differ just by which pile was emptied shuffle alike.
    fn detonate(&self, s: &mut State, j: &mut Vec<Op>, pile: u16) {
        let Some(sp) = self.stock_pile else { return };
        let n = s.piles[pile as usize].len() as u16;
        if n > 0 {
            self.push(
                s,
                j,
                Op::Turn {
                    from: pile,
                    to: sp,
                    count: n,
                    up: false,
                },
            );
        }
        let salt = s.piles[sp as usize]
            .iter()
            .fold(0x2545_f491_4f6c_dd1d_u64, |h, c| {
                (h ^ c.face() as u64)
                    .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    .rotate_left(23)
            });
        self.shuffle_pile_salted(s, j, sp, salt);
    }

    fn shuffle_pile(&self, s: &mut State, j: &mut Vec<Op>, pile: u16) {
        self.shuffle_pile_salted(s, j, pile, 0);
    }

    fn shuffle_pile_salted(&self, s: &mut State, j: &mut Vec<Op>, pile: u16, salt: u64) {
        let mut rng = Rng::new(
            s.seed ^ salt ^ (s.redeals_used as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15),
        );
        let n = s.piles[pile as usize].len();
        for i in (1..n).rev() {
            let k = rng.below(i as u64 + 1) as usize;
            if k != i {
                self.push(
                    s,
                    j,
                    Op::Swap {
                        pile,
                        i: i as u16,
                        j: k as u16,
                    },
                );
            }
        }
    }

    /// Automatic follow-ups: turn up exposed cards, refill emptied piles, deal to an empty
    /// waste when the stock deals by itself.
    pub(crate) fn settle(&self, s: &mut State, j: &mut Vec<Op>) {
        self.settle_with(s, j, &[]);
    }

    #[inline]
    fn should_auto_flip(&self, s: &State, p: u16, check_available: bool) -> bool {
        let g = self.group_of(p);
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
        if let Some(tg) = g.flip_when_same_index_full {
            let idx = p - g.start;
            let tp = self.groups[tg as usize].start + idx;
            return s.piles[tp as usize].len() >= self.rule(tp).max_cards as usize;
        }
        if let Some(tg) = g.flip_when_same_index_non_empty {
            let idx = p - g.start;
            let tp = self.groups[tg as usize].start + idx;
            return !s.piles[tp as usize].is_empty();
        }
        if let Some(n) = g.flip_when_all_at_most {
            if g.piles().any(|q| s.piles[q as usize].len() > n as usize) {
                return false;
            }
        }
        if g.flip_after_prev_empty && p > g.start && !s.piles[p as usize - 1].is_empty() {
            return false;
        }
        if g.flip_when_dealt_out
            && (self
                .stock_pile
                .is_some_and(|sp| !s.piles[sp as usize].is_empty())
                || self.waste.is_some_and(|w| !s.piles[w as usize].is_empty()))
        {
            return false;
        }
        if let Some(ng) = g.flip_when_any_empty {
            if !self.groups[ng as usize]
                .piles()
                .any(|q| s.piles[q as usize].is_empty())
            {
                return false;
            }
        }
        !g.no_flip
            && g.secondary_stock.is_none()
            && (g.kind != PileKind::Stock || self.stock.as_ref().is_some_and(|st| st.face_up))
            && (!g.flip_only_last || s.piles[p as usize].len() == 1)
            && (!check_available || self.available(s, p))
    }

    fn settle_compact(&self, s: &mut State, j: &mut Vec<Op>) -> bool {
        let mut changed = false;
        for g in self.groups.iter().filter(|g| g.compact) {
            if g.compact_when_stock_empty
                && self
                    .stock_pile
                    .is_some_and(|sp| !s.piles[sp as usize].is_empty())
            {
                continue;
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
        for g in self.groups.iter().filter(|g| g.compact_face_up) {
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
        changed
    }

    /// The first group in `g.refill_from` with a card to give; within it, the pile chosen by
    /// `refill_same_index`, `refill_nearest`, `refill_largest`, or lowest index.
    fn find_refill_source(&self, s: &State, g: &super::Group, dst: u16) -> Option<u16> {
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
        g: &super::Group,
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
            if g.refill_from.is_empty() {
                continue;
            }
            if !self.aux_allows(s, AuxCtx::Refill { group: gi as u16 }) {
                continue;
            }
            if let Some(gate) = g.refill_when_empty {
                if self.groups[gate as usize]
                    .piles()
                    .any(|q| !s.piles[q as usize].is_empty())
                {
                    continue;
                }
            }
            if let Some(max_stock) = g.refill_when_stock_at_most {
                if self
                    .stock_pile
                    .is_none_or(|sp| s.piles[sp as usize].len() > max_stock as usize)
                {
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
                if self.refill_pile(s, j, g, p, next_emptied) {
                    changed = true;
                }
            }
        }
        changed
    }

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
            for g in self
                .groups
                .iter()
                .filter(|g| g.auto_foundation_rank.is_some())
            {
                let rank = g.auto_foundation_rank.unwrap();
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
            }
            if self.settle_compact(s, j) {
                changed = true;
            }
            for &p in emptied.iter().rev() {
                let g = self.group_of(p);
                if !g.fission_shift || !s.piles[p as usize].is_empty() {
                    continue;
                }
                let cols = g.columns.expect("fission_shift validated grid layout");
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
                    let gi = st.redeal_switch_to_auto_refill.unwrap();
                    let to0 = self.groups[st.target as usize].start;
                    if s.piles[to0 as usize].is_empty() && !s.piles[st.pile as usize].is_empty() {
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
            for g in self.groups.iter().filter(|g| g.clear_tops.is_some()) {
                let (to_g, sum) = g.clear_tops.unwrap();
                if g.piles().all(|p| !s.piles[p as usize].is_empty()) {
                    let total: u16 = g
                        .piles()
                        .map(|p| u16::from(s.piles[p as usize].last().unwrap().rank()))
                        .sum();
                    if total == sum {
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
                        changed = true;
                    }
                }
            }
            for g in self.groups.iter().filter(|g| g.clear_when_full.is_some()) {
                let full = g.count > 0 && g.piles().all(|p| !s.piles[p as usize].is_empty());
                let same_rank = !g.clear_same_rank || {
                    let r0 = s.piles[g.start as usize].first().map(|c| c.rank());
                    g.piles()
                        .all(|p| s.piles[p as usize].first().map(|c| c.rank()) == r0)
                };
                if full && same_rank {
                    let to = self.groups[g.clear_when_full.unwrap() as usize].start;
                    for p in g.piles() {
                        let count = s.piles[p as usize].len() as u16;
                        self.push(s, j, Op::Shift { from: p, to, count });
                    }
                    changed = true;
                }
            }
            if let Some(sp) = self.stock_pile {
                for g in self.groups.iter().filter(|g| g.spill_when_hollow) {
                    for p in g.piles() {
                        let n = g.count as usize;
                        let pile = &s.piles[p as usize];
                        if pile.len() != n - 1 || pile.iter().any(|c| c.is_face_up()) {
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
                }
            }
            for g in self.groups.iter().filter(|g| g.staging.is_some()) {
                let stg = g.staging.as_ref().unwrap();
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
            }
            for g in self.groups.iter().filter(|g| g.tiered_set.is_some()) {
                let to = self.groups[g.tiered_set.unwrap().to as usize].start;
                for p in g.piles() {
                    let up = s.piles[p as usize]
                        .iter()
                        .filter(|c| c.is_face_up())
                        .count();
                    if up >= super::TIERED_SET_LEN {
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
            }
            for g in self.groups.iter().filter(|g| !g.pair_flush.is_empty()) {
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
            }
            for g in self.groups.iter().filter(|g| g.flush_at_len.is_some()) {
                let flush = g.flush_at_len.unwrap();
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
    fn refill_on_leave(&self, s: &mut State, j: &mut Vec<Op>, lr: super::CompiledLeaveRefill) {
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

    /// Play a move, recording how to undo it in `j`. The move must be legal.
    pub(crate) fn apply(&self, s: &mut State, mv: Move, j: &mut Vec<Op>) {
        for _ in 0..mv.talon {
            let ok = self.talon_step(s, j);
            debug_assert!(ok, "talon step not possible");
        }
        match mv.action {
            Action::Transfer { from, to, count } => {
                self.aux_update(
                    s,
                    j,
                    AuxCtx::Transfer {
                        from,
                        to,
                        n: count as usize,
                    },
                );
                if self.can_swap(s, from, to) {
                    self.push(s, j, Op::SwapPiles(from, to));
                    self.settle_with(s, j, &[]);
                    if self.group_of(from).swap_on_waste_match.is_some() && !self.talon_step(s, j) {
                        // The stock can do nothing: the waste's top card is turned face down, so
                        // it matches nothing and no card moves again.
                        if let Some(w) = self.waste {
                            self.push(s, j, Op::Flip(w));
                        }
                    }
                } else {
                    if let Some(discard) = self.group_of(to).replace_on_drop {
                        let existing = s.piles[to as usize].len() as u16;
                        if existing > 0 {
                            self.push(
                                s,
                                j,
                                Op::Shift {
                                    from: to,
                                    to: discard,
                                    count: existing,
                                },
                            );
                        }
                    }
                    if !self.group_of(to).push_off_to.is_empty() && !s.piles[to as usize].is_empty()
                    {
                        let push_dest = self
                            .find_push_off_target(s, to)
                            .expect("legal push_off_to target");
                        self.push(
                            s,
                            j,
                            Op::Shift {
                                from: to,
                                to: push_dest,
                                count: 1,
                            },
                        );
                    }
                    if self.group_of(from).move_face_down_top
                        && s.piles[from as usize]
                            .last()
                            .is_some_and(|c| !c.is_face_up())
                    {
                        self.push(s, j, Op::Flip(from));
                    }
                    let bomb = self.group_of(from).joker_bomb
                        && s.piles[from as usize].last().is_some_and(|c| c.is_joker());
                    self.push(s, j, Op::Shift { from, to, count });
                    if self.group_of(from).refill_self_on_leave {
                        if let Some(sp) = self.stock_pile {
                            if !s.piles[sp as usize].is_empty() {
                                self.deal_from_stock(s, j, sp, from, 1);
                            }
                        }
                    }
                    if let Some(lr) = self.group_of(from).refill_group_on_leave {
                        if s.piles[from as usize].is_empty() {
                            self.refill_on_leave(s, j, lr);
                        }
                    }
                    if bomb {
                        self.detonate(s, j, from);
                    }
                    if let Some(lg) = self.latch_group {
                        if self.stock_pile == Some(from) {
                            let now = s.piles[from as usize].is_empty()
                                || self.groups[lg as usize]
                                    .piles()
                                    .all(|q| !s.piles[q as usize].is_empty());
                            let was = s.base_rank.is_some();
                            if now != was {
                                self.push(s, j, Op::SetLatch { was, now });
                            }
                        }
                    }
                    if let Some(cb) = &self.choose_base {
                        if s.base_rank.is_none() && self.group_of(to).kind == PileKind::Foundation {
                            let r = s.piles[to as usize].last().unwrap().rank();
                            self.push(s, j, Op::SetBaseRank(r));
                            if cb.refill_from_stock {
                                if let Some(sp) = self.stock_pile {
                                    for p in self.groups[cb.from_group as usize].piles() {
                                        if s.piles[p as usize].is_empty()
                                            && !s.piles[sp as usize].is_empty()
                                        {
                                            self.deal_from_stock(s, j, sp, p, 1);
                                        }
                                    }
                                }
                            }
                            if cb.deal_waste {
                                if let Some(st) = &self.stock {
                                    if st.target_kind == PileKind::Waste
                                        && !s.piles[st.pile as usize].is_empty()
                                    {
                                        let dest = self.groups[st.target as usize].start;
                                        self.deal_from_stock(s, j, st.pile, dest, 1);
                                    }
                                }
                            }
                        }
                    }
                    self.settle_with(s, j, &[from]);
                    if let Some(r) = &self.rounds {
                        self.round_after_move(s, j, r);
                    }
                    if let Some(st) = &self.stock {
                        if st.deal_after_play_to == Some(self.pile_group[to as usize])
                            && self.pile_group[from as usize] == st.target
                        {
                            self.talon_step(s, j);
                        }
                    }
                }
            }
            Action::Pick { from, to, index } => {
                self.push(s, j, Op::Pick { from, to, index });
                self.settle_with(s, j, &[from]);
            }
            Action::Deal => {
                let ok = self.talon_step(s, j);
                debug_assert!(ok);
            }
            Action::Remove { rule, n, piles } => {
                let to = self.removal[rule as usize].to;
                for &from in &piles[..n as usize] {
                    self.push(s, j, Op::Shift { from, to, count: 1 });
                }
                self.settle_with(s, j, &piles[..n as usize]);
            }
            Action::RemoveRange { rule, start, len } => {
                let to = self.removal[rule as usize].to;
                for from in start..start + len {
                    self.push(s, j, Op::Shift { from, to, count: 1 });
                }
                let touched: Vec<u16> = (start..start + len).collect();
                self.settle_with(s, j, &touched);
            }
            Action::Extract { from, to } => {
                self.aux_update(s, j, AuxCtx::Extract);
                let n = s.piles[from as usize].len() as u16;
                self.push(
                    s,
                    j,
                    Op::Swap {
                        pile: from,
                        i: n - 2,
                        j: n - 1,
                    },
                );
                self.push(s, j, Op::Shift { from, to, count: 1 });
                self.settle_with(s, j, &[from]);
            }
            Action::DealSecondary { from, to } => {
                self.deal_from_stock(s, j, from, to, 1);
                self.settle_with(s, j, &[from]);
            }
        }
    }

    /// Play a move on a state. Returns an error if it isn't legal.
    pub fn play(&self, s: &mut State, mv: Move) -> Result<(), IllegalMove> {
        if !self.is_legal(s, mv) {
            return Err(IllegalMove(mv));
        }
        let mut j = Vec::new();
        self.apply(s, mv, &mut j);
        Ok(())
    }

    /// Has the game been won?
    pub fn is_won(&self, s: &State) -> bool {
        if let Some(b) = self.hooks.as_ref().and_then(|h| h.is_won(self, s)) {
            return b;
        }
        match &self.win {
            Win::AllOnFoundations => self.cards_home(s) == self.cards_to_home(),
            Win::Empty(gs) => gs.iter().all(|&g| {
                self.groups[g as usize]
                    .piles()
                    .all(|p| s.piles[p as usize].is_empty())
            }),
            Win::PilesEmpty(gi, piles, gs) => {
                let start = self.groups[*gi as usize].start;
                piles
                    .iter()
                    .all(|&i| s.piles[(start + i) as usize].is_empty())
                    && gs.iter().all(|&g| {
                        self.groups[g as usize]
                            .piles()
                            .all(|p| s.piles[p as usize].is_empty())
                    })
            }
            Win::RingRuns(gi, runs, len) => {
                let g = &self.groups[*gi as usize];
                let (n, len, runs) = (g.count as i32, *len as usize, *runs as usize);
                let rows: Vec<(i32, Card)> = g
                    .piles()
                    .enumerate()
                    .filter_map(|(i, p)| s.piles[p as usize].last().map(|&c| (i as i32, c)))
                    .collect();
                if rows.len() != runs * len {
                    return false;
                }
                let Some(first) = rows.iter().position(|(_, c)| c.rank() == 1) else {
                    return false;
                };
                (0..runs).all(|k| {
                    let at = |x: usize| rows[(first + k * len + x) % rows.len()];
                    let (a, z) = (at(0), at(len - 1));
                    (z.0 - a.0).rem_euclid(n) == len as i32 - 1
                        && (0..len).all(|x| {
                            let (_, c) = at(x);
                            c.suit() == a.1.suit() && c.rank() as usize == x + 1
                        })
                })
            }
            Win::AtMostPiles(gi, n) => {
                self.groups[*gi as usize]
                    .piles()
                    .filter(|&p| !s.piles[p as usize].is_empty())
                    .count()
                    <= *n as usize
                    && self
                        .stock
                        .as_ref()
                        .is_none_or(|st| s.piles[st.pile as usize].is_empty())
            }
            Win::Rows(gi, len, first) => {
                let g = &self.groups[*gi as usize];
                let cols = g.columns.unwrap();
                let _ = first;
                (0..g.count / cols).all(|row| self.row_prefix(s, *gi, row) >= *len as usize)
            }
            Win::Score(n) => self.score(s).is_some_and(|v| v >= *n),
            Win::RoundScore(n) => {
                self.rounds
                    .as_ref()
                    .is_some_and(|r| !s.piles[r.starter as usize].is_empty())
                    && i32::from(s.aux[0]) >= *n as i32
            }
            Win::EachRowScore(n) => self
                .score
                .as_ref()
                .is_some_and(|sc| sc.every_row_scores(s, *n)),
            Win::PackOrder(gi) => {
                let n = self.nranks as usize;
                let (suits, ranks) = (&self.rules.pack.suits, &self.rules.pack.ranks);
                self.groups[*gi as usize].piles().enumerate().all(|(i, p)| {
                    matches!(s.piles[p as usize].as_slice(),
                        [c] if !c.is_joker()
                            && c.suit() == suits[i / n]
                            && c.rank() == ranks[i % n])
                })
            }
            Win::ColorSplit(gi, red) => {
                let g = &self.groups[*gi as usize];
                g.piles().enumerate().all(|(i, p)| {
                    let want = if (i as u16) < *red {
                        crate::card::Color::Red
                    } else {
                        crate::card::Color::Black
                    };
                    s.piles[p as usize]
                        .iter()
                        .all(|c| c.is_joker() || c.color() == want)
                })
            }
            Win::AllFull(gi) => self.groups[*gi as usize].piles().all(|p| {
                let pile = &s.piles[p as usize];
                pile.len() == self.rule(p).max_cards as usize
                    && pile.first().is_some_and(|&c| self.empty_accepts(p, c, s))
            }),
            Win::Count(g, n) => {
                self.groups[*g as usize]
                    .piles()
                    .map(|p| s.piles[p as usize].len())
                    .sum::<usize>()
                    >= *n as usize
            }
            Win::TargetCard {
                group,
                discard,
                cards,
                ..
            } => {
                let target = s.aux[0];
                if !(0..52).contains(&target) {
                    return false;
                }
                let have: usize = self.groups[*discard as usize]
                    .piles()
                    .map(|p| s.piles[p as usize].len())
                    .sum();
                let p0 = self.groups[*group as usize].start as usize;
                have >= *cards as usize
                    && s.piles[p0]
                        .first()
                        .is_some_and(|c| !c.is_joker() && i16::from(c.face()) == target)
            }
            Win::CountAndEmpty(g, n, empty) => {
                self.groups[*g as usize]
                    .piles()
                    .map(|p| s.piles[p as usize].len())
                    .sum::<usize>()
                    >= *n as usize
                    && empty.iter().all(|&e| {
                        self.groups[e as usize]
                            .piles()
                            .all(|p| s.piles[p as usize].is_empty())
                    })
            }
            Win::CountAndSpread(g, n, spread) => {
                let f_cards: usize = self.groups[*g as usize]
                    .piles()
                    .map(|p| s.piles[p as usize].len())
                    .sum();
                let s_cards: usize = self.groups[*spread as usize]
                    .piles()
                    .map(|p| s.piles[p as usize].len())
                    .sum();
                let total: usize = s.piles.iter().map(|p| p.len()).sum();
                f_cards >= *n as usize
                    && f_cards + s_cards == total
                    && self.groups[*spread as usize]
                        .piles()
                        .all(|p| s.piles[p as usize].len() <= 1)
            }
            Win::PilesBuilt {
                group,
                length,
                has_build,
                empty,
                non_empty,
                pile,
                bottom,
            } => {
                if !empty.iter().all(|&g| {
                    self.groups[g as usize]
                        .piles()
                        .all(|p| s.piles[p as usize].is_empty())
                }) {
                    return false;
                }
                let check_pile = |cards: &[Card]| -> bool {
                    if let Some(l) = length {
                        if cards.len() != *l as usize {
                            return false;
                        }
                    }
                    if let Some(b) = bottom {
                        if cards.first().is_some_and(|c| c.rank() != *b) {
                            return false;
                        }
                    }
                    if *has_build {
                        let fits = self.row_win_fits.as_ref().unwrap();
                        if cards.iter().any(|c| !c.is_face_up()) {
                            return false;
                        }
                        if !cards
                            .windows(2)
                            .all(|w| fits[w[0].face() as usize] >> w[1].face() & 1 != 0)
                        {
                            return false;
                        }
                    }
                    true
                };
                if let Some(pi) = pile {
                    let p = (self.groups[*group as usize].start + *pi) as usize;
                    let cards = &s.piles[p];
                    if (*non_empty || length.is_some()) && cards.is_empty() {
                        return false;
                    }
                    return check_pile(cards);
                }
                let mut any = false;
                for p in self.groups[*group as usize].piles() {
                    let cards = &s.piles[p as usize];
                    if cards.is_empty() {
                        continue;
                    }
                    any = true;
                    if !check_pile(cards) {
                        return false;
                    }
                }
                !*non_empty || any
            }
            Win::AllIsolated { group, empty } => {
                if !empty.iter().all(|&g| {
                    self.groups[g as usize]
                        .piles()
                        .all(|p| s.piles[p as usize].is_empty())
                }) {
                    return false;
                }
                let g = &self.groups[*group as usize];
                let cols = g.columns.unwrap();
                for p in g.piles() {
                    if s.piles[p as usize].is_empty() {
                        continue;
                    }
                    let i = p - g.start;
                    if (i >= cols && !s.piles[(p - cols) as usize].is_empty())
                        || (i + cols < g.count && !s.piles[(p + cols) as usize].is_empty())
                    {
                        return false;
                    }
                }
                true
            }
        }
    }

    /// Cards on foundations, jokers left out.
    pub(crate) fn cards_home(&self, s: &State) -> usize {
        let piles = self
            .groups
            .iter()
            .filter(|g| g.kind == PileKind::Foundation)
            .flat_map(|g| g.piles());
        if self.jokers == 0 {
            piles.map(|p| s.piles[p as usize].len()).sum()
        } else {
            piles
                .flat_map(|p| &s.piles[p as usize])
                .filter(|c| !c.is_joker())
                .count()
        }
    }

    /// Cards that must reach the foundations to win "all on foundations": every card but the
    /// jokers, which are helpers and may end anywhere.
    pub(crate) fn cards_to_home(&self) -> usize {
        self.total_cards as usize - self.jokers as usize
    }

    /// How many piles from the start of a grid row hold a built sequence (one card each,
    /// starting with the first-column rank).
    pub(crate) fn row_prefix(&self, s: &State, gi: u16, row: u16) -> usize {
        let g = &self.groups[gi as usize];
        let cols = g.columns.unwrap_or(g.count);
        let base = g.start + row * cols;
        let mut n = 0;
        // What the previous card could be (a joker: anything that keeps the row built).
        let mut prev: Option<u64> = None;
        for p in base..base + cols {
            let pile = &s.piles[p as usize];
            let [c] = pile.as_slice() else { break };
            if !c.is_face_up() {
                break;
            }
            let r = self.rule(p);
            let allowed = match prev {
                None => match r.empty {
                    EmptyRule::AfterLeft { first } | EmptyRule::AfterNeighbor { first } => {
                        self.rank_faces[first as usize]
                    }
                    _ => g.row_start.map_or(0, |k| self.rank_faces[k as usize]),
                },
                Some(set) => match &self.row_win_fits {
                    Some(fits) => {
                        let mut out = 0u64;
                        let mut m = set;
                        while m != 0 {
                            let f = m.trailing_zeros() as usize;
                            m &= m - 1;
                            out |= fits[f];
                        }
                        out
                    }
                    None => self.step_set(r, set, false),
                },
            };
            let id = if c.is_joker() {
                if !r.wild || allowed == 0 {
                    break;
                }
                allowed
            } else {
                if allowed >> c.face() & 1 == 0 {
                    break;
                }
                1 << c.face()
            };
            prev = Some(id);
            n += 1;
        }
        n
    }
}
