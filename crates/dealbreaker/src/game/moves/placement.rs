//! Placement legality (`can_place`, `empty_accepts`, `empty_set`, `can_swap`) driven by
//! compiled [`PlaceCheck`](super::super::ir::PlaceCheck) and
//! [`EmptyCheck`](super::super::ir::EmptyCheck) IR.

use crate::card::{Card, JOKER, REAL_FACES};
use crate::rules::{Build, BuildBy, Dir, EmptyRule, MoveUnit, PileKind, SwapBases};

use super::super::counters::AuxCtx;
use super::super::ir::{eval_cond, EmptyCheck, PlaceCheck};
use super::super::{Group, PileRules, State};
use super::removal::sum_within;
use super::{follows_in_cycle, is_run_unit, Game};

impl Game {
    /// May `card` be placed onto an empty `pile` in state `s`?
    pub(crate) fn empty_accepts(&self, pile: u16, card: Card, s: &State) -> bool {
        let r = self.rule(pile);
        if r.admits >> card.face() & 1 == 0 {
            return false;
        }
        if card.is_joker() {
            return (r.empty == EmptyRule::Any && r.empty_suit.is_none())
                || (r.wild && self.empty_set(pile, s) != 0);
        }
        if let Some(es) = r.empty_suit {
            if card.suit() != es {
                return false;
            }
        }
        let g = self.group_of(pile);
        if !g.empty_checks.is_empty() {
            let mut open = false;
            for check in &g.empty_checks {
                match check {
                    EmptyCheck::UniqueSuits if g.unique_suits => {
                        if g.piles().any(|p| {
                            p != pile
                                && s.piles[p as usize]
                                    .first()
                                    .is_some_and(|c| c.suit() == card.suit())
                        }) {
                            return false;
                        }
                    }
                    EmptyCheck::UniqueRanks if g.unique_ranks => {
                        if g.piles().any(|p| {
                            p != pile
                                && s.piles[p as usize]
                                    .first()
                                    .is_some_and(|c| c.rank() == card.rank())
                        }) {
                            return false;
                        }
                    }
                    EmptyCheck::SameSuitGroup if g.same_suit_group => {
                        if g.piles().any(|p| {
                            p != pile
                                && s.piles[p as usize]
                                    .first()
                                    .is_some_and(|c| c.suit() != card.suit())
                        }) {
                            return false;
                        }
                    }
                    EmptyCheck::SameRankGroup if g.same_rank_group => {
                        if g.piles().any(|p| {
                            p != pile
                                && s.piles[p as usize]
                                    .first()
                                    .is_some_and(|c| c.rank() != card.rank())
                        }) {
                            return false;
                        }
                    }
                    EmptyCheck::CyclicRanks if g.cyclic_ranks => {
                        if !self.cyclic_fits(g, pile, card.rank(), s) {
                            return false;
                        }
                    }
                    EmptyCheck::Cond { cond, .. } => {
                        if s.piles[pile as usize].is_empty()
                            && !cond.depends_on_from()
                            && !eval_cond(cond, s, pile, None, self)
                        {
                            return false;
                        }
                    }
                    EmptyCheck::EmptyOpenWhenFull => {
                        if g.empty_open_when_full
                            .is_some_and(|gi| self.first_pile_full(gi, s))
                        {
                            open = true;
                        }
                    }
                    EmptyCheck::EmptyOpenAfterBases if self.empty_open_after_bases_met(g, r, s) => {
                        open = true;
                    }
                    _ => {}
                }
            }
            if open {
                return true;
            }
        }
        match &r.empty {
            EmptyRule::None => false,
            EmptyRule::Any => true,
            EmptyRule::Rank(k) => card.rank() == *k,
            EmptyRule::Ranks(ranks) => ranks.contains(&card.rank()),
            EmptyRule::ExceptRanks(ranks) => !ranks.contains(&card.rank()),
            EmptyRule::DealtBase => s.base_rank.is_none_or(|b| card.rank() == b),
            EmptyRule::DealtBaseOffset(o) => s
                .base_rank
                .is_some_and(|b| card.rank() == self.rank_from(b, *o)),
            EmptyRule::AfterLeft { .. }
            | EmptyRule::AfterNeighbor { .. }
            | EmptyRule::AfterRing { .. }
            | EmptyRule::AfterPile { .. }
            | EmptyRule::AfterPileBottom { .. }
            | EmptyRule::SameBase => self.empty_set(pile, s) >> card.face() & 1 != 0,
        }
    }

    fn first_pile_full(&self, gi: u16, s: &State) -> bool {
        let first = self.groups[gi as usize].start;
        s.piles[first as usize].len() >= self.rule(first).max_cards as usize
    }

    fn empty_open_after_bases_met(&self, g: &Group, r: &PileRules, s: &State) -> bool {
        let (Some(need), EmptyRule::Rank(k)) = (g.empty_open_after_bases, &r.empty) else {
            return false;
        };
        g.piles()
            .filter(|&p| s.piles[p as usize].first().is_some_and(|c| c.rank() == *k))
            .count()
            >= need as usize
    }

