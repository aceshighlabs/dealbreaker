use crate::card::{Card, FACES};
use crate::game::{Game, State};
use crate::rules::{BuildBy, PileKind, WinRule};

use super::Ctx;

#[derive(Copy, Clone)]
pub(super) struct PileHeur {
    pub(super) kind: PileKind,
    pub(super) builds: bool,
    pub(super) suit_runs: bool,
    pub(super) alt_color_runs: bool,
    pub(super) is_dump: bool,
    pub(super) is_free_cell_tab: bool,
    pub(super) is_supply_tab: bool,
    pub(super) check_valid_base: bool,
    pub(super) is_clear_cell: bool,
    pub(super) is_stacking_cell: bool,
    pub(super) is_empty_gated_reserve: bool,
    pub(super) is_unlimited_rotate_reserve: bool,
    pub(super) is_free_step_found: bool,
}

/// Derive search weights from the compiled game when the rules leave `search` at its default.
pub(super) fn effective_search(g: &Game, ordered_foundations: &[u16]) -> crate::rules::SearchHints {
    if !g.rules().search.is_default() {
        return g.rules().search.clone();
    }
    let mut s = crate::rules::SearchHints::default();
    let has_complete_runs = g.pile_rules.iter().any(|r| r.complete_runs);
    let deals_to_tableau = g
        .stock
        .as_ref()
        .is_some_and(|st| st.target_kind == PileKind::Tableau);
    let spider_like = deals_to_tableau
        && (has_complete_runs
            || matches!(
                g.win,
                crate::game::Win::PilesBuilt {
                    has_build: true,
                    ..
                }
            ));
    if spider_like {
        // Single-pack suit-building complete-run games with restricted empties (e.g. Scorpion)
        // have small branching and high unsolvable rates; give 75% of budget to exact DFS.
        let scorpion_like = g.total_cards <= 60
            && g.groups.iter().any(|gr| {
                gr.kind == PileKind::Tableau
                    && g.pile_rules[gr.start as usize].build.by == BuildBy::Suit
                    && g.pile_rules[gr.start as usize].empty != crate::rules::EmptyRule::Any
            });
        if scorpion_like {
            s.fast_share = 25;
        } else {
            // Spider-like games: spend most of the budget in the fast best-first phase. With four
            // suits, disorder and face-down cards matter more; keep stock weight at least equal to
            // disorder weight so dealing a row isn't avoided indefinitely.
            s.fast_share = 90;
            if g.rules().pack.suits.len() >= 4 {
                s.disorder_weight = 3;
                s.down_weight = 5;
                s.stock_weight = 3;
            }
        }
    } else if g
        .single_found_either
        .as_ref()
        .is_some_and(|sf| sf.blocked_mask != 0)
    {
        // Non-wrapping / blocked-rank ±1 games (e.g. Golf) have high unsolvable rates;
        // keep a compact fast phase for wins and give 75% of budget to exact DFS.
        s.fast_share = 25;
    } else if g.dump_found_deadlock.is_some() {
        // Dump-tableau + ordered `by: any` foundation games (Sir Tommy, Calculation):
        // huge branching factor makes DFS unsolvability proofs rare; spend 90% in fast search.
        s.fast_share = 90;
        s.blocker_weight = 6;
    } else if g.force_lower_of_suit {
        // Aces Up has ~50% unsolvable deals and tiny branching; give 65% of budget to exact DFS.
        s.fast_share = 35;
    } else if !ordered_foundations.is_empty()
        && g.groups.iter().any(|gr| {
            gr.kind == PileKind::Tableau
                && g.pile_rules[gr.start as usize].moves == crate::rules::MoveUnit::Top
                && g.pile_rules[gr.start as usize].build.by != BuildBy::None
        })
    {
        // Single-card builders (Baker's Dozen, Forty Thieves, Little Spider, etc.): burying a
        // card needed sooner by a foundation is the main trap.
        s.blocker_weight = 4;
        if deals_to_tableau {
            // Keep stock weight >= blocker + disorder so dealing a row isn't avoided indefinitely.
            s.stock_weight = 6;
            s.fast_share = 90;
        }
    }
    if g.total_cards > 60 || g.score.as_ref().is_some_and(|sc| sc.is_unbounded()) {
        s.fast_share = s.fast_share.max(98);
    }
    s
}

