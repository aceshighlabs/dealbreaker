//! Legal move generation (`gen_actions`, `gen_actions_with_empty`, `gen_actions_unpruned`)
//! and specialized move generators (picks, extracts, secondary deals, waste-match swaps).

use crate::rules::{BuildBy, EmptyRule, MoveUnit, PileKind, SwapBases};

use super::super::counters::AuxCtx;
use super::super::ir::eval_cond;
use super::super::{Action, Game, Move, State};
use super::move_count_allowed;

impl Game {
    /// Swaps of `GroupRules::swap_on_waste_match` groups.
    pub(super) fn gen_waste_swaps(&self, s: &State, only: Option<u16>, out: &mut Vec<Move>) {
        for g in &self.groups {
            let Some(adj) = g.swap_on_waste_match else {
                continue;
            };
            let _ = adj;
            for from in g.piles() {
                if only.is_some_and(|o| o != from) {
                    continue;
                }
                for to in g.piles() {
                    if to != from && self.can_swap(s, from, to) {
                        out.push(Move::new(Action::Transfer { from, to, count: 1 }));
                    }
                }
            }
        }
    }

    /// Generate transfers and removals (no stock actions). With `only`, just the moves that use
    /// that pile's top card.
    #[inline]
    pub(crate) fn gen_actions(&self, s: &State, only: Option<u16>, out: &mut Vec<Move>) {
        if let Some(p) = only {
            if s.piles[p as usize].is_empty() {
                return;
            }
        }
        let first_empty = self.compute_first_empty(s);
        self.gen_actions_with_empty(s, only, &first_empty, out);
    }

    #[inline]
    fn gen_auxiliary_actions(&self, s: &State, only: Option<u16>, out: &mut Vec<Move>) {
        if !self.removal.is_empty() {
            self.gen_removals(s, only, out);
        }
        if self.any_secondary_stock {
            self.gen_secondary_deals(s, only, out);
        }
        if self.extract.is_some() {
            self.gen_extracts(s, only, out);
        }
        self.gen_picks(s, only, out);
        self.gen_waste_swaps(s, only, out);
    }

    #[inline]
    fn count_supermove_empty(&self, s: &State) -> (usize, [u16; 64]) {
        if !self.has_supermove {
            return (0, [0u16; 64]);
        }
        let mut cells = 0usize;
        let mut by_group = [0u16; 64];
        for (p, pile) in s.piles.iter().enumerate() {
            if !pile.is_empty() {
                continue;
            }
            let gi = self.pile_group[p] as usize;
            if self.groups[gi].kind == PileKind::Cell {
                cells += 1;
            } else if self.pile_rules[p].empty == EmptyRule::Any {
                by_group[gi] += 1;
            }
        }
        (cells, by_group)
    }