    /// The real faces an empty `pile` would accept.
    pub(crate) fn empty_set(&self, pile: u16, s: &State) -> u64 {
        let r = self.rule(pile);
        let mut real = r.admits & REAL_FACES;
        if let Some(es) = r.empty_suit {
            real &= self.suit_faces[es as usize];
        }
        let g = self.group_of(pile);
        if !g.empty_checks.is_empty() {
            let mut open = false;
            for check in &g.empty_checks {
                match check {
                    EmptyCheck::Cond { cond, .. } => {
                        if s.piles[pile as usize].is_empty()
                            && !cond.depends_on_from()
                            && !eval_cond(cond, s, pile, None, self)
                        {
                            return 0;
                        }
                    }
                    EmptyCheck::CyclicRanks => {
                        for rk in 1..14u8 {
                            if self.rank_faces[rk as usize] != 0
                                && !self.cyclic_fits(g, pile, rk, s)
                            {
                                real &= !self.rank_faces[rk as usize];
                            }
                        }
                    }
                    EmptyCheck::UniqueSuits
                    | EmptyCheck::UniqueRanks
                    | EmptyCheck::SameSuitGroup
                    | EmptyCheck::SameRankGroup => {
                        for p in g.piles() {
                            if p == pile {
                                continue;
                            }
                            if let Some(&c) = s.piles[p as usize].first() {
                                if c.is_joker() {
                                    continue;
                                }
                                if matches!(check, EmptyCheck::UniqueSuits) {
                                    real &= !self.suit_faces[c.suit() as usize];
                                } else if matches!(check, EmptyCheck::UniqueRanks) {
                                    real &= !self.rank_faces[c.rank() as usize];
                                } else if matches!(check, EmptyCheck::SameSuitGroup) {
                                    real &= self.suit_faces[c.suit() as usize];
                                } else if matches!(check, EmptyCheck::SameRankGroup) {
                                    real &= self.rank_faces[c.rank() as usize];
                                }
                            }
                        }
                    }
                    EmptyCheck::EmptyOpenWhenFull => {
                        if g.empty_open_when_full
                            .is_some_and(|gi| self.first_pile_full(gi, s))
                        {
                            open = true;
                        }
                    }
                    EmptyCheck::EmptyOpenAfterBases if self.empty_open_after_bases_met(g, r, s) => {
                        open = true;
                    }
                    _ => {}
                }
            }
            if open {
                return real;
            }
        }
        match &r.empty {
            EmptyRule::None => 0,
            EmptyRule::Any => real,
            EmptyRule::Rank(k) => real & self.rank_faces[*k as usize],
            EmptyRule::Ranks(ranks) => ranks
                .iter()
                .fold(0u64, |m, &k| m | (real & self.rank_faces[k as usize])),
            EmptyRule::ExceptRanks(ranks) => {
                let excluded = ranks
                    .iter()
                    .fold(0u64, |m, &k| m | self.rank_faces[k as usize]);
                real & !excluded
            }
            EmptyRule::DealtBase => s
                .base_rank
                .map_or(real, |b| real & self.rank_faces[b as usize]),
            EmptyRule::DealtBaseOffset(o) => s.base_rank.map_or(0, |b| {
                real & self.rank_faces[self.rank_from(b, *o) as usize]
            }),
            EmptyRule::AfterLeft { first } => {
                let first = *first;
                let cols = g.columns.unwrap_or(g.count);
                if (pile - g.start) % cols == 0 {
                    return real & self.rank_faces[first as usize];
                }
                let left = &s.piles[pile as usize - 1];
                if left.is_empty() {
                    return 0;
                }
                // Only a left pile of nothing but jokers needs to know what it was built from.
                let base = if left.iter().all(|c| c.is_joker()) {
                    self.empty_set(pile - 1, s)
                } else {
                    0
                };
                real & self.accept_set(r, left, base, false)
            }
            EmptyRule::AfterNeighbor { first } => {
                let first = *first;
                let cols = g.columns.unwrap_or(g.count);
                let col = (pile - g.start) % cols;
                if col == 0 && first != 0 {
                    return real & self.rank_faces[first as usize];
                }
                let mut out = 0u64;
                if col > 0 {
                    let left = &s.piles[pile as usize - 1];
                    if !left.is_empty() {
                        let base = if left.iter().all(|c| c.is_joker()) {
                            self.empty_set(pile - 1, s)
                        } else {
                            0
                        };
                        out |= real & self.accept_set(r, left, base, false);
                    }
                }
                if col + 1 < cols {
                    let right = &s.piles[pile as usize + 1];
                    if let Some(&rc) = right.last() {
                        if rc.is_face_up() && !rc.is_joker() {
                            out |= self.faces_fitting_before(r, real, rc);
                        }
                    }
                }
                out
            }
            EmptyRule::AfterRing { left_extra } => {
                let n = g.count;
                let i = pile - g.start;
                let mut out = 0u64;
                let left = &s.piles[(g.start + (i + n - 1) % n) as usize];
                if let Some(&lc) = left.last() {
                    out |= real & self.accept_set(r, left, 0, false);
                    for &(under, over) in left_extra {
                        if lc.rank() == under {
                            out |= real & self.rank_faces[over as usize];
                        }
                    }
                }
                let right = &s.piles[(g.start + (i + 1) % n) as usize];
                if let Some(&rc) = right.last() {
                    if rc.is_face_up() && !rc.is_joker() {
                        out |= self.faces_fitting_before(r, real, rc);
                    }
                }
                out
            }
            EmptyRule::AfterPile { .. } => {
                let Some((ref_gi, offset)) = r.after_pile else {
                    debug_assert!(false, "AfterPile compiled without target");
                    return 0;
                };
                let idx = pile - g.start;
                let ref_pile = self.groups[ref_gi as usize].start + idx;
                match s.piles[ref_pile as usize].last() {
                    Some(&c) if c.is_face_up() && !c.is_joker() => {
                        let want = self.rank_from(c.rank(), offset);
                        real & self.rank_faces[want as usize]
                    }
                    _ => 0,
                }
            }
            EmptyRule::AfterPileBottom { .. } => {
                let Some((ref_gi, ref_idx, offset)) = r.after_pile_bottom else {
                    debug_assert!(false, "AfterPileBottom compiled without target");
                    return 0;
                };
                let ref_pile = self.groups[ref_gi as usize].start + ref_idx;
                match s.piles[ref_pile as usize].first() {
                    Some(&c) if !c.is_joker() => {
                        let want = self.rank_from(c.rank(), offset);
                        real & self.rank_faces[want as usize]
                    }
                    _ => 0,
                }
            }
            EmptyRule::SameBase => {
                let base = g
                    .piles()
                    .find_map(|q| s.piles[q as usize].first().filter(|c| !c.is_joker()))
                    .map(|c| c.rank());
                base.map_or(real, |b| real & self.rank_faces[b as usize])
            }
        }
    }

    #[inline]
    fn faces_fitting_before(&self, r: &PileRules, real: u64, right_card: Card) -> u64 {
        let mut out = 0u64;
        let mut m = real;
        while m != 0 {
            let f = m.trailing_zeros() as usize;
            if r.fits[f] >> right_card.face() & 1 != 0 {
                out |= 1 << f;
            }
            m &= m - 1;
        }
        out
    }

    /// Could a unit (bottom card first) be placed where `allowed` real faces may go, under
    /// rule `r`? `empty_any` says the target is an empty pile taking any card. A built unit
    /// (`run`) must stay built through any jokers at its bottom, whatever they now stand for.
    fn unit_fits(
        &self,
        r: &PileRules,
        allowed: u64,
        empty_any: bool,
        unit: &[Card],
        run: bool,
    ) -> bool {
        let bottom = unit[0];
        if !bottom.is_joker() {
            return allowed >> bottom.face() & 1 != 0;
        }
        if r.admits >> JOKER & 1 == 0 {
            return false;
        }
        if !r.wild {
            // Nothing can be built on a joker that isn't wild.
            return empty_any && (unit.len() == 1 || !run);
        }
        let mut id = allowed;
        if id == 0 && !empty_any {
            return false;
        }
        if empty_any && id == 0 {
            id = r.admits & REAL_FACES;
        }
        if !run || r.wild_permissive {
            return true;
        }
        for &c in &unit[1..] {
            let next = self.step_set(r, id, false);
            if !c.is_joker() {
                return next >> c.face() & 1 != 0;
            }
            if next == 0 {
                return false;
            }
            id = next;
        }
        true
    }