impl<'g, 'c> Ctx<'g, 'c> {
    /// Lower is closer to a win. Not admissible; it orders the search.
    pub(super) fn heuristic_with_need(&self, s: &State, need: Option<&[u8; FACES]>) -> u32 {
        if let Some(sc) = &self.g.score {
            if let crate::game::Win::EachRowScore(target) = self.g.win {
                return sc.each_row_shortfall(s, target);
            }
            // Keep the most points in reach (or maximize current score when unbounded).
            let v = if sc.is_unbounded() {
                sc.score(s)
            } else {
                sc.bound(self.g, s)
            };
            return 1_000_000 - v.min(1_000_000);
        }
        let g = self.g;
        let wt = &self.search;
        let pw = wt.progress_weight;
        let mut h = self.heuristic_win_progress(s);
        for &gi in &self.clear_cell_groups {
            let gr = &g.groups[gi as usize];
            if gr.clear_same_rank {
                let mut by_rank = [0u32; 14];
                let mut total = 0u32;
                let mut max_same = 0u32;
                for p in gr.piles() {
                    if let Some(&c) = s.piles[p as usize].last() {
                        total += 1;
                        if !c.is_joker() {
                            let r = c.rank() as usize;
                            by_rank[r] += 1;
                            max_same = max_same.max(by_rank[r]);
                        }
                    }
                }
                let off = total.saturating_sub(max_same);
                h += (pw / 2).max(1) * (gr.count as u32).saturating_sub(max_same)
                    + wt.cell_weight * off;
            } else {
                let empty = gr
                    .piles()
                    .filter(|&p| s.piles[p as usize].is_empty())
                    .count() as u32;
                h += (pw / 2).max(1) * empty;
            }
        }
        for &gi in &self.ordered_empty_foundations {
            let empty = g.groups[gi as usize]
                .piles()
                .filter(|&p| s.piles[p as usize].is_empty())
                .count() as u32;
            h += (pw / 2).max(1) * empty;
        }
        let piles_built_group = match &g.win {
            crate::game::Win::PilesBuilt {
                group,
                has_build: true,
                ..
            } => Some(*group),
            _ => None,
        };
        for (p, pile) in s.piles.iter().enumerate() {
            h += self.heuristic_pile_penalty(s, p, pile, piles_built_group, need);
        }
        // Penalize consuming finite redeals so best-first doesn't burn passes early.
        // Ensure the per-redeal cost exceeds the maximum waste-burial reset so skipping
        // the rest of a pass to zero out the waste never looks cheaper than playing on.
        if let Some(st) = &g.stock {
            if st.redeals != u32::MAX && s.redeals_used > 0 {
                let mult = if self.has_tableau { 3 } else { 1 };
                let per_redeal = (pw * mult).max(g.total_cards as u32 + pw);
                h += per_redeal * s.redeals_used;
            }
        } else if let Some(rd) = &g.redeal {
            if rd.times != u32::MAX && s.redeals_used > 0 {
                h += pw * s.redeals_used;
            }
        }
        h
    }