    /// Pre-filter a single destination pile `to` for the fast active-target scan.
    /// Returns `Some((to, accept_mask, from_mask, filter_mask))` if `to` can accept any move.
    #[inline]
    fn eval_active_target(
        &self,
        s: &State,
        to: u16,
        first_empty: &([u16; 64], [u16; 64]),
    ) -> Option<(u16, u64, u64, u64)> {
        let tgi = self.pile_group[to as usize] as usize;
        let tg = &self.groups[tgi];
        let tr = self.rule(to);
        if tg.kind == PileKind::Stock && tr.empty == EmptyRule::None && tr.build.by == BuildBy::None
        {
            return None;
        }
        let dst = &s.piles[to as usize];
        let dst_empty = dst.is_empty();
        if tg.swap_bases.is_none() {
            if let Some(cond) = &tg.can_accept_cond {
                if !cond.depends_on_from() && !eval_cond(cond, s, to, None, self) {
                    return None;
                }
            }
            if dst_empty {
                if let Some(cond) = &tg.can_empty_accept_cond {
                    if !cond.depends_on_from() && !eval_cond(cond, s, to, None, self) {
                        return None;
                    }
                }
            }
        }
        if dst_empty {
            if self.is_group_symmetric(tgi, s) {
                if first_empty.0[tgi] != to {
                    return None;
                }
            } else {
                let cid = self.pile_sym_class[to as usize];
                if cid != u16::MAX && first_empty.1[cid as usize] != to {
                    return None;
                }
            }
            if !tr.complete_runs
                && tg.unrestricted_from == 0
                && tg.rank_sequence.is_empty()
                && tr.empty == EmptyRule::None
                && !(tr.joker_anywhere && self.jokers > 0)
                && tg.final_from_same_index.is_none()
            {
                return None;
            }
        } else {
            if tg.grid_bottom_open {
                let cols = tg.columns.unwrap_or(tg.count);
                let i = to - tg.start;
                if i >= cols && !s.piles[(to - cols) as usize].is_empty() {
                    return None;
                }
            }
            if tg.replace_on_drop.is_none()
                && tg.swap_bases.is_none()
                && tg.push_off_to.is_empty()
                && dst.len() >= tr.max_cards as usize
            {
                return None;
            }
            if !tr.complete_runs
                && tg.unrestricted_from == 0
                && tg.rank_sequence.is_empty()
                && !(tg.accept_any_on_single && dst.len() == 1)
                && !((tr.wild_permissive || tr.joker_anywhere) && self.jokers > 0)
                && tr.build.by == BuildBy::None
                && tg.swap_bases.is_none()
                && tg.push_off_to.is_empty()
                && tg.final_from_same_index.is_none()
            {
                return None;
            }
        }
        if tg.grid_bottom_open && dst_empty {
            return None;
        }
        if !self.available(s, to) && !tg.dropdown {
            return None;
        }
        let swap_possible = match tg.swap_bases {
            None => false,
            Some(SwapBases::BothSingle) => dst.len() == 1,
            Some(SwapBases::EitherPile) => !dst_empty,
            Some(SwapBases::Crossing) => dst.len() == 1,
        };
        let mut from_mask = if dst_empty {
            tg.empty_accepts_from
        } else {
            tg.accepts_from
        } | tg.unrestricted_from;
        if swap_possible {
            from_mask |= 1u64 << tgi;
            if tg.swap_bases == Some(SwapBases::Crossing) {
                for (gi, og) in self.groups.iter().enumerate() {
                    if og.swap_bases == Some(SwapBases::Crossing) {
                        from_mask |= 1u64 << gi;
                    }
                }
            }
        }
        if let Some(ref_gi) = tg.final_from_same_index {
            from_mask |= 1u64 << ref_gi;
        }
        if tg.reach.is_some() {
            from_mask &= 1u64 << tgi;
        }
        if from_mask == 0 {
            return None;
        }
        let accept_mask = if !dst_empty && !tg.push_off_to.is_empty() {
            self.find_push_off_target(s, to)?;
            tr.admits
        } else if self.jokers > 0
            || tr.complete_runs
            || tg.unrestricted_from != 0
            || !tg.rank_sequence.is_empty()
            || tg.final_from_same_index.is_some()
        {
            u64::MAX
        } else if tg.accept_any_on_single && dst.len() == 1 {
            if dst[0].is_face_up() {
                tr.admits
            } else {
                return None;
            }
        } else if dst_empty {
            let m = self.empty_set(to, s);
            if m == 0 {
                return None;
            }
            m
        } else {
            let &top = dst.last()?;
            if !top.is_face_up() {
                return None;
            }
            let m = tr.fits[top.face() as usize];
            if m == 0 && !swap_possible {
                return None;
            }
            m
        };
        let filter_mask = if swap_possible {
            let swap_mask = match tg.swap_bases {
                Some(SwapBases::BothSingle) => self.empty_set(to, s),
                Some(SwapBases::Crossing) => tr.admits,
                Some(SwapBases::EitherPile) => u64::MAX,
                None => 0,
            };
            accept_mask | swap_mask
        } else {
            accept_mask
        };
        if filter_mask == 0 {
            return None;
        }
        Some((to, accept_mask, from_mask, filter_mask))
    }