    /// Interlock's drop-down: the whole of pile `from`, the only pile still covering `to`, moves
    /// onto `to`.
    fn dropdown_ok(&self, s: &State, from: u16, to: u16, n: usize) -> bool {
        self.group_of(to).dropdown
            && self.covered_by[to as usize].contains(&from)
            && s.piles[from as usize].len() == n
            && s.piles[to as usize].first().is_some_and(|c| c.is_face_up())
            && self.covered_by[to as usize]
                .iter()
                .all(|&c| c == from || s.piles[c as usize].is_empty())
    }

    /// Largest unit a supermove from `from` to `to` may carry.
    fn supermove_limit(&self, s: &State, from: u16, to: u16) -> usize {
        let fg = self.pile_group[from as usize];
        let mut cells = 0usize;
        let mut empties = 0u32;
        for (p, pile) in s.piles.iter().enumerate() {
            if !pile.is_empty() || p as u16 == to || p as u16 == from {
                continue;
            }
            if self.group_of(p as u16).kind == PileKind::Cell {
                cells += 1;
            } else if self.pile_group[p] == fg && self.pile_rules[p].empty == EmptyRule::Any {
                empties += 1;
            }
        }
        (cells + 1) << empties.min(16)
    }

    /// Is the top `n` cards of `cards` a complete sequence matching `by`, ready for a complete-run foundation?
    fn is_complete_run(&self, cards: &[Card], n: usize, want: usize, build: &Build) -> bool {
        let (by, wrap, step) = (build.by, build.wrap, build.step);
        let same = build.dir == Dir::Same;
        if n != want || cards.len() < n {
            return false;
        }
        let run = &cards[cards.len() - n..];
        let b = Build {
            by,
            dir: Dir::Down,
            wrap,
            step,
            ..Build::default()
        };
        let b_up = Build {
            by,
            dir: Dir::Up,
            wrap,
            step,
            ..Build::default()
        };
        let all = |b: &Build| {
            run.windows(2)
                .all(|w| w[0].is_face_up() && self.fits(b, w[0], w[1]))
        };
        let b_same = Build {
            by,
            dir: Dir::Same,
            ..Build::default()
        };
        run[0].is_face_up()
            && run[n - 1].is_face_up()
            && if same {
                all(&b_same)
            } else {
                all(&b) || all(&b_up)
            }
    }

    /// True if moving from `from` onto `to` swaps the two piles under `GroupRules::swap_bases`.
    pub(crate) fn can_swap(&self, s: &State, from: u16, to: u16) -> bool {
        if from == to {
            return false;
        }
        let fgi = self.pile_group[from as usize];
        if let Some(adj) = self.groups[fgi as usize].swap_on_waste_match {
            return self.waste_match_swap(s, from, to, adj);
        }
        let Some(mode) = self.groups[fgi as usize].swap_bases else {
            return false;
        };
        if fgi != self.pile_group[to as usize]
            && !(mode == SwapBases::Crossing
                && self.groups[self.pile_group[to as usize] as usize].swap_bases == Some(mode))
        {
            return false;
        }
        let src = &s.piles[from as usize];
        let dst = &s.piles[to as usize];
        if src.is_empty() || dst.is_empty() {
            return false;
        }
        let c0 = src[0];
        let c1 = dst[0];
        if !c0.is_face_up() || !c1.is_face_up() {
            return false;
        }
        match mode {
            SwapBases::BothSingle => {
                src.len() == 1
                    && dst.len() == 1
                    && self.empty_accepts(to, c0, s)
                    && self.empty_accepts(from, c1, s)
            }
            SwapBases::Crossing => {
                let (af, at) = (self.rule(from).admits, self.rule(to).admits);
                src.len() == 1
                    && dst.len() == 1
                    && af != at
                    && at >> c0.face() & 1 != 0
                    && af >> c1.face() & 1 != 0
                    && at >> c1.face() & 1 == 0
            }
            SwapBases::EitherPile => {
                self.rule(from).empty != self.rule(to).empty
                    && c0.rank() != c1.rank()
                    && (self.empty_accepts(to, c0, s) || self.empty_accepts(from, c1, s))
            }
        }
    }

    /// `GroupRules::swap_on_waste_match`: may the card on `from` swap with the one on `to`?
    fn waste_match_swap(
        &self,
        s: &State,
        from: u16,
        to: u16,
        adj: crate::rules::Adjacency,
    ) -> bool {
        let g = &self.groups[self.pile_group[from as usize] as usize];
        if self.pile_group[to as usize] != self.pile_group[from as usize] {
            return false;
        }
        let (Some(w), Some(_)) = (self.waste, self.stock.as_ref()) else {
            return false;
        };
        let (src, dst) = (&s.piles[from as usize], &s.piles[to as usize]);
        let (&[c0], &[c1]) = (src.as_slice(), dst.as_slice()) else {
            return false;
        };
        let Some(&top) = s.piles[w as usize].last() else {
            return false;
        };
        if !c0.is_face_up() || !c1.is_face_up() || !top.is_face_up() || top.face() != c0.face() {
            return false;
        }
        let Some(cols) = g.columns.filter(|&c| c > 0) else {
            debug_assert!(false, "swap_on_waste_match requires grid layout");
            return false;
        };
        let cols = cols as i32;
        let pos = |p: u16| {
            let i = (p - g.start) as i32;
            (i / cols, i % cols)
        };
        let ((r0, k0), (r1, k1)) = (pos(from), pos(to));
        let (dr, dc) = ((r0 - r1).abs(), (k0 - k1).abs());
        match adj {
            crate::rules::Adjacency::Eight => dr.max(dc) == 1,
            crate::rules::Adjacency::Four => dr + dc == 1,
            crate::rules::Adjacency::SameLine => dr == 0 || dc == 0,
        }
    }

    /// Four by Four: may `card` go on `pile` (whose top is `top`) when each rank comes `n` times?
    pub(crate) fn repeat_ok(&self, pile: &[Card], top: Card, card: Card, n: u16) -> bool {
        let run = pile
            .iter()
            .rev()
            .take_while(|c| c.rank() == top.rank())
            .count();
        if run < n as usize {
            card.rank() == top.rank()
        } else {
            card.rank() == self.rank_from(top.rank(), 1)
        }
    }