    #[inline]
    fn heuristic_win_progress(&self, s: &State) -> u32 {
        let g = self.g;
        let pw = self.search.progress_weight;
        if matches!(g.rules().win, WinRule::AllOnFoundations) {
            return pw * g.cards_to_home().saturating_sub(g.cards_home(s)) as u32;
        }
        let mut h = 0u32;
        if let crate::game::Win::Empty(gs) = &g.win {
            for &gi in gs {
                for p in g.groups[gi as usize].piles() {
                    h += pw * s.piles[p as usize].len() as u32;
                }
            }
        }
        if let crate::game::Win::PilesEmpty(gi, piles, gs) = &g.win {
            let start = g.groups[*gi as usize].start;
            for &i in piles {
                h += pw * s.piles[(start + i) as usize].len() as u32;
            }
            for &eg in gs {
                for p in g.groups[eg as usize].piles() {
                    h += pw * s.piles[p as usize].len() as u32;
                }
            }
        }
        if let crate::game::Win::RingRuns(gi, _runs, len) = g.win {
            let gr = &g.groups[gi as usize];
            let n = gr.count as usize;
            let base = gr.start as usize;
            for i in 0..n {
                let Some(&a) = s.piles[base + i].last() else {
                    continue;
                };
                if !a.is_face_up() || a.is_joker() || a.rank() as u16 >= len {
                    continue;
                }
                let next_ok = s.piles[base + (i + 1) % n].last().is_some_and(|&b| {
                    b.is_face_up()
                        && !b.is_joker()
                        && b.suit() == a.suit()
                        && b.rank() == a.rank() + 1
                });
                if !next_ok {
                    h += pw;
                }
            }
        }
        if let crate::game::Win::ColorSplit(gi, red) = g.win {
            let gr = &g.groups[gi as usize];
            for (i, p) in gr.piles().enumerate() {
                let want = if (i as u16) < red {
                    crate::card::Color::Red
                } else {
                    crate::card::Color::Black
                };
                let wrong = s.piles[p as usize]
                    .iter()
                    .filter(|c| !c.is_joker() && c.color() != want)
                    .count();
                h += pw * wrong as u32;
            }
        }
        if let crate::game::Win::PackOrder(gi) = g.win {
            let n = g.nranks as usize;
            let (suits, ranks) = (&g.rules().pack.suits, &g.rules().pack.ranks);
            let use_grid = g.groups[gi as usize].columns.is_some() && n > 0;
            for (i, p) in g.groups[gi as usize].piles().enumerate() {
                let ok = matches!(
                    s.piles[p as usize].as_slice(),
                    [c] if !c.is_joker()
                        && c.suit() == suits[i / n]
                        && c.rank() == ranks[i % n]
                );
                if !ok {
                    h += pw;
                    if use_grid {
                        if let [c] = s.piles[p as usize].as_slice() {
                            if !c.is_joker() {
                                let ri = g.rank_idx[c.rank() as usize] as usize;
                                if ri < n && ri != i % n {
                                    h += 1;
                                }
                                if let Some(si) = suits.iter().position(|&su| su == c.suit()) {
                                    if si != i / n {
                                        h += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let crate::game::Win::Rows(gi, len, _) = g.win {
            h += self.heuristic_rows_win(s, gi, len);
        }
        if let crate::game::Win::AtMostPiles(gi, n) = g.win {
            let used = g.groups[gi as usize]
                .piles()
                .filter(|&p| !s.piles[p as usize].is_empty())
                .count();
            h += pw * (used as u32).saturating_sub(n as u32);
            if let Some(st) = &g.stock {
                h += pw * s.piles[st.pile as usize].len() as u32;
            }
        }
        if let crate::game::Win::CountAndEmpty(_, _, gs) = &g.win {
            for &gi in gs {
                for p in g.groups[gi as usize].piles() {
                    h += pw * s.piles[p as usize].len() as u32;
                }
            }
        }
        if let crate::game::Win::Count(gi, n)
        | crate::game::Win::CountAndEmpty(gi, n, _)
        | crate::game::Win::CountAndSpread(gi, n, _) = g.win
        {
            let have: usize = g.groups[gi as usize]
                .piles()
                .map(|p| s.piles[p as usize].len())
                .sum();
            h += pw * (n as u32).saturating_sub(have as u32);
        }
        if let crate::game::Win::CountAndSpread(_, _, spread) = g.win {
            for p in g.groups[spread as usize].piles() {
                h += pw * s.piles[p as usize].len().saturating_sub(1) as u32;
            }
        }
        if let crate::game::Win::TargetCard { discard, cards, .. } = g.win {
            let target = s.aux[0];
            let mut have = 0usize;
            let mut discarded_target = false;
            for p in g.groups[discard as usize].piles() {
                let pile = &s.piles[p as usize];
                have += pile.len();
                if !discarded_target
                    && pile
                        .iter()
                        .any(|c| !c.is_joker() && i16::from(c.face()) == target)
                {
                    discarded_target = true;
                }
            }
            h += pw * (cards as u32).saturating_sub(have as u32);
            if discarded_target {
                h += 10_000;
            }
        }
        if let crate::game::Win::AllFull(gi) = g.win {
            for p in g.groups[gi as usize].piles() {
                let pile = &s.piles[p as usize];
                let want = g.rule(p).max_cards as usize;
                let good = if pile.first().is_some_and(|&c| g.empty_accepts(p, c, s)) {
                    pile.len().min(want)
                } else {
                    0
                };
                h += pw * (want - good) as u32;
            }
        }
        if let crate::game::Win::PilesBuilt {
            group,
            length,
            has_build,
            empty,
            pile,
            bottom,
            ..
        } = &g.win
        {
            h += self
                .heuristic_piles_built_win(s, *group, *length, *has_build, empty, *pile, *bottom);
        }
        if let crate::game::Win::AllIsolated { group, empty } = &g.win {
            for &eg in empty {
                for p in g.groups[eg as usize].piles() {
                    h += pw * s.piles[p as usize].len() as u32;
                }
            }
            let gr = &g.groups[*group as usize];
            let cols = gr.columns.unwrap_or(gr.count);
            for p in gr.piles() {
                let i = p - gr.start;
                if i + cols < gr.count
                    && !s.piles[p as usize].is_empty()
                    && !s.piles[(p + cols) as usize].is_empty()
                {
                    h += pw;
                }
            }
        }
        h
    }

    fn heuristic_rows_win(&self, s: &State, gi: u16, len: u16) -> u32 {
        let g = self.g;
        let wt = &self.search;
        let pw = wt.progress_weight;
        let gr = &g.groups[gi as usize];
        let cols = gr.columns.unwrap_or(gr.count);
        let rows = gr.count / cols;
        let win_fits = g
            .row_win_fits
            .as_ref()
            .unwrap_or(&g.pile_rules[gr.start as usize].fits);
        // For sliding-grid row puzzles, assign suits to distinct rows to minimize
        // total Manhattan distance: this is 0 iff every card is in its winning slot,
        // avoiding local-minimum traps where breaking a finished row looks too costly.
        let mut h = 0u32;
        if let Some(manh) = self.sliding_grid_manhattan(s, gi, rows, cols, len) {
            h += pw * manh;
            for row in 0..rows {
                let pref = g.row_prefix(s, gi, row);
                h += wt.disorder_weight * (len as u32).saturating_sub(pref as u32);
            }
        } else {
            for row in 0..rows {
                let pref = g.row_prefix(s, gi, row);
                h += pw * (len as u32).saturating_sub(pref as u32);
                let base = gr.start as usize + row as usize * cols as usize;
                for col in pref.max(1)..cols as usize {
                    let right = match s.piles[base + col].last() {
                        Some(&c) if c.is_face_up() && !c.is_joker() => c,
                        _ => continue,
                    };
                    let ok = s.piles[base + col - 1].last().is_some_and(|&left| {
                        left.is_face_up()
                            && !left.is_joker()
                            && (win_fits[left.face() as usize] >> right.face()) & 1 != 0
                    });
                    if !ok {
                        h += wt.disorder_weight;
                    }
                }
            }
        }
        h
    }

    fn sliding_grid_manhattan(
        &self,
        s: &State,
        gi: u16,
        rows: u16,
        cols: u16,
        len: u16,
    ) -> Option<u32> {
        let g = self.g;
        let gr = &g.groups[gi as usize];
        if !gr.reach_grid {
            return None;
        }
        let start_rank = gr.row_start?;
        let start_ri = g.rank_idx[start_rank as usize] as usize;
        let n_rows = rows as usize;
        if n_rows == 0 || n_rows > 4 {
            return None;
        }
        let mut col_dist = 0u32;
        let mut suit_row_counts = [[0u16; 4]; 4];
        #[allow(clippy::needless_range_loop)]
        for row in 0..n_rows {
            let base = gr.start as usize + row * cols as usize;
            for col in 0..cols as usize {
                let Some(&c) = s.piles[base + col].last() else {
                    continue;
                };
                if !c.is_face_up() || c.is_joker() {
                    continue;
                }
                let ri = g.rank_idx[c.rank() as usize] as usize;
                if ri >= start_ri && ri - start_ri < len as usize {
                    col_dist += col.abs_diff(ri - start_ri) as u32;
                    suit_row_counts[c.suit() as usize][row] += 1;
                }
            }
        }
        let mut cost = [[0u32; 4]; 4];
        for (su, cost_row) in cost.iter_mut().enumerate() {
            for (target_row, slot) in cost_row.iter_mut().enumerate().take(n_rows) {
                let mut d = 0u32;
                for (r, &cnt) in suit_row_counts[su][..n_rows].iter().enumerate() {
                    d += cnt as u32 * r.abs_diff(target_row) as u32;
                }
                *slot = d;
            }
        }
        fn best_assignment(
            depth: usize,
            n: usize,
            perm: &mut [usize; 4],
            cost: &[[u32; 4]; 4],
            best: &mut u32,
        ) {
            if depth == n {
                let mut total = 0u32;
                for su in 0..n {
                    total += cost[su][perm[su]];
                }
                *best = (*best).min(total);
                return;
            }
            for i in depth..n {
                perm.swap(depth, i);
                best_assignment(depth + 1, n, perm, cost, best);
                perm.swap(depth, i);
            }
        }
        let mut perm = [0usize, 1, 2, 3];
        let mut best_row_dist = u32::MAX;
        best_assignment(0, n_rows, &mut perm, &cost, &mut best_row_dist);
        Some(col_dist + best_row_dist)
    }

    #[allow(clippy::too_many_arguments)]
    fn heuristic_piles_built_win(
        &self,
        s: &State,
        group: u16,
        length: Option<u16>,
        has_build: bool,
        empty: &[u16],
        pile: Option<u16>,
        bottom: Option<u8>,
    ) -> u32 {
        let g = self.g;
        let wt = &self.search;
        let pw = wt.progress_weight;
        let mut h = 0u32;
        for &eg in empty {
            for p in g.groups[eg as usize].piles() {
                h += pw * s.piles[p as usize].len() as u32;
            }
        }
        if let Some(pi) = pile {
            let p = (g.groups[group as usize].start + pi) as usize;
            let want = length.unwrap_or(g.total_cards) as usize;
            h += pw * want.saturating_sub(s.piles[p].len()) as u32;
        } else if has_build {
            let Some(fits) = g.row_win_fits.as_ref() else {
                return h;
            };
            let mut bad = 0u32;
            let mut complete_cards = 0usize;
            let mut open_piles = 0u32;
            for p in g.groups[group as usize].piles() {
                let cards = &s.piles[p as usize];
                if cards.is_empty() {
                    continue;
                }
                let mut pile_bad = 0u32;
                if !cards[0].is_face_up() || !g.empty_accepts(p, cards[0], s) {
                    pile_bad += 1;
                }
                for w in cards.windows(2) {
                    if !(w[0].is_face_up()
                        && w[1].is_face_up()
                        && fits[w[0].face() as usize] >> w[1].face() & 1 != 0)
                    {
                        pile_bad += 1;
                    }
                }
                if length.is_some_and(|want| cards.len() == want as usize) && pile_bad == 0 {
                    complete_cards += cards.len();
                } else {
                    bad += pile_bad;
                    open_piles += 1;
                }
            }
            if length.is_some() {
                h += pw * g.total_cards.saturating_sub(complete_cards as u16) as u32;
            }
            let bad_w = if self.stock_deals_to_building {
                wt.disorder_weight
            } else {
                pw
            };
            h += bad_w * (bad + open_piles);
        } else if let Some(want) = length {
            let want = want as usize;
            let rem_empty: usize = empty
                .iter()
                .flat_map(|&eg| g.groups[eg as usize].piles())
                .map(|p| s.piles[p as usize].len())
                .sum();
            let gr = &g.groups[group as usize];
            if rem_empty > want && bottom.is_none() {
                // While stock/waste still has many cards, keep piles active (len < want) with
                // distinct top ranks + empty columns so incoming cards can land without burying waste.
                let mut open_top_mask = 0u16;
                let mut empty_cols = 0u32;
                let mut early_locked = 0u32;
                for p in gr.piles() {
                    let cards = &s.piles[p as usize];
                    let len = cards.len();
                    if len == 0 {
                        empty_cols += 1;
                    } else if len >= want {
                        early_locked += 1;
                    } else if let Some(&top) = cards.last() {
                        if !top.is_joker() {
                            open_top_mask |= 1u16 << (top.rank() as u32 & 15);
                        }
                    }
                }
                let active_catchers =
                    (open_top_mask.count_ones() + empty_cols).min(gr.count as u32);
                let missing = (gr.count as u32).saturating_sub(active_catchers);
                let w = (pw / 2).max(1);
                h += w * (missing + early_locked);
            } else {
                for p in gr.piles() {
                    let cards = &s.piles[p as usize];
                    let len = cards.len();
                    if len == 0 {
                        continue;
                    }
                    let bad_bottom = bottom.is_some_and(|b| cards[0].rank() != b);
                    if len == want && !bad_bottom {
                        continue;
                    }
                    // Concave distance to nearest goal boundary (0 or `want`): strictly
                    // improves whenever a card moves from a shorter pile to a longer one.
                    // Use half progress weight when `empty` groups still hold cards so
                    // placing a card from stock/waste onto a short pile still improves h.
                    let dist = if len < want {
                        len.min(want - len)
                    } else {
                        len - want
                    };
                    let dw = if empty.is_empty() {
                        pw
                    } else {
                        (pw / 2).max(1)
                    };
                    h += dw * dist as u32;
                    if bad_bottom {
                        h += pw * 2;
                    }
                }
            }
        }
        h
    }

    #[inline]
    fn heuristic_pile_penalty(
        &self,
        s: &State,
        p: usize,
        pile: &[Card],
        piles_built_group: Option<u16>,
        need: Option<&[u8; FACES]>,
    ) -> u32 {
        let g = self.g;
        let wt = &self.search;
        let pw = wt.progress_weight;
        let ph = self.pile_heur[p];
        if ph.kind == PileKind::Stock {
            if self.needs_empty_stock {
                return pw * pile.len() as u32;
            } else if self.stock_deals_to_gated_reserve {
                return (pw / 2).max(1) * pile.len() as u32;
            } else if self.stock_deals_to_building {
                return wt.stock_weight * pile.len() as u32;
            } else if g.dump_found_deadlock.is_some() {
                return 2 * pile.len() as u32;
            }
            return 0;
        }
        if ph.kind == PileKind::Foundation {
            if ph.is_free_step_found {
                if let Some(&top) = pile.last() {
                    if !top.is_joker() {
                        let ri = g.rank_idx[top.rank() as usize] as u32;
                        let n = g.nranks as u32;
                        if ri < n {
                            let skipped = match g.pile_rules[p].build.dir {
                                crate::rules::Dir::DownAny => {
                                    (n - 1 - ri).saturating_sub(pile.len() as u32 - 1)
                                }
                                crate::rules::Dir::UpAny => {
                                    ri.saturating_sub(pile.len() as u32 - 1)
                                }
                                _ => 0,
                            };
                            return (pw / 2).max(1) * skipped;
                        }
                    }
                }
            }
            return 0;
        }
        if pile.is_empty() {
            return if ph.check_valid_base { pw } else { 0 };
        }
        let mut h = 0u32;
        // Face-down cards are unknowns to dig out (some deals interleave face-up and face-down).
        let (down, tail_start) = if pile.iter().any(|c| !c.is_face_up()) {
            let mut cnt = 0usize;
            let mut last_down = 0usize;
            for (i, c) in pile.iter().enumerate() {
                if !c.is_face_up() {
                    cnt += 1;
                    last_down = i;
                }
            }
            (cnt, last_down + 1)
        } else {
            (0, 0)
        };
        h += wt.down_weight * down as u32;
        if ph.kind == PileKind::Cell {
            if ph.is_clear_cell {
                return h;
            }
            h += wt.cell_weight * pile.len() as u32;
            if !ph.is_stacking_cell {
                return h;
            }
        }
        if ph.kind == PileKind::Reserve {
            // Only penalize cards buried in a stacked reserve; single-card reserve slots
            // (e.g. a bouquet) are exposed and act like free cards unless the stock requires
            // the reserve group to be emptied before dealing again, and an unlimited-rotation
            // reserve can bring any card to the top without burying others.
            if ph.is_empty_gated_reserve {
                h += (pw / 2).max(1) * pile.len() as u32;
            } else if !ph.is_unlimited_rotate_reserve {
                h += wt.down_weight * (pile.len() - 1) as u32;
            }
        }
        if ph.kind == PileKind::Waste {
            if self.needs_empty_waste {
                h += pw * pile.len() as u32;
            } else if g.pile_rules[p].moves != crate::rules::MoveUnit::None {
                if let Some(max_r) = self.stock_finite_redeals {
                    if s.redeals_used >= max_r {
                        // On the final pass, cards buried below the top of the waste can only be
                        // reached by playing everything above them; weight heavily enough that
                        // skipping stock cards to grab a foundation card doesn't outscore keeping
                        // the waste clean.
                        let w = if matches!(g.win, crate::game::Win::PilesBuilt { .. }) {
                            (pw / 2).max(1)
                        } else {
                            pw
                        };
                        h += w * (pile.len() - 1) as u32;
                    } else if !self.has_tableau {
                        // In talon-only games with passes remaining, prefer earlier cards in the pass.
                        h += (pile.len() - 1) as u32;
                    }
                }
            }
        }
        // Cards out of sequence in a building pile.
        if ph.is_free_cell_tab {
            // Non-refilling single-card tableau slots act as free cells.
            h += wt.cell_weight * pile.len() as u32;
        } else if ph.is_supply_tab {
            // Cards buried below the top of a non-building supply row must be dug out.
            h += wt.down_weight * (pile.len() - 1) as u32;
        } else if g.single_found_either.is_some()
            && ph.kind == PileKind::Tableau
            && !ph.builds
            && pile.len() > 1
        {
            // Convex burial tie-breaker: prefer uncovering taller piles in Golf / Black Hole.
            let n = pile.len() as u32;
            h += n * (n - 1) / 2;
        }
        if ph.check_valid_base && !g.empty_accepts(p as u16, pile[0], s) {
            h += pw;
        }
        if ph.builds && piles_built_group != Some(g.pile_group[p]) {
            if ph.kind == PileKind::Tableau {
                let pr = &g.pile_rules[p];
                let col_w = if self.suit_complete_runs {
                    wt.down_weight.max(wt.disorder_weight)
                } else if pr.moves == crate::rules::MoveUnit::Top
                    && pr.empty == crate::rules::EmptyRule::Any
                    && !ph.is_dump
                {
                    // Empty columns are critical maneuvering space in single-card open builders
                    // (Flower Garden, Forty Thieves, Beleaguered Castle, King Albert, etc.).
                    wt.blocker_weight.max(wt.disorder_weight) * 2
                } else {
                    wt.disorder_weight
                };
                h += col_w;
            }
            let pr = &g.pile_rules[p];
            for w in pile[tail_start..].windows(2) {
                if pr.fits[w[0].face() as usize] >> w[1].face() & 1 == 0
                    || (ph.suit_runs && w[0].suit() != w[1].suit())
                {
                    h += wt.disorder_weight;
                } else if ph.alt_color_runs && w[0].color() == w[1].color() {
                    h += (wt.disorder_weight / 2).max(1);
                }
            }
        }
        // A card resting on a card that its foundation needs sooner is in the way.
        if let Some(need) = &need {
            let mut soonest = u8::MAX;
            let cards = if self.visible_only {
                &pile[tail_start..]
            } else {
                pile
            };
            if ph.is_dump {
                let mut prev_n = u8::MAX;
                for c in cards {
                    let n = match g.uniform_any_found_dir {
                        Some(true) => g.rank_idx[c.rank() as usize],
                        Some(false) => (g.nranks - 1).saturating_sub(g.rank_idx[c.rank() as usize]),
                        None => need[c.face() as usize],
                    };
                    if n > soonest {
                        h += wt.blocker_weight + (n - soonest) as u32;
                    }
                    if n > prev_n {
                        h += wt.blocker_weight;
                    } else if g.uniform_any_found_dir.is_some() && prev_n != u8::MAX && n < prev_n {
                        // Prefer tighter descending fit (e.g. 6 on 7 beats 6 on K).
                        h += ((prev_n - n) / 2) as u32;
                    }
                    soonest = soonest.min(n);
                    prev_n = n;
                }
            } else {
                for c in cards {
                    let n = need[c.face() as usize];
                    if n > soonest {
                        h += wt.blocker_weight;
                        if self.needs_empty_stock && soonest == 0 {
                            h += pw;
                        }
                    } else {
                        soonest = n;
                    }
                }
            }
        }
        h
    }

    /// For each face, how many plays some foundation needs before it can take that card (255:
    /// none can).
    pub(super) fn need(&self, s: &State) -> [u8; FACES] {
        let g = self.g;
        let n = g.nranks as i16;
        let mut need = [u8::MAX; FACES];
        let mut empty_group_done = 0u64;
        for &f in &self.ordered_foundations {
            let r = g.rule(f);
            let gi = g.pile_group[f as usize] as usize;
            let seq = &g.groups[gi].rank_sequence;
            if !seq.is_empty() {
                let len = s.piles[f as usize].len();
                let suit = match s.piles[f as usize].last() {
                    Some(top) if !top.is_joker() && r.build.by == BuildBy::Suit => Some(top.suit()),
                    _ => r.empty_suit,
                };
                for (d, &rank) in seq[len.min(seq.len())..].iter().enumerate() {
                    if len + d >= r.max_cards as usize || d >= 255 {
                        break;
                    }
                    let d = d as u8;
                    if let Some(su) = suit {
                        let face = Card::new(su, rank).face() as usize;
                        if g.in_pack[face] && r.admits >> face & 1 != 0 {
                            need[face] = need[face].min(d);
                        }
                    } else {
                        for suit_i in 0..4u8 {
                            let su = crate::card::Suit::from_index(suit_i);
                            let face = Card::new(su, rank).face() as usize;
                            if g.in_pack[face] && r.admits >> face & 1 != 0 {
                                need[face] = need[face].min(d);
                            }
                        }
                    }
                }
                continue;
            }
            let b = &r.build;
            let step = if b.dir == crate::rules::Dir::Up {
                b.step as i16
            } else {
                -(b.step as i16)
            };
            let advance = |i: i16| -> Option<i16> {
                let j = i + step;
                if (0..n).contains(&j) {
                    Some(j)
                } else if b.wrap {
                    Some(j.rem_euclid(n))
                } else {
                    None
                }
            };
            let (mut next, suit) = match s.piles[f as usize].last() {
                // What a joker stands for isn't worth working out for a heuristic.
                Some(top) if top.is_joker() => continue,
                Some(top) => (
                    advance(g.rank_idx[top.rank() as usize] as i16),
                    (b.by == BuildBy::Suit).then(|| top.suit()),
                ),
                None => {
                    let gi = g.pile_group[f as usize];
                    if g.groups[gi as usize].symmetric {
                        if empty_group_done & (1u64 << gi) != 0 {
                            continue;
                        }
                        empty_group_done |= 1u64 << gi;
                    }
                    let base = match r.empty {
                        crate::rules::EmptyRule::Rank(k) => Some(k),
                        crate::rules::EmptyRule::DealtBase => s.base_rank,
                        crate::rules::EmptyRule::DealtBaseOffset(o) => {
                            s.base_rank.map(|b| g.rank_from(b, o))
                        }
                        _ => None,
                    };
                    (
                        base.map(|k| g.rank_idx[k as usize] as i16)
                            .filter(|&i| i < n),
                        None,
                    )
                }
            };
            let mut d = 0u8;
            while let Some(i) = next {
                // A full foundation takes nothing more.
                if s.piles[f as usize].len() + d as usize >= r.max_cards as usize {
                    break;
                }
                let rank = g.rules().pack.ranks[i as usize];
                if let Some(su) = suit {
                    let face = Card::new(su, rank).face() as usize;
                    if g.in_pack[face] && r.admits >> face & 1 != 0 {
                        need[face] = need[face].min(d);
                    }
                } else {
                    for suit_i in 0..4u8 {
                        let su = crate::card::Suit::from_index(suit_i);
                        let face = Card::new(su, rank).face() as usize;
                        if g.in_pack[face] && r.admits >> face & 1 != 0 {
                            need[face] = need[face].min(d);
                        }
                    }
                }
                d += 1;
                if d as i16 >= n {
                    break;
                }
                next = advance(i);
            }
        }
        need
    }
}