    #[inline]
    fn collect_active_targets(
        &self,
        s: &State,
        first_empty: &([u16; 64], [u16; 64]),
        active_stack: &mut [(u16, u64, u64, u64); 64],
        active_heap: &mut Vec<(u16, u64, u64, u64)>,
    ) -> (usize, u64) {
        let npiles = s.piles.len() as u16;
        if npiles as usize > active_stack.len() {
            active_heap.reserve(npiles as usize);
        }
        let mut active_len = 0usize;
        let mut union_accept_mask = 0u64;
        for to in 0..npiles {
            let Some(entry) = self.eval_active_target(s, to, first_empty) else {
                continue;
            };
            union_accept_mask |= entry.3;
            if active_len < active_stack.len() && active_heap.is_empty() {
                active_stack[active_len] = entry;
                active_len += 1;
            } else {
                if active_heap.is_empty() {
                    active_heap.extend_from_slice(&active_stack[..active_len]);
                }
                active_heap.push(entry);
            }
        }
        (active_len, union_accept_mask)
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn emit_transfers_from(
        &self,
        s: &State,
        from: u16,
        no_hooks: bool,
        use_active: bool,
        active_targets: &[(u16, u64, u64, u64)],
        union_accept_mask: u64,
        first_empty: &([u16; 64], [u16; 64]),
        empty_cells: usize,
        empty_any_group: &[u16; 64],
        out: &mut Vec<Move>,
    ) {
        if self.has_covers && !self.available(s, from) {
            return;
        }
        let unit = self.movable(s, from);
        if unit == 0 {
            return;
        }
        let npiles = s.piles.len() as u16;
        let fg = self.pile_group[from as usize];
        let src = &s.piles[from as usize];
        let src_len = src.len();
        let src_mask = if use_active && self.jokers == 0 {
            let mut m = 0u64;
            for &c in &src[src_len - unit..] {
                m |= 1u64 << c.face();
            }
            if (union_accept_mask & m) == 0 {
                return;
            }
            m
        } else {
            u64::MAX
        };
        let from_rule = self.rule(from);
        let from_kind = self.groups[fg as usize].kind;
        let from_moves = from_rule.moves;
        let targets: &[u16] = if no_hooks && !use_active {
            &self.targets_for_group[fg as usize]
        } else {
            &[]
        };
        let target_count = if use_active {
            active_targets.len()
        } else if no_hooks {
            targets.len()
        } else {
            npiles as usize
        };
        #[allow(clippy::needless_range_loop)]
        for ti in 0..target_count {
            let (to, pre_accept_mask) = if use_active {
                let (t, am, fm, flt) = active_targets[ti];
                if (fm & (1u64 << fg)) == 0 || (self.jokers == 0 && (flt & src_mask) == 0) {
                    continue;
                }
                (t, Some(am))
            } else {
                (targets.get(ti).copied().unwrap_or(ti as u16), None)
            };
            if to == from {
                continue;
            }
            let tgi = self.pile_group[to as usize] as usize;
            let tg = &self.groups[tgi];
            if from_kind == PileKind::Foundation && tg.kind == PileKind::Foundation {
                continue;
            }
            let dst = &s.piles[to as usize];
            let dst_empty = dst.is_empty();
            if !use_active && tg.swap_bases.is_none() {
                if let Some(cond) = &tg.can_accept_cond {
                    if !cond.depends_on_from() && !eval_cond(cond, s, to, None, self) {
                        continue;
                    }
                }
                if dst_empty {
                    if let Some(cond) = &tg.can_empty_accept_cond {
                        if !cond.depends_on_from() && !eval_cond(cond, s, to, None, self) {
                            continue;
                        }
                    }
                }
            }
            let tg_sym = self.is_group_symmetric(tgi, s);
            if !use_active && dst_empty {
                if tg_sym {
                    if first_empty.0[tgi] != to {
                        continue;
                    }
                } else {
                    let cid = self.pile_sym_class[to as usize];
                    if cid != u16::MAX && first_empty.1[cid as usize] != to {
                        continue;
                    }
                }
            }
            let tr = self.rule(to);
            let unrestricted = tg.unrestricted_from & (1 << fg) != 0;
            if no_hooks && !use_active {
                if tg.grid_bottom_open {
                    let cols = tg.columns.unwrap_or(tg.count);
                    let i = to - tg.start;
                    if dst_empty || (i >= cols && !s.piles[(to - cols) as usize].is_empty()) {
                        continue;
                    }
                }
                if tg.replace_on_drop.is_none()
                    && tg.swap_bases.is_none()
                    && tg.push_off_to.is_empty()
                    && dst.len() >= tr.max_cards as usize
                {
                    continue;
                }
                if !tr.complete_runs && !unrestricted && tg.rank_sequence.is_empty() {
                    if dst_empty {
                        if tr.empty == EmptyRule::None && !(tr.joker_anywhere && self.jokers > 0) {
                            continue;
                        }
                    } else if !(tg.accept_any_on_single && dst.len() == 1)
                        && !((tr.wild_permissive || tr.joker_anywhere) && self.jokers > 0)
                        && tr.build.by == BuildBy::None
                        && tg.swap_bases.is_none()
                        && tg.push_off_to.is_empty()
                    {
                        continue;
                    }
                }
            }
            let (lo, hi) = if tr.complete_runs {
                let n = tg.run_len.map_or(self.nranks as usize, |l| l as usize);
                if n < tr.min_accept as usize || n > unit {
                    continue;
                }
                (n, n)
            } else if from_moves == MoveUnit::Whole {
                if unit < tr.min_accept as usize {
                    continue;
                }
                (unit, unit)
            } else if !dst_empty && !tg.push_off_to.is_empty() {
                (1, 1)
            } else {
                let max_n = if no_hooks {
                    let room = if tg.replace_on_drop.is_some() || tg.swap_bases.is_some() {
                        tr.max_cards as usize
                    } else {
                        (tr.max_cards as usize).saturating_sub(dst.len())
                    };
                    let cap = if dst_empty {
                        tr.empty_max_accept.min(tr.max_accept) as usize
                    } else {
                        tr.non_empty_max_accept.min(tr.max_accept) as usize
                    };
                    unit.min(cap).min(room)
                } else {
                    unit.min(tr.max_accept as usize)
                };
                let lo = tr.min_accept.max(1) as usize;
                if lo > max_n {
                    continue;
                }
                // On a non-empty pile, at most one depth can fit for most build rules,
                // but either-way building can allow two; check them all.
                (lo, max_n)
            };
            // Fast bitmask pre-filter for non-joker destinations.
            let fit_mask = if let Some(am) = pre_accept_mask {
                (am != u64::MAX).then_some(am)
            } else if no_hooks
                && self.jokers == 0
                && !tr.complete_runs
                && !dst_empty
                && !unrestricted
                && !(tg.accept_any_on_single && dst.len() == 1)
                && tg.rank_sequence.is_empty()
                && tg.swap_bases.is_none()
                && tg.push_off_to.is_empty()
            {
                let Some(&top) = dst.last() else {
                    continue;
                };
                if !top.is_face_up() {
                    continue;
                }
                Some(tr.fits[top.face() as usize])
            } else {
                None
            };
            let supermove_cap = if from_moves == MoveUnit::Supermove && hi > 1 {
                let mut cells = empty_cells;
                let mut empties = empty_any_group[fg as usize] as u32;
                if dst_empty {
                    if tg.kind == PileKind::Cell {
                        cells = cells.saturating_sub(1);
                    } else if tgi == fg as usize && tr.empty == EmptyRule::Any {
                        empties = empties.saturating_sub(1);
                    }
                }
                Some((cells + 1) << empties.min(16))
            } else {
                None
            };
            for n in lo..=hi {
                if !move_count_allowed(from_moves, n, unit, src_len) {
                    continue;
                }
                // Moving a whole pile into an empty pile of the same symmetric group/class is a no-op.
                if dst_empty && n == src_len && tgi == fg as usize {
                    let same_sym = tg_sym
                        || (self.pile_sym_class[from as usize] != u16::MAX
                            && self.pile_sym_class[from as usize]
                                == self.pile_sym_class[to as usize]);
                    if same_sym {
                        continue;
                    }
                }
                let supermove_ok = from_moves != MoveUnit::Supermove
                    || n <= 1
                    || (self.groups[fg as usize].supermove_complete_run
                        && n == self.nranks as usize)
                    || supermove_cap.is_some_and(|cap| n <= cap);
                if let Some(mask) = fit_mask {
                    if mask >> src[src_len - n].face() & 1 == 0 {
                        if n == 1
                            && tgi == fg as usize
                            && from < to
                            && match tg.swap_bases {
                                Some(SwapBases::BothSingle | SwapBases::Crossing) => {
                                    src_len == 1 && dst.len() == 1
                                }
                                Some(SwapBases::EitherPile) => !dst_empty,
                                None => false,
                            }
                            && self.can_swap(s, from, to)
                        {
                            out.push(Move::new(Action::Transfer { from, to, count: 1 }));
                        }
                        continue;
                    }
                    if tg.simple_accept
                        && (use_active
                            || (if dst_empty {
                                tg.empty_accepts_from
                            } else {
                                tg.accepts_from
                            }) & (1u64 << fg)
                                != 0)
                    {
                        if supermove_ok {
                            out.push(Move::new(Action::Transfer {
                                from,
                                to,
                                count: n as u16,
                            }));
                        }
                        continue;
                    }
                } else if tg.simple_accept
                    && !tr.complete_runs
                    && dst_empty
                    && (tg.empty_accepts_from & (1u64 << fg) != 0)
                {
                    if self.empty_accepts(to, src[src_len - n], s) && supermove_ok {
                        out.push(Move::new(Action::Transfer {
                            from,
                            to,
                            count: n as u16,
                        }));
                    }
                    continue;
                }
                // Swapping two piles is symmetric (`from <-> to`); emit each pair once.
                if n == 1
                    && from > to
                    && match tg.swap_bases {
                        Some(SwapBases::BothSingle | SwapBases::Crossing) => {
                            src_len == 1 && dst.len() == 1
                        }
                        Some(SwapBases::EitherPile) => !dst_empty,
                        None => false,
                    }
                    && self.can_swap(s, from, to)
                {
                    continue;
                }
                if self.can_place_with_limit(s, from, to, n, supermove_cap) {
                    out.push(Move::new(Action::Transfer {
                        from,
                        to,
                        count: n as u16,
                    }));
                }
            }
        }
    }

    pub(crate) fn gen_actions_with_empty(
        &self,
        s: &State,
        only: Option<u16>,
        first_empty: &([u16; 64], [u16; 64]),
        out: &mut Vec<Move>,
    ) {
        let npiles = s.piles.len() as u16;
        let (empty_cells, empty_any_group) = self.count_supermove_empty(s);

        let no_hooks = self.hooks.is_none();
        let mut single = [0u16; 1];
        let sources: &[u16] = match only {
            Some(p) => {
                single[0] = p;
                &single
            }
            None if no_hooks => &self.movable_piles,
            None => &[],
        };
        let all_piles_iter = if only.is_none() && !no_hooks {
            0..npiles
        } else {
            0..0
        };

        // When scanning multiple source piles without hooks, pre-filter destination piles once in
        // O(npiles) so full single-card piles, dead gaps, and non-first empty symmetric piles
        // are never visited in the inner loop.
        let use_active = only.is_none() && no_hooks && self.movable_piles.len() >= 4;
        let mut active_stack = [(0u16, 0u64, 0u64, 0u64); 64];
        let mut active_heap: Vec<(u16, u64, u64, u64)> = Vec::new();
        let (active_len, union_accept_mask) = if use_active {
            let res =
                self.collect_active_targets(s, first_empty, &mut active_stack, &mut active_heap);
            if res.0 == 0 && active_heap.is_empty() {
                self.gen_auxiliary_actions(s, only, out);
                return;
            }
            res
        } else {
            (0, 0)
        };
        let active_targets: &[(u16, u64, u64, u64)] = if active_heap.is_empty() {
            &active_stack[..active_len]
        } else {
            &active_heap
        };

        if only.is_some() || no_hooks {
            for &from in sources {
                self.emit_transfers_from(
                    s,
                    from,
                    no_hooks,
                    use_active,
                    active_targets,
                    union_accept_mask,
                    first_empty,
                    empty_cells,
                    &empty_any_group,
                    out,
                );
            }
        } else {
            for from in all_piles_iter {
                self.emit_transfers_from(
                    s,
                    from,
                    no_hooks,
                    use_active,
                    active_targets,
                    union_accept_mask,
                    first_empty,
                    empty_cells,
                    &empty_any_group,
                    out,
                );
            }
        }
        self.gen_auxiliary_actions(s, only, out);
    }

    /// Single cards picked from below the top of `AnySingle` piles.
    pub(super) fn gen_picks(&self, s: &State, only: Option<u16>, out: &mut Vec<Move>) {
        for &from in &self.pick_piles {
            let src = &s.piles[from as usize];
            let len = src.len();
            if len < 2 || only.is_some_and(|o| o != from) || self.movable(s, from) == 0 {
                continue;
            }
            let top = src[len - 1];
            let fg = self.pile_group[from as usize] as usize;
            let mut t = s.clone();
            for i in 0..len - 1 {
                let c = src[i];
                // Identical cards give identical moves; the top card moves by transfer.
                if !c.is_face_up()
                    || c.face() == top.face()
                    || src[..i].iter().any(|d| d.face() == c.face())
                {
                    continue;
                }
                t.piles[from as usize].swap(i, len - 1);
                for &to in &self.targets_for_group[fg] {
                    if to != from && self.can_place(&t, from, to, 1) {
                        out.push(Move::new(Action::Pick {
                            from,
                            to,
                            index: i as u16,
                        }));
                    }
                }
                t.piles[from as usize].swap(i, len - 1);
            }
        }
    }

    /// The second-card draws: each pile of the source group sends it to the first pile that
    /// accepts it (as it would be, once the top card is out of the way).
    fn gen_extracts(&self, s: &State, only: Option<u16>, out: &mut Vec<Move>) {
        let Some((fg, to_groups)) = &self.extract else {
            return;
        };
        if !self.aux_allows(s, AuxCtx::Extract) {
            return;
        }
        for from in self.groups[*fg as usize].piles() {
            if only.is_some_and(|o| o != from) {
                continue;
            }
            let pile = &s.piles[from as usize];
            if pile.len() < 2 || !pile[pile.len() - 2].is_face_up() || !self.available(s, from) {
                continue;
            }
            let mut tmp = s.clone();
            tmp.piles[from as usize].pop();
            let found = to_groups
                .iter()
                .flat_map(|&gi| self.groups[gi as usize].piles())
                .find(|&t| t != from && self.can_place(&tmp, from, t, 1));
            if let Some(to) = found {
                out.push(Move::new(Action::Extract { from, to }));
            }
        }
    }

    fn gen_secondary_deals(&self, s: &State, only: Option<u16>, out: &mut Vec<Move>) {
        for (gi, g) in self.groups.iter().enumerate() {
            if let Some(ss) = &g.secondary_stock {
                if only.is_none_or(|o| o == g.start) && self.can_deal_secondary(s, gi) {
                    out.push(Move::new(Action::DealSecondary {
                        from: g.start,
                        to: self.groups[ss.to as usize].start,
                    }));
                }
            }
        }
    }

    /// Like `gen_actions` but without the symmetry pruning, for checking moves made by people.
    pub(in crate::game) fn gen_actions_unpruned(&self, s: &State, out: &mut Vec<Move>) {
        let n = s.piles.len() as u16;
        for from in 0..n {
            if !self.available(s, from) {
                continue;
            }
            let unit = self.movable(s, from);
            let from_moves = self.rule(from).moves;
            let src_len = s.piles[from as usize].len();
            for to in 0..n {
                for k in 1..=unit {
                    if !move_count_allowed(from_moves, k, unit, src_len) {
                        continue;
                    }
                    if self.can_place(s, from, to, k) {
                        out.push(Move::new(Action::Transfer {
                            from,
                            to,
                            count: k as u16,
                        }));
                    }
                }
            }
        }
        self.gen_auxiliary_actions(s, None, out);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use crate::game::{Action, Game};
    use crate::presets;

    #[test]
    fn active_target_gen_actions_is_subset_of_unpruned() {
        for rules in [
            presets::freecell(),
            presets::klondike1(),
            presets::spider(4),
            presets::pyramid(),
            presets::montana(),
            presets::yukon(),
        ] {
            let g = Game::new(rules).unwrap();
            for seed in 1..=3u64 {
                let s = g.deal(seed);
                let mut pruned = Vec::new();
                let mut unpruned = Vec::new();
                g.gen_actions_into(&s, None, &mut pruned);
                g.gen_actions_unpruned(&s, &mut unpruned);

                let unpruned_set: HashSet<_> = unpruned.iter().copied().collect();
                for mv in &pruned {
                    assert!(
                        unpruned_set.contains(mv),
                        "game={} seed={seed}: pruned move {mv:?} missing from unpruned",
                        g.name()
                    );
                }
                // Every non-transfer action in unpruned must also appear in pruned.
                let pruned_set: HashSet<_> = pruned.iter().copied().collect();
                for mv in &unpruned {
                    if !matches!(mv.action, Action::Transfer { .. }) {
                        assert!(
                            pruned_set.contains(mv),
                            "game={} seed={seed}: non-transfer {mv:?} missing from pruned",
                            g.name()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn gen_actions_only_restricts_transfer_source() {
        let g = Game::new(presets::freecell()).unwrap();
        let s = g.deal(42);
        let tab0 = g.pile_index("tableau", 0).unwrap();
        let mut out = Vec::new();
        g.gen_actions_into(&s, Some(tab0), &mut out);
        assert!(!out.is_empty());
        for mv in &out {
            match mv.action {
                Action::Transfer { from, .. }
                | Action::Pick { from, .. }
                | Action::Extract { from, .. } => assert_eq!(from, tab0),
                _ => {}
            }
        }
    }
}