    /// Does `tg`'s `from_pile_map` let `card` move from pile `from` to pile `to`?
    pub(crate) fn pile_map_allows(
        &self,
        s: &State,
        tg: &Group,
        from: u16,
        to: u16,
        card: Card,
    ) -> bool {
        let Some(m) = &tg.from_pile_map else {
            return true;
        };
        if self.pile_group[from as usize] != m.group {
            return true;
        }
        if !card.is_joker() && m.except_ranks.contains(&card.rank()) {
            return true;
        }
        if m.only_when_stock_non_empty
            && self
                .stock_pile
                .is_none_or(|sp| s.piles[sp as usize].is_empty())
        {
            return true;
        }
        if m.only_non_empty_dest && s.piles[to as usize].is_empty() {
            return true;
        }
        let want =
            m.to.get((from - self.groups[m.group as usize].start) as usize)
                .copied()
                .unwrap_or(-1);
        want < 0 || want as u16 == to - tg.start
    }

    /// First pile in `tg.push_off_to` (trying groups in order) that accepts `to`'s top card.
    pub(crate) fn find_push_off_target(&self, s: &State, to: u16) -> Option<u16> {
        let tg = self.group_of(to);
        if tg.push_off_to.is_empty() {
            return None;
        }
        if !s.piles[to as usize].last().is_some_and(|c| c.is_face_up()) {
            return None;
        }
        for &dest_gi in &tg.push_off_to {
            for dest in self.groups[dest_gi as usize].piles() {
                if dest != to
                    && self.can_place_impl(s, to, dest, 1, None, tg.push_off_bypasses_accept)
                {
                    return Some(dest);
                }
            }
        }
        None
    }

    /// Does `tg`'s `from_pile_sets` let pile `from` send cards to pile `to`?
    pub(crate) fn pile_sets_allows(&self, tg: &Group, from: u16, to: u16) -> bool {
        match &tg.from_pile_sets {
            Some((fg, to_sets)) if self.pile_group[from as usize] == *fg => {
                let src_idx = (from - self.groups[*fg as usize].start) as usize;
                let dst_idx = to - tg.start;
                to_sets
                    .get(src_idx)
                    .is_some_and(|dsts| dsts.contains(&dst_idx))
            }
            _ => true,
        }
    }

    /// Would the bottom cards of `g`'s other piles and a card of `rank` still form one run of
    /// consecutive, different ranks (wrapping round the pack)?
    fn cyclic_fits(&self, g: &Group, pile: u16, rank: u8, s: &State) -> bool {
        let n = self.nranks as i16;
        let mut idx: Vec<i16> = g
            .piles()
            .filter(|&p| p != pile)
            .filter_map(|p| s.piles[p as usize].first())
            .filter(|c| !c.is_joker())
            .map(|c| self.rank_idx[c.rank() as usize] as i16)
            .collect();
        idx.push(self.rank_idx[rank as usize] as i16);
        idx.sort_unstable();
        let k = idx.len() as i16;
        if idx.windows(2).any(|w| w[0] == w[1]) {
            return false;
        }
        if k <= 1 {
            return true;
        }
        let mut max_gap = idx[0] + n - idx[k as usize - 1];
        for w in idx.windows(2) {
            max_gap = max_gap.max(w[1] - w[0]);
        }
        max_gap == n - k + 1
    }

    /// Check `GroupRules::even_segments` for placing `card` onto empty grid cell `to`.
    fn even_segments_ok(&self, s: &State, tg: &Group, to: u16, card: Card, sep: u8) -> bool {
        if card.is_joker() {
            return false;
        }
        let Some(cols_u16) = tg.columns.filter(|&c| c > 0) else {
            debug_assert!(false, "even_segments validated grid layout");
            return false;
        };
        let cols = cols_u16 as usize;
        let rows = tg.count as usize / cols;
        let base = tg.start as usize;
        let idx = (to - tg.start) as usize;
        let (r, c) = (idx / cols, idx % cols);

        // Must touch at least one of the 8 surrounding cells.
        let mut has_neighbor = false;
        'nbr: for dr in -1isize..=1 {
            let nr = r as isize + dr;
            if nr < 0 || nr >= rows as isize {
                continue;
            }
            for dc in -1isize..=1 {
                if dr == 0 && dc == 0 {
                    continue;
                }
                let nc = c as isize + dc;
                if nc < 0 || nc >= cols as isize {
                    continue;
                }
                if !s.piles[base + nr as usize * cols + nc as usize].is_empty() {
                    has_neighbor = true;
                    break 'nbr;
                }
            }
        }
        if !has_neighbor {
            return false;
        }

        let check_line = |len: usize, at: usize, pile_at: &dyn Fn(usize) -> usize| -> bool {
            let mut sum: u16 = 0;
            let mut has_empty = false;
            let mut last_sep = false;
            for i in 0..len {
                let rank = if i == at {
                    Some(card.rank())
                } else {
                    s.piles[pile_at(i)].first().map(|x| x.rank())
                };
                match rank {
                    None => {
                        has_empty = true;
                        last_sep = false;
                    }
                    Some(rk) if rk < sep => {
                        sum += u16::from(rk);
                        last_sep = false;
                    }
                    Some(_) => {
                        if last_sep || (sum % 2 != 0 && !has_empty) {
                            return false;
                        }
                        sum = 0;
                        has_empty = false;
                        last_sep = true;
                    }
                }
            }
            !(sum % 2 != 0 && !has_empty)
        };

        check_line(cols, c, &|j| base + r * cols + j)
            && check_line(rows, r, &|i| base + i * cols + c)
    }

    /// Could `n` cards from the top of `from` go to `to`? Doesn't check the unit is movable.
    #[inline]
    pub(crate) fn can_place(&self, s: &State, from: u16, to: u16, n: usize) -> bool {
        self.can_place_impl(s, from, to, n, None, false)
    }

    #[inline]
    pub(super) fn can_place_with_limit(
        &self,
        s: &State,
        from: u16,
        to: u16,
        n: usize,
        supermove_cap: Option<usize>,
    ) -> bool {
        self.can_place_impl(s, from, to, n, supermove_cap, false)
    }

    /// `bypass_accept` (push-off destinations only) skips the destination's source-group
    /// membership masks and `max_accept` limits.
    pub(super) fn can_place_impl(
        &self,
        s: &State,
        from: u16,
        to: u16,
        n: usize,
        supermove_cap: Option<usize>,
        bypass_accept: bool,
    ) -> bool {
        if from == to {
            return false;
        }
        let src = &s.piles[from as usize];
        if n == 0 || n > src.len() {
            return false;
        }
        if let Some(h) = &self.hooks {
            if self.available(s, to) && self.group_of(to).kind != PileKind::Stock {
                if let Some(b) = h.accepts(self, s, from, to, n) {
                    return b;
                }
            }
        }
        let tg = self.group_of(to);
        let tr = self.rule(to);
        let fgi = self.pile_group[from as usize];
        if !self.aux_allows(s, AuxCtx::Transfer { from, to, n }) {
            return false;
        }
        if let Some(cb) = &self.choose_base {
            if s.base_rank.is_none()
                && ((fgi != cb.from_group && Some(fgi) != cb.also_from_group)
                    || tg.kind != PileKind::Foundation
                    || n != 1)
                && (!cb.free_moves || tg.kind == PileKind::Foundation)
            {
                return false;
            }
        }
        let dst = &s.piles[to as usize];
        if matches!(tg.kind, PileKind::Stock)
            && tr.empty == EmptyRule::None
            && tr.build.by == BuildBy::None
        {
            return false;
        }

        // Fast path: standard piles with no rare compiled PlaceChecks.
        if tg.place_checks.is_empty() {
            return self.can_place_fast_path(
                s,
                tg,
                tr,
                from,
                to,
                fgi,
                src,
                dst,
                n,
                supermove_cap,
                bypass_accept,
            );
        }

        // General IR-driven path when `tg.place_checks` is non-empty.
        if let Some(sl) = &tg.sum_limit {
            if !sum_within(sl, dst, &src[src.len() - n..], tr.max_cards) {
                return false;
            }
        }
        if (tg.swap_bases.is_some() || tg.swap_on_waste_match.is_some())
            && self.can_swap(s, from, to)
        {
            return n == 1 && self.available(s, to);
        }

        let card = src[src.len() - n];
        let Some((unrestricted, final_same_index)) =
            self.eval_place_checks(s, tg, tr, from, to, fgi, src, dst, n, card)
        else {
            return false;
        };

        if dst.is_empty() && !tg.empty_checks.is_empty() {
            for check in &tg.empty_checks {
                if let EmptyCheck::Cond { cond, .. } = check {
                    if !eval_cond(cond, s, to, Some(from), self) {
                        return false;
                    }
                }
            }
        }
        if !final_same_index {
            let mask = if dst.is_empty() {
                tg.empty_accepts_from
            } else {
                tg.accepts_from
            };
            if !bypass_accept && (mask | tg.unrestricted_from) & (1u64 << fgi) == 0 {
                return false;
            }
        }
        if !self.rounds_allow_place(s, fgi, to) {
            return false;
        }
        let eff_len = if tg.replace_on_drop.is_some() {
            0
        } else if !dst.is_empty() && !tg.push_off_to.is_empty() {
            dst.len().saturating_sub(1)
        } else {
            dst.len()
        };
        if n < tr.min_accept as usize
            || (!bypass_accept
                && (n > tr.max_accept as usize
                    || (dst.is_empty() && n > tr.empty_max_accept as usize)
                    || (!dst.is_empty() && n > tr.non_empty_max_accept as usize)))
            || (!dst.is_empty() && !tg.push_off_to.is_empty() && n != 1)
            || eff_len + n > tr.max_cards as usize
        {
            return false;
        }
        if !self.available(s, to) && !self.dropdown_ok(s, from, to, n) {
            return false;
        }
        if tr.complete_runs {
            let want = tg.run_len.map_or(self.nranks as usize, |l| l as usize);
            return (dst.is_empty() || tg.run_len.is_some())
                && self.is_complete_run(src, n, want, &tr.build);
        }

        if !self.can_place_general_fit(s, tg, tr, from, to, src, dst, card, n, unrestricted) {
            return false;
        }
        if !self.check_place_post_checks(s, tg, tr, src, dst, to, n, card, unrestricted) {
            return false;
        }
        if dst.is_empty()
            && !tg.empty_checks.is_empty()
            && !self.check_empty_place_extras(s, tg, to, card)
        {
            return false;
        }
        self.supermove_ok(s, from, to, fgi, n, supermove_cap)
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn can_place_fast_path(
        &self,
        s: &State,
        tg: &Group,
        tr: &PileRules,
        from: u16,
        to: u16,
        fgi: u16,
        src: &[Card],
        dst: &[Card],
        n: usize,
        supermove_cap: Option<usize>,
        bypass_accept: bool,
    ) -> bool {
        let mask = if dst.is_empty() {
            tg.empty_accepts_from
        } else {
            tg.accepts_from
        };
        if !bypass_accept && mask & (1u64 << fgi) == 0 {
            return false;
        }
        if !self.rounds_allow_place(s, fgi, to) {
            return false;
        }
        if n < tr.min_accept as usize
            || (!bypass_accept
                && (n > tr.max_accept as usize
                    || (dst.is_empty() && n > tr.empty_max_accept as usize)
                    || (!dst.is_empty() && n > tr.non_empty_max_accept as usize)))
            || dst.len() + n > tr.max_cards as usize
        {
            return false;
        }
        if !self.available(s, to) && !self.dropdown_ok(s, from, to, n) {
            return false;
        }
        if dst.is_empty() && !tg.empty_checks.is_empty() {
            for check in &tg.empty_checks {
                if let EmptyCheck::Cond { cond, .. } = check {
                    if !eval_cond(cond, s, to, Some(from), self) {
                        return false;
                    }
                }
            }
        }
        let card = src[src.len() - n];
        if tr.complete_runs {
            let want = tg.run_len.map_or(self.nranks as usize, |l| l as usize);
            return (dst.is_empty() || tg.run_len.is_some())
                && self.is_complete_run(src, n, want, &tr.build);
        }
        if !self.standard_card_fit(s, tr, from, to, src, dst, card, n) {
            return false;
        }
        if dst.is_empty()
            && !tg.empty_checks.is_empty()
            && !self.check_empty_place_extras(s, tg, to, card)
        {
            return false;
        }
        self.supermove_ok(s, from, to, fgi, n, supermove_cap)
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn eval_place_checks(
        &self,
        s: &State,
        tg: &Group,
        tr: &PileRules,
        from: u16,
        to: u16,
        fgi: u16,
        src: &[Card],
        dst: &[Card],
        n: usize,
        card: Card,
    ) -> Option<(bool, bool)> {
        let mut unrestricted = false;
        let mut final_same_index = false;
        for check in &tg.place_checks {
            match check {
                PlaceCheck::Cond { cond, .. } => {
                    if !eval_cond(cond, s, to, Some(from), self) {
                        return None;
                    }
                }
                PlaceCheck::UnrestrictedFrom => {
                    unrestricted = tg.unrestricted_from & (1u64 << fgi) != 0;
                }
                PlaceCheck::FinalFromSameIndex => {
                    if let Some(ref_gi) = tg.final_from_same_index {
                        if dst.len() + n == tr.max_cards as usize {
                            final_same_index = true;
                            let expected_from =
                                self.groups[ref_gi as usize].start + (to - tg.start);
                            if from != expected_from {
                                return None;
                            }
                        }
                    }
                }
                PlaceCheck::Reach => {
                    if !self.check_reach(tg, fgi, from, to) {
                        return None;
                    }
                }
                PlaceCheck::FirstRoundBans => {
                    if s.redeals_used == 0
                        && tg.first_round_bans.iter().any(|&(t, fg2, f)| {
                            to - tg.start == t
                                && fgi == fg2
                                && from - self.groups[fg2 as usize].start == f
                        })
                    {
                        return None;
                    }
                }
                PlaceCheck::RunMustFitBuild => {
                    if n > 1
                        && src[src.len() - n..].windows(2).any(|w| {
                            !w[0].is_joker()
                                && !w[1].is_joker()
                                && !self.fits(&tr.build, w[0], w[1])
                        })
                    {
                        return None;
                    }
                }
                PlaceCheck::AcceptWholeFromGroup => {
                    if fgi == self.pile_group[to as usize] && n != src.len() {
                        return None;
                    }
                }
                PlaceCheck::GridBottomOpen => {
                    let cols = tg.columns.unwrap_or(tg.count);
                    let i = to - tg.start;
                    if dst.is_empty() || (i >= cols && !s.piles[(to - cols) as usize].is_empty()) {
                        return None;
                    }
                }
                PlaceCheck::OneWaySplit => {
                    if let Some(k) = tg.one_way_split {
                        if fgi == self.pile_group[to as usize]
                            && to - tg.start >= k
                            && from - tg.start < k
                        {
                            return None;
                        }
                    }
                }
                PlaceCheck::Staging => {
                    if let Some(stg) = &tg.staging {
                        if n != 1 || !stg.accepts(dst, src[src.len() - 1]) {
                            return None;
                        }
                    }
                }
                PlaceCheck::RequireValidBase => {
                    if !dst.is_empty() && !self.empty_accepts(to, dst[0], s) {
                        return None;
                    }
                }
                PlaceCheck::NoBuildSingleWhileStock => {
                    if !dst.is_empty()
                        && self
                            .stock_pile
                            .is_some_and(|sp| !s.piles[sp as usize].is_empty())
                        && (dst.len() == 1
                            || (fgi == self.pile_group[to as usize] && src.len() == 1))
                    {
                        return None;
                    }
                }
                PlaceCheck::FromPileMap { .. } => {
                    if !self.pile_map_allows(s, tg, from, to, card) {
                        return None;
                    }
                }
                PlaceCheck::FromPileSets if !self.pile_sets_allows(tg, from, to) => {
                    return None;
                }
                _ => {}
            }
        }
        Some((unrestricted, final_same_index))
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn can_place_general_fit(
        &self,
        s: &State,
        tg: &Group,
        tr: &PileRules,
        from: u16,
        to: u16,
        src: &[Card],
        dst: &[Card],
        card: Card,
        n: usize,
        unrestricted: bool,
    ) -> bool {
        if let Some(ts) = &tg.tiered_set {
            n == 1 && ts.accepts(dst, card)
        } else if unrestricted
            || (tg.accept_on_face_down && dst.last().is_some_and(|c| !c.is_face_up()))
            || (tg.accept_any_on_single
                && dst.len() == 1
                && n == 1
                && dst[0].is_face_up()
                && (tr.admits >> card.face() & 1 != 0))
        {
            true
        } else if tr.joker_anywhere && card.is_joker() {
            tr.admits >> JOKER & 1 != 0
        } else if !tg.push_off_to.is_empty() && !dst.is_empty() {
            n == 1
                && (tr.admits >> card.face() & 1 != 0)
                && self.find_push_off_target(s, to).is_some()
        } else if let Some(rep_n) = tg.repeat_rank {
            match dst.last() {
                None => self.empty_accepts(to, card, s),
                Some(&top) => top.is_face_up() && self.repeat_ok(dst, top, card, rep_n),
            }
        } else if !tg.rank_sequence.is_empty() {
            self.rank_sequence_fit(tg, tr, dst, card)
        } else {
            self.standard_card_fit(s, tr, from, to, src, dst, card, n)
        }
    }

    #[inline]
    fn rounds_allow_place(&self, s: &State, fgi: u16, to: u16) -> bool {
        let Some(r) = &self.rounds else { return true };
        // A card leaves a hand for the crib only while no later hand has been dealt.
        if self.pile_group[to as usize] == r.crib {
            if let Some(i) = r.hands.iter().position(|&h| h == fgi) {
                if r.hands[i + 1..]
                    .iter()
                    .any(|&h| !s.piles[self.groups[h as usize].start as usize].is_empty())
                {
                    return false;
                }
            }
        }
        true
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn standard_card_fit(
        &self,
        s: &State,
        tr: &PileRules,
        from: u16,
        to: u16,
        src: &[Card],
        dst: &[Card],
        card: Card,
        n: usize,
    ) -> bool {
        if self.jokers == 0 {
            match dst.last() {
                None => self.empty_accepts(to, card, s),
                Some(&top) => {
                    top.is_face_up() && tr.fits[top.face() as usize] >> card.face() & 1 != 0
                }
            }
        } else if tr.wild_permissive && !dst.is_empty() {
            let Some(&top) = dst.last() else {
                return false;
            };
            if !top.is_face_up() {
                false
            } else if top.is_joker() {
                tr.admits >> card.face() & 1 != 0
            } else if card.is_joker() {
                tr.admits >> JOKER & 1 != 0
            } else {
                tr.fits[top.face() as usize] >> card.face() & 1 != 0
            }
        } else {
            let base = if dst.iter().all(|c| c.is_joker()) {
                self.empty_set(to, s)
            } else {
                0
            };
            let allowed = self.accept_set(tr, dst, base, false);
            let run = is_run_unit(self.rule(from).moves);
            let empty_any = dst.is_empty() && tr.empty == EmptyRule::Any;
            self.unit_fits(tr, allowed, empty_any, &src[src.len() - n..], run)
        }
    }

    fn rank_sequence_fit(&self, tg: &Group, tr: &PileRules, dst: &[Card], card: Card) -> bool {
        let Some(&want_rank) = tg.rank_sequence.get(dst.len()) else {
            return false;
        };
        let ok_admit = tr.admits >> card.face() & 1 != 0;
        let ok_rank = card.is_joker() || card.rank() == want_rank;
        if !ok_admit || !ok_rank {
            return false;
        }
        let Some(&top) = dst.last() else {
            return card.is_joker() || tr.empty_suit.is_none_or(|es| card.suit() == es);
        };
        if !top.is_face_up() {
            return false;
        }
        if card.is_joker() || top.is_joker() {
            return tr.wild;
        }
        match tr.build.by {
            BuildBy::None => false,
            BuildBy::Any => true,
            BuildBy::Suit => top.suit() == card.suit(),
            BuildBy::Alternate => top.color() != card.color(),
            BuildBy::SameColor => top.color() == card.color(),
            BuildBy::OtherSuit => top.suit() != card.suit(),
            BuildBy::SuitOrRank | BuildBy::SuitOrSameRank => {
                top.suit() == card.suit() || top.rank() == card.rank()
            }
            BuildBy::RankSuitColor | BuildBy::SuitChain => self.fits(&tr.build, top, card),
            BuildBy::SuitCycle => follows_in_cycle(&tr.build.suit_cycle, top.suit(), card.suit()),
        }
    }

    fn check_reach(&self, tg: &Group, fgi: u16, from: u16, to: u16) -> bool {
        let Some(reach) = &tg.reach else { return true };
        if self.pile_group[to as usize] != fgi {
            return false;
        }
        let dist = if tg.reach_both_ways {
            from.abs_diff(to)
        } else if from >= to {
            from - to
        } else {
            return false;
        };
        if !reach.contains(&dist) {
            return false;
        }
        if tg.reach_grid && dist == 1 {
            let cols = tg.columns.unwrap_or(tg.count);
            if cols == 0 || (from - tg.start) / cols != (to - tg.start) / cols {
                return false;
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn check_place_post_checks(
        &self,
        s: &State,
        tg: &Group,
        tr: &PileRules,
        src: &[Card],
        dst: &[Card],
        to: u16,
        n: usize,
        card: Card,
        unrestricted: bool,
    ) -> bool {
        let mut checked_dir = false;
        for check in &tg.place_checks {
            match check {
                PlaceCheck::LockBuildDir | PlaceCheck::LockPileDir if !checked_dir => {
                    checked_dir = true;
                    if !unrestricted && !card.is_joker() {
                        if let Some(&top) = dst.last() {
                            if !self.check_locked_dir(s, tg, tr, dst, top, card) {
                                return false;
                            }
                        }
                    }
                }
                PlaceCheck::MaxSameRank => {
                    if let Some(limit) = tg.max_same_rank {
                        if !card.is_joker() {
                            let r = card.rank();
                            let existing = dst
                                .iter()
                                .rev()
                                .take_while(|c| c.is_face_up() && !c.is_joker() && c.rank() == r)
                                .count();
                            let incoming = src[src.len() - n..]
                                .iter()
                                .take_while(|c| !c.is_joker() && c.rank() == r)
                                .count();
                            if existing + incoming > limit as usize {
                                return false;
                            }
                        }
                    }
                }
                PlaceCheck::RequiresRankOnPrev => {
                    if to > tg.start {
                        let prev = &s.piles[to as usize - 1];
                        if prev.is_empty() {
                            return false;
                        }
                        if !card.is_joker() {
                            let rank_ok = if dst.is_empty() {
                                prev[0].is_joker() || prev[0].rank() == card.rank()
                            } else {
                                prev.iter().any(|c| c.is_joker() || c.rank() == card.rank())
                            };
                            if !rank_ok {
                                return false;
                            }
                        }
                    }
                }
                PlaceCheck::MatchLongestRank => {
                    if !card.is_joker() {
                        let mut max_p = None;
                        let mut max_len = 0usize;
                        for p in tg.piles() {
                            let len = s.piles[p as usize].len();
                            if len > max_len {
                                max_len = len;
                                max_p = Some(p);
                            }
                        }
                        if let Some(mp) = max_p.filter(|_| dst.len() < max_len) {
                            let ref_card = s.piles[mp as usize][dst.len()];
                            if !ref_card.is_joker() && ref_card.rank() != card.rank() {
                                return false;
                            }
                        }
                    }
                }
                PlaceCheck::MatchDepthSuit => {
                    let base_k = dst.len();
                    for (offset, &mc) in src[src.len() - n..].iter().enumerate() {
                        if mc.is_joker() {
                            continue;
                        }
                        let k = base_k + offset;
                        for p in tg.piles() {
                            if p == to {
                                continue;
                            }
                            if let Some(&ref_card) = s.piles[p as usize].get(k) {
                                if !ref_card.is_joker() && ref_card.suit() != mc.suit() {
                                    return false;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        true
    }

    fn check_locked_dir(
        &self,
        s: &State,
        tg: &Group,
        tr: &PileRules,
        dst: &[Card],
        top: Card,
        card: Card,
    ) -> bool {
        let nranks = self.nranks as i16;
        let step = tr.build.step as i16;
        let is_up = |a: Card, b: Card| -> bool {
            let d =
                self.rank_idx[b.rank() as usize] as i16 - self.rank_idx[a.rank() as usize] as i16;
            d == step || (tr.build.wrap && d == step - nranks)
        };
        let locked = if tg.lock_build_dir {
            tg.piles().find_map(|p| {
                let pile = &s.piles[p as usize];
                if pile.len() >= 2 && !pile[0].is_joker() && !pile[1].is_joker() {
                    Some(is_up(pile[0], pile[1]))
                } else {
                    None
                }
            })
        } else if dst.len() >= 2 && !dst[0].is_joker() && !dst[1].is_joker() {
            Some(is_up(dst[0], dst[1]))
        } else {
            None
        };
        if let Some(want_up) = locked {
            if !top.is_joker() && is_up(top, card) != want_up {
                return false;
            }
        }
        true
    }

    fn check_empty_place_extras(&self, s: &State, tg: &Group, to: u16, card: Card) -> bool {
        for check in &tg.empty_checks {
            match check {
                EmptyCheck::EmptyMatchSuitOf => {
                    if let Some(ref_gi) = tg.empty_match_suit_of {
                        let ref_g = &self.groups[ref_gi as usize];
                        let ref_pile = ref_g.start + ((to - tg.start) % ref_g.count);
                        let Some(&ref_bottom) = s.piles[ref_pile as usize].first() else {
                            return false;
                        };
                        if !card.is_joker()
                            && !ref_bottom.is_joker()
                            && card.suit() != ref_bottom.suit()
                        {
                            return false;
                        }
                    }
                }
                EmptyCheck::StagedEmpty => {
                    if let Some((stride, src_gi)) = tg.staged_empty {
                        if !self.staged_empty_ok(s, tg, to, card, stride, src_gi) {
                            return false;
                        }
                    }
                }
                EmptyCheck::EvenSegments => {
                    if let Some(sep) = tg.even_segments {
                        if !self.even_segments_ok(s, tg, to, card, sep) {
                            return false;
                        }
                    }
                }
                _ => {}
            }
        }
        true
    }

    fn staged_empty_ok(
        &self,
        s: &State,
        tg: &Group,
        to: u16,
        card: Card,
        stride: u16,
        src_gi: u16,
    ) -> bool {
        if card.is_joker() {
            return false;
        }
        let idx = to - tg.start;
        if idx > 0 && s.piles[to as usize - 1].is_empty() {
            return false;
        }
        if idx >= stride {
            let prev_suit = s.piles[(to - stride) as usize]
                .first()
                .filter(|c| !c.is_joker())
                .map(|c| c.suit());
            if prev_suit != Some(card.suit()) {
                return false;
            }
        } else {
            for k in 0..stride.min(tg.count) {
                if let Some(&b) = s.piles[(tg.start + k) as usize].first() {
                    if !b.is_joker() && b.suit() == card.suit() {
                        return false;
                    }
                }
            }
        }
        for p in self.groups[src_gi as usize].piles() {
            if let Some(&top) = s.piles[p as usize].last() {
                if top.is_face_up()
                    && !top.is_joker()
                    && top.suit() == card.suit()
                    && top.rank() < card.rank()
                {
                    return false;
                }
            }
        }
        for p in tg.piles() {
            let pile = &s.piles[p as usize];
            if let Some(&top) = pile.last() {
                if top.is_face_up()
                    && pile.len() < self.rule(p).max_cards as usize
                    && self.rule(p).fits[top.face() as usize] >> card.face() & 1 != 0
                {
                    return false;
                }
            }
        }
        true
    }

    #[inline]
    fn supermove_ok(
        &self,
        s: &State,
        from: u16,
        to: u16,
        fgi: u16,
        n: usize,
        supermove_cap: Option<usize>,
    ) -> bool {
        if self.rule(from).moves == MoveUnit::Supermove
            && n > 1
            && !(self.groups[fgi as usize].supermove_complete_run && n == self.nranks as usize)
        {
            let cap = supermove_cap.unwrap_or_else(|| self.supermove_limit(s, from, to));
            return n <= cap;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::card::{Card, JOKER};
    use crate::game::Game;
    use crate::presets;

    #[test]
    fn empty_set_matches_empty_accepts_across_presets() {
        for rules in [
            presets::freecell(),
            presets::klondike1(),
            presets::spider(4),
            presets::canfield(),
            presets::montana(),
            presets::bisley(),
            presets::la_belle_lucie(),
        ] {
            let g = Game::new(rules).unwrap();
            let mut s = g.deal(7);
            // Force at least one pile per group empty to exercise empty_set / empty_accepts.
            for gr in &g.groups {
                let p = gr.start;
                s.piles[p as usize].clear();
                let mask = g.empty_set(p, &s);
                for f in 0..JOKER {
                    let c = Card::from_face(f);
                    let bit = (mask >> f) & 1 != 0;
                    assert_eq!(
                        bit,
                        g.empty_accepts(p, c, &s),
                        "game={} group={} face={f}",
                        g.name(),
                        gr.name
                    );
                }
            }
        }
    }

    #[test]
    fn supermove_limit_scales_with_empty_cells_and_tableaus() {
        let g = Game::new(presets::freecell()).unwrap();
        let mut s = g.deal(1);
        let cell0 = g.pile_index("cell", 0).unwrap();
        let tab0 = g.pile_index("tableau", 0).unwrap();
        let tab1 = g.pile_index("tableau", 1).unwrap();
        let tab2 = g.pile_index("tableau", 2).unwrap();

        // 4 empty cells, 0 empty tableaus -> (4 + 1) << 0 = 5 to non-empty tableau, 4 to empty cell.
        assert_eq!(g.supermove_limit(&s, tab0, tab1), 5);
        assert_eq!(g.supermove_limit(&s, tab0, cell0), 4);

        // Empty tab2: 4 empty cells, 1 empty tableau -> 10 to non-empty tab1, 5 into empty tab2.
        s.piles[tab2 as usize].clear();
        assert_eq!(g.supermove_limit(&s, tab0, tab1), 10);
        assert_eq!(g.supermove_limit(&s, tab0, tab2), 5);

        // Occupy 2 cells: 2 empty cells, 1 empty tableau -> (2 + 1) << 1 = 6 to non-empty tab1.
        let c0 = s.piles[tab0 as usize].pop().unwrap();
        let c1 = s.piles[tab1 as usize].pop().unwrap();
        s.piles[cell0 as usize].push(c0);
        s.piles[(cell0 + 1) as usize].push(c1);
        assert_eq!(g.supermove_limit(&s, tab0, tab1), 6);
    }

    #[test]
    fn can_place_enforces_capacity_and_foundation_build() {
        let g = Game::new(presets::freecell()).unwrap();
        let mut s = g.deal(1);
        let cell0 = g.pile_index("cell", 0).unwrap();
        let found0 = g.pile_index("foundation", 0).unwrap();
        let tab0 = g.pile_index("tableau", 0).unwrap();

        s.piles[tab0 as usize].clear();
        s.piles[tab0 as usize].push("AS".parse().unwrap());
        assert!(g.can_place(&s, tab0, found0, 1));
        assert!(g.can_place(&s, tab0, cell0, 1));

        // Occupied cell refuses a second card.
        s.piles[cell0 as usize].push("KH".parse().unwrap());
        assert!(!g.can_place(&s, tab0, cell0, 1));

        // Non-Ace cannot start an empty foundation.
        s.piles[tab0 as usize].push("2S".parse().unwrap());
        assert!(!g.can_place(&s, tab0, found0, 1));
        // Face-down card is not movable.
        s.piles[tab0 as usize].push("AS".parse::<Card>().unwrap().down());
        assert_eq!(g.movable(&s, tab0), 0);
    }
}
