//! Lookup-table compilation: build-fit bitmasks, autoplay, symmetry classes, and move-gen tables.

use crate::card::{Card, FACES, JOKER, REAL_FACES};
use crate::rules::*;

use super::super::{EffectFlags, Game, Win};

impl Game {
    pub(super) fn compile_fits(&mut self) {
        for p in 0..self.pile_rules.len() {
            let mut t = [0u64; FACES];
            let pr = &self.pile_rules[p];
            let excluded = self.groups[self.pile_group[p] as usize].exclude_suit;
            for (u, row) in t.iter_mut().enumerate() {
                if u < JOKER as usize && excluded == Some(Card::from_face(u as u8).suit()) {
                    continue;
                }
                for o in 0..FACES {
                    if pr.admits >> o & 1 != 0
                        && self.fits(
                            &pr.build,
                            Card::from_face(u as u8),
                            Card::from_face(o as u8),
                        )
                    {
                        *row |= 1 << o;
                    }
                }
            }
            self.pile_rules[p].fits = t;
        }
        for gi in 0..self.groups.len() {
            let builds = self
                .rules
                .groups
                .get(gi)
                .map_or_else(Vec::new, |g| g.move_runs_by.clone());
            let mut tables = Vec::new();
            for b in &builds {
                let mut t = [0u64; FACES];
                for (u, row) in t.iter_mut().enumerate().take(JOKER as usize) {
                    for o in 0..JOKER as usize {
                        if self.fits(b, Card::from_face(u as u8), Card::from_face(o as u8)) {
                            *row |= 1 << o;
                        }
                    }
                }
                tables.push(t);
            }
            self.groups[gi].move_fits = tables;
        }
        let win_build = match &self.rules.win {
            WinRule::RowsBuilt { build, .. } => Some(build),
            WinRule::PilesBuilt { build: Some(b), .. } => Some(b),
            _ => None,
        };
        if let Some(b) = win_build {
            let mut t = [0u64; FACES];
            for (u, row) in t.iter_mut().enumerate() {
                for o in 0..FACES {
                    if self.fits(b, Card::from_face(u as u8), Card::from_face(o as u8)) {
                        *row |= 1 << o;
                    }
                }
            }
            self.row_win_fits = Some(t);
        }
    }

    pub(super) fn compile_autoplay_and_dependents(&mut self) {
        // Disable autoplay on any foundation pile that can compete for the same faces with
        // another foundation pile having a different build/empty/admits rule (e.g. an Up and a
        // Down foundation of the same suit whose reachable rank sets overlap).
        let foundation_reachable = |p: usize| -> u64 {
            let pr = &self.pile_rules[p];
            if pr.max_accept == 0 || pr.max_cards == 0 {
                return 0;
            }
            let real = pr.admits & REAL_FACES;
            let start_mask = match &pr.empty {
                EmptyRule::None => 0,
                EmptyRule::Any
                | EmptyRule::DealtBase
                | EmptyRule::DealtBaseOffset(_)
                | EmptyRule::SameBase => {
                    return real;
                }
                EmptyRule::Rank(r) => real & self.rank_faces[*r as usize],
                EmptyRule::Ranks(rs) => rs
                    .iter()
                    .fold(0u64, |m, &r| m | (real & self.rank_faces[r as usize])),
                EmptyRule::ExceptRanks(rs) => {
                    let excluded = rs
                        .iter()
                        .fold(0u64, |m, &r| m | self.rank_faces[r as usize]);
                    real & !excluded
                }
                EmptyRule::AfterLeft { .. }
                | EmptyRule::AfterNeighbor { .. }
                | EmptyRule::AfterRing { .. }
                | EmptyRule::AfterPile { .. }
                | EmptyRule::AfterPileBottom { .. } => return real,
            };
            let mut cur = start_mask;
            if let Some(es) = pr.empty_suit {
                cur &= self.suit_faces[es as usize];
            }
            let mut seen = cur;
            let steps = (pr.max_cards as usize)
                .saturating_sub(1)
                .min(self.nranks as usize);
            for _ in 0..steps {
                let mut next = 0u64;
                let mut m = cur;
                while m != 0 {
                    let f = m.trailing_zeros() as usize;
                    next |= pr.fits[f] & REAL_FACES;
                    m &= m - 1;
                }
                cur = next & !seen;
                seen |= next;
                if cur == 0 {
                    break;
                }
            }
            seen
        };
        let found_piles: Vec<usize> = (0..self.num_piles())
            .filter(|&p| self.pile_kind(p as u16) == PileKind::Foundation)
            .collect();
        let found_reach: Vec<u64> = found_piles
            .iter()
            .map(|&p| foundation_reachable(p))
            .collect();
        if self.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY) {
            for r in &mut self.pile_rules {
                r.autoplay = false;
            }
        }
        for (i, &p) in found_piles.iter().enumerate() {
            let gi = self.pile_group[p];
            if self
                .groups
                .iter()
                .any(|gr| gr.face_down_while_same_index_non_empty == Some(gi))
            {
                self.pile_rules[p].autoplay = false;
            }
            let rp = found_reach[i];
            let conflicts = found_piles.iter().enumerate().any(|(j, &q)| {
                i != j
                    && (rp & found_reach[j]) != 0
                    && !self.pile_rules[p].same_foundation_policy(&self.pile_rules[q])
            });
            if conflicts {
                self.pile_rules[p].competing_foundation = true;
                self.pile_rules[p].autoplay = false;
            }
        }

        // Which faces can be built on which, outside foundations: used to decide when playing
        // a card to a foundation can never hurt. Unrestricted dump piles (any card on any card,
        // empty accepts any, no card cap) never create a reason to hold a card off a foundation.
        let mut all_real_in_pack = 0u64;
        for (f, &present) in self.in_pack.iter().enumerate().take(JOKER as usize) {
            if present {
                all_real_in_pack |= 1 << f;
            }
        }
        let is_dump_pile: Vec<bool> = (0..self.num_piles())
            .map(|p| {
                let pr = &self.pile_rules[p];
                let gr = &self.groups[self.pile_group[p] as usize];
                pr.build.by == BuildBy::Any
                    && pr.build.dir == Dir::Any
                    && pr.build.blocked_ranks.is_empty()
                    && pr.build.gap_ranks.is_empty()
                    && pr.build.extra_pairs.is_empty()
                    && pr.build.extra_over.is_empty()
                    && pr.build.not_over.is_empty()
                    && pr.empty == EmptyRule::Any
                    && pr.empty_suit.is_none()
                    && pr.max_cards == u16::MAX
                    && pr.empty_max_accept >= pr.max_accept
                    && pr.non_empty_max_accept >= pr.max_accept
                    && gr.can_accept_cond.is_none()
                    && gr.can_empty_accept_cond.is_none()
                    && !gr.requires_rank_on_prev
                    && gr.staged_empty.is_none()
                    && gr.even_segments.is_none()
                    && !gr.accept_any_on_single
                    && gr.empty_match_suit_of.is_none()
                    && !pr.wild_permissive
                    && pr.min_accept <= 1
                    && gr.from_pile_map.is_none()
                    && gr.from_pile_sets.is_none()
                    && gr.flush_at_len.is_none()
                    && !gr.match_depth_suit
                    && !gr.match_longest_rank
                    && gr.max_same_rank.is_none()
                    && gr.sum_limit.is_none()
                    && (pr.admits & all_real_in_pack) == all_real_in_pack
            })
            .collect();
        self.any_autoplay = self.pile_rules.iter().any(|r| r.autoplay);
        for f in 0..FACES {
            for o in 0..FACES {
                if !self.in_pack[f] || !self.in_pack[o] {
                    continue;
                }
                let dep = (0..self.num_piles()).any(|p| {
                    self.pile_kind(p as u16) != PileKind::Foundation
                        && !is_dump_pile[p]
                        && self.pile_rules[p].fits[f] >> o & 1 != 0
                });
                if dep {
                    self.dependents[f].push(o as u8);
                }
            }
        }
    }

    /// Equivalence-class symmetry for groups that are non-uniform only because of per-pile
    /// overrides (e.g. foundations with both up and down sub-sets, or paired suit piles).
    pub(super) fn compile_sym_classes(&mut self, is_refill_source: &[bool]) {
        let mut next_sym_class = 0u16;
        for gi in 0..self.groups.len() {
            let gr = &self.groups[gi];
            if gr.symmetric
                || gr.symmetric_when_no_stock
                || gr.symmetric_when_no_redeal
                || gr.count <= 1
                || gr.hidden
                || gr.columns.is_some()
                || gr.has_positional_rules()
                || matches!(
                    self.pile_rules[gr.start as usize].empty,
                    EmptyRule::AfterRing { .. }
                )
                || is_refill_source[gi]
                || self
                    .redeal
                    .as_ref()
                    .is_some_and(|rd| rd.group as usize == gi || rd.refill == Some(gi as u16))
                || self.stock.as_ref().is_some_and(|st| {
                    (st.target as usize == gi
                        && st.target_kind != PileKind::Waste
                        && st.target_kind != PileKind::Foundation)
                        || st.final_to == Some(gi as u16)
                        || st.skip_when_same_index_full == Some(gi as u16)
                        || st.drop_to_before_deal == Some(gi as u16)
                        || st.redeal_from_groups.contains(&(gi as u16))
                        || st.bookend == Some(gi as u16)
                        || st.top_up_group_to.is_some_and(|(t, _)| t as usize == gi)
                        || st.redeal_switch_to_auto_refill == Some(gi as u16)
                        || st.sweep_to_discard_round1 == Some(gi as u16)
                        || st.sweep_group_on_waste == Some(gi as u16)
                        || st.fan_rows == Some(gi as u16)
                        || st
                            .bonus_redeals
                            .as_ref()
                            .is_some_and(|br| br.groups.contains(&(gi as u16)))
                })
                || gr.piles().any(|p| !self.covered_by[p as usize].is_empty())
            {
                continue;
            }
            let mut classes: Vec<Vec<u16>> = Vec::new();
            for p in gr.piles() {
                if let Some(cls) = classes.iter_mut().find(|c| {
                    self.pile_rules[c[0] as usize].same_policy(&self.pile_rules[p as usize])
                }) {
                    cls.push(p);
                } else {
                    classes.push(vec![p]);
                }
            }
            if classes.iter().any(|c| c.len() > 1) {
                for cls in &classes {
                    if cls.len() > 1 && (next_sym_class as usize) < 64 {
                        for &p in cls {
                            self.pile_sym_class[p as usize] = next_sym_class;
                        }
                        next_sym_class += 1;
                    }
                }
                self.groups[gi].sym_classes = classes;
            }
        }
        self.num_sym_classes = next_sym_class as usize;
    }

    pub(super) fn compile_move_gen_tables(&mut self) {
        // `RemovalKind::LowerOfSuit` is soundly forced when nothing can build on non-foundation
        // piles, there is only one removal rule, no redeal/jokers/score, and emptying a pile
        // cannot block or alter a stock deal or trigger a refill/compaction.
        self.force_lower_of_suit = !self.effects.contains(EffectFlags::DISABLES_SAFE_AUTOPLAY)
            && self.score.is_none()
            && self.removal.len() == 1
            && matches!(self.removal[0].kind, RemovalKind::LowerOfSuit)
            && self
                .stock
                .as_ref()
                .is_none_or(|st| st.redeal_from_groups.is_empty())
            && self.groups.iter().all(|gr| {
                gr.kind == PileKind::Foundation
                    || (!gr.needs_settle()
                        && gr
                            .piles()
                            .all(|p| self.pile_rules[p as usize].build.by == BuildBy::None))
            });

        // Precompute movable sources and valid target piles per source group for fast move-gen.
        self.has_supermove = self
            .pile_rules
            .iter()
            .any(|r| r.moves == MoveUnit::Supermove);
        self.pick_piles = (0..self.num_piles() as u16)
            .filter(|&p| self.pile_rules[p as usize].moves == MoveUnit::AnySingle)
            .collect();
        self.movable_piles = (0..self.num_piles() as u16)
            .filter(|&p| self.pile_rules[p as usize].moves != MoveUnit::None)
            .collect();
        let ngroups = self.groups.len();
        let npiles = self.num_piles() as u16;
        self.targets_for_group = (0..ngroups)
            .map(|fg| {
                let from_kind = self.groups[fg].kind;
                (0..npiles)
                    .filter(|&to| {
                        let tgi = self.pile_group[to as usize] as usize;
                        let tg = &self.groups[tgi];
                        let tr = &self.pile_rules[to as usize];
                        let allowed_from = tg.accepts_from
                            | tg.empty_accepts_from
                            | tg.unrestricted_from
                            | tg.final_from_same_index.map_or(0, |r| 1u64 << r);
                        if (tg.kind == PileKind::Stock
                            && tr.empty == EmptyRule::None
                            && tr.build.by == BuildBy::None)
                            || allowed_from & (1 << fg) == 0
                        {
                            return false;
                        }
                        if from_kind == PileKind::Foundation && tg.kind == PileKind::Foundation {
                            return false;
                        }
                        if tg.reach.is_some() && tgi != fg {
                            return false;
                        }
                        tr.complete_runs
                            || !tg.rank_sequence.is_empty()
                            || !tg.push_off_to.is_empty()
                            || tg.unrestricted_from & (1 << fg) != 0
                            || tg.accept_any_on_single
                            || ((tr.wild_permissive || tr.joker_anywhere) && self.jokers > 0)
                            || tr.empty != EmptyRule::None
                            || tr.build.by != BuildBy::None
                    })
                    .collect()
            })
            .collect();
        let any_swap = self
            .groups
            .iter()
            .any(|g| g.swap_bases.is_some() || g.swap_on_waste_match.is_some());
        let game_simple_movable = self.choose_base.is_none() && self.hooks.is_none();
        let game_simple_accept = self.hooks.is_none()
            && self.jokers == 0
            && self.aux.is_none()
            && self.choose_base.is_none()
            && self.rounds.is_none()
            && !self.has_covers
            && !any_swap;
        for g in &mut self.groups {
            g.simple_movable = game_simple_movable
                && g.can_leave_cond.is_none()
                && !g.move_face_down_top
                && g.move_from_frontier.is_none()
                && !g.freeze_when_built;
            g.simple_accept = game_simple_accept
                && g.kind != PileKind::Stock
                && g.can_accept_cond.is_none()
                && g.can_empty_accept_cond.is_none()
                && g.sum_limit.is_none()
                && g.unrestricted_from == 0
                && g.final_from_same_index.is_none()
                && g.reach.is_none()
                && g.first_round_bans.is_empty()
                && !g.run_must_fit_build
                && !g.accept_whole_from_group
                && !g.grid_bottom_open
                && g.one_way_split.is_none()
                && g.staging.is_none()
                && !g.require_valid_base
                && !g.no_build_single_while_stock
                && g.replace_on_drop.is_none()
                && g.push_off_to.is_empty()
                && g.from_pile_map.is_none()
                && g.from_pile_sets.is_none()
                && g.tiered_set.is_none()
                && !g.accept_on_face_down
                && !g.accept_any_on_single
                && g.repeat_rank.is_none()
                && g.rank_sequence.is_empty()
                && !g.lock_build_dir
                && !g.lock_pile_dir
                && g.empty_match_suit_of.is_none()
                && g.staged_empty.is_none()
                && g.even_segments.is_none()
                && g.max_same_rank.is_none()
                && !g.requires_rank_on_prev
                && !g.match_longest_rank
                && !g.match_depth_suit;
        }
        self.simple_talon_filter = self.compress_talon
            && self.simple_settle
            && self.hooks.is_none()
            && self.jokers == 0
            && self.removal.is_empty()
            && !self.any_secondary_stock
            && self.extract.is_none()
            && self.pick_piles.is_empty()
            && self.aux.is_none()
            && self.choose_base.is_none()
            && self.rounds.is_none()
            && self.stock.as_ref().is_some_and(|st| {
                st.drop_to_before_deal.is_none()
                    && st.final_to.is_none()
                    && st.final_split_to.is_none()
                    && st.final_also_to.is_none()
                    && st.redeal_from_groups.is_empty()
                    && !st.redeal_waste_onto_group
                    && st.bookend.is_none()
                    && st.sweep_to_discard_round1.is_none()
                    && st.sweep_group_on_waste.is_none()
                    && st.deal_after_play_to.is_none()
                    && st.redeal_bottom_count_from.is_none()
                    && !st.fill_empty_or_reshuffle
                    && st.fan_rows.is_none()
                    && st.divert_ranks.is_empty()
            })
            && self.waste.is_some_and(|w| {
                let wgi = self.pile_group[w as usize] as usize;
                self.groups[wgi].simple_movable
                    && self.targets_for_group[wgi].iter().all(|&to| {
                        let tgi = self.pile_group[to as usize] as usize;
                        self.groups[tgi].simple_accept
                            && !self.pile_rules[to as usize].complete_runs
                    })
            });
        let never_accepts = |p: usize| -> bool {
            let pr = &self.pile_rules[p];
            let gr = &self.groups[self.pile_group[p] as usize];
            pr.build.by == BuildBy::None
                && pr.empty == EmptyRule::None
                && !pr.complete_runs
                && gr.unrestricted_from == 0
                && gr.rank_sequence.is_empty()
                && !gr.accept_any_on_single
                && gr.swap_bases.is_none()
                && gr.push_off_to.is_empty()
                && gr.final_from_same_index.is_none()
        };
        self.free_draw1_talon = self.compress_talon
            && self.score.is_none()
            && self.redeal.is_none()
            && self.stock.as_ref().is_some_and(|st| {
                st.redeals == u32::MAX
                    && st.count == 1
                    && st.count_per_round.is_empty()
                    && st.max_deals.is_none()
                    && st.can_deal_cond.is_none()
                    && !st.skip_empty
                    && !st.first_empty
                    && !st.redeal_gather_only
                    && !st.redeal_shuffle
                    && !st.redeal_deal_all_alternating
                    && !st.redeal_flip_stock
                    && !st.redeal_reverse
                    && never_accepts(st.pile as usize)
            })
            && self.waste.is_some_and(|w| {
                self.pile_rules[w as usize].moves == MoveUnit::Top && never_accepts(w as usize)
            });

        // Exact suit-agnostic check: true only when no rule, pile, group, win, or hook inspects suit/color.
        let win_suit_agnostic = matches!(
            self.win,
            Win::AllOnFoundations
                | Win::Empty(_)
                | Win::AtMostPiles(_, _)
                | Win::AllFull(_)
                | Win::PilesBuilt { .. }
        );
        let removal_suit_agnostic = self.removal.iter().all(|rem| {
            matches!(
                rem.kind,
                crate::rules::RemovalKind::PairsSum { .. }
                    | crate::rules::RemovalKind::SameRank
                    | crate::rules::RemovalKind::RankSet { .. }
                    | crate::rules::RemovalKind::ContiguousSumMultiple { .. }
                    | crate::rules::RemovalKind::SameRankIn { .. }
                    | crate::rules::RemovalKind::RankDistance { .. }
            )
        });
        let mut suit_agnostic_req_nonempty = Vec::new();
        self.suit_agnostic = self.hooks.is_none()
            && self.score.is_none()
            && self.aux.is_none()
            && removal_suit_agnostic
            && self.redeal.is_none()
            && self.row_win_fits.is_none()
            && self.choose_base.is_none()
            && self.latch_group.is_none()
            && self.extract.is_none()
            && win_suit_agnostic
            && self.pile_rules.iter().enumerate().all(|(pi, pr)| {
                let empty_suit_ok = if pr.empty_suit.is_none() {
                    true
                } else if pr.sink {
                    suit_agnostic_req_nonempty.push(pi as u16);
                    true
                } else {
                    false
                };
                matches!(pr.build.by, BuildBy::None | BuildBy::Any)
                    && matches!(
                        pr.moves,
                        MoveUnit::None
                            | MoveUnit::Top
                            | MoveUnit::Run
                            | MoveUnit::AnyFaceUp
                            | MoveUnit::Supermove
                            | MoveUnit::Whole
                            | MoveUnit::TopOrWhole
                    )
                    && empty_suit_ok
                    && !pr.complete_runs
                    && (pr.admits == crate::card::REAL_FACES
                        || pr.admits == (crate::card::REAL_FACES | (1u64 << crate::card::JOKER)))
            })
            && self.groups.iter().all(|gr| {
                gr.move_fits.is_empty()
                    && gr.exclude_suit.is_none()
                    && !gr.unique_suits
                    && !gr.same_suit_group
                    && gr.empty_match_suit_of.is_none()
                    && !gr.match_depth_suit
                    && gr.swap_bases.is_none()
                    && gr.rank_sequence.is_empty()
                    && gr.can_accept_cond.is_none()
                    && gr.can_empty_accept_cond.is_none()
                    && gr.can_leave_cond.is_none()
                    && gr.flip_cond.is_none()
                    && gr.flush_at_len.is_none()
                    && gr.pair_flush.is_empty()
                    && gr.tiered_set.is_none()
                    && gr.staging.is_none()
            });
        if self.suit_agnostic {
            self.suit_agnostic_req_nonempty = suit_agnostic_req_nonempty;
        } else {
            self.suit_agnostic_req_nonempty.clear();
        }

        // Exact rank-graph connectivity and chain-count pruning for ±1 single-foundation games
        // (with or without wrap, blocked ranks, and single-pass stock-to-foundation).
        let all_non_found_non_stock_must_empty = match &self.win {
            Win::AllOnFoundations => true,
            Win::Empty(gs) => (0..self.groups.len() as u16).all(|gi| {
                matches!(
                    self.groups[gi as usize].kind,
                    PileKind::Foundation | PileKind::Stock
                ) || gs.contains(&gi)
            }),
            _ => false,
        };
        let single_found_stock = match &self.stock {
            None => Some(None),
            Some(st)
                if st.target_kind == PileKind::Foundation
                    && st.count == 1
                    && st.redeals == 0
                    && st.final_to.is_none()
                    && st.final_split_to.is_none()
                    && st.final_also_to.is_none()
                    && st.divert_ranks.is_empty()
                    && st.deal_after_play_to.is_none()
                    && st.redeal_from_groups.is_empty()
                    && st.can_deal_cond.is_none() =>
            {
                Some(Some(st.pile))
            }
            Some(st)
                if st.target_kind != PileKind::Foundation
                    && st.final_to.is_none()
                    && st.final_split_to.is_none()
                    && st.final_also_to.is_none()
                    && st.divert_ranks.is_empty()
                    && st.deal_after_play_to.is_none() =>
            {
                // Stock doesn't deal to foundation: only sound if stock is also empty-win
                // (covered by AllOnFoundations or Empty including stock).
                let stock_must_empty = match &self.win {
                    Win::AllOnFoundations => true,
                    Win::Empty(gs) => gs.contains(&self.pile_group[st.pile as usize]),
                    _ => false,
                };
                stock_must_empty.then_some(None)
            }
            _ => None,
        };
        self.single_found_either = if self.hooks.is_none()
            && self.score.is_none()
            && self.aux.is_none()
            && self.redeal.is_none()
            && self.extract.is_none()
            && self.removal.is_empty()
            && self.jokers == 0
            && self.nranks == 13
            && all_non_found_non_stock_must_empty
            && self.groups.iter().all(|gr| {
                gr.clear_when_full.is_none()
                    && gr.clear_tops.is_none()
                    && gr.flush_at_len.is_none()
                    && gr.pair_flush.is_empty()
                    && gr.replace_on_drop.is_none()
                    && gr.push_off_to.is_empty()
            }) {
            if let Some(stock_pile) = single_found_stock {
                let mut found_piles: Vec<u16> = Vec::new();
                for gr in &self.groups {
                    if gr.kind == PileKind::Foundation {
                        found_piles.extend(gr.piles());
                    }
                }
                if found_piles.len() == 1 {
                    let fp = found_piles[0];
                    let pr = &self.pile_rules[fp as usize];
                    if pr.build.by == BuildBy::Any
                        && pr.build.dir == crate::rules::Dir::Either
                        && pr.build.step == 1
                        && pr.sink
                        && (pr.admits & crate::card::REAL_FACES) == crate::card::REAL_FACES
                    {
                        let mut blocked_mask = 0u16;
                        for &r in &pr.build.blocked_ranks {
                            if (1..=13).contains(&r) {
                                blocked_mask |= 1u16 << (r - 1);
                            }
                        }
                        let fixed_table = (0..self.num_piles()).all(|pi| {
                            pi == fp as usize || stock_pile == Some(pi as u16) || never_accepts(pi)
                        });
                        Some(crate::game::SingleFoundEither {
                            found_pile: fp,
                            stock_pile,
                            wrap: pr.build.wrap,
                            blocked_mask,
                            fixed_table,
                        })
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        // Exact monotone-closure dead-end pruning for dump-tableau + `by: any` ordered sink
        // foundation games (e.g. Sir Tommy, Calculation), plus uniform-direction detection.
        {
            let mut found_piles: Vec<u16> = Vec::new();
            let mut tab_piles: Vec<u16> = Vec::new();
            let mut free_piles: Vec<u16> = Vec::new();
            let mut all_up = true;
            let mut all_dn = true;
            let mut found_ok = true;
            let mut other_ok = true;
            for (gi, gr) in self.groups.iter().enumerate() {
                match gr.kind {
                    PileKind::Foundation => {
                        if !gr.rank_sequence.is_empty()
                            || gr.can_accept_cond.is_some()
                            || gr.can_empty_accept_cond.is_some()
                        {
                            found_ok = false;
                            break;
                        }
                        for p in gr.piles() {
                            let pr = &self.pile_rules[p as usize];
                            if !pr.sink
                                || pr.build.by != BuildBy::Any
                                || !matches!(
                                    pr.build.dir,
                                    crate::rules::Dir::Up | crate::rules::Dir::Down
                                )
                                || pr.build.step == 0
                                || !pr.build.blocked_ranks.is_empty()
                                || !pr.build.gap_ranks.is_empty()
                                || !pr.build.extra_pairs.is_empty()
                                || !pr.build.extra_over.is_empty()
                                || !pr.build.not_over.is_empty()
                                || pr.empty_suit.is_some()
                                || (pr.admits & crate::card::REAL_FACES) != crate::card::REAL_FACES
                                || !matches!(pr.empty, EmptyRule::None | EmptyRule::Rank(_))
                            {
                                found_ok = false;
                                break;
                            }
                            if pr.build.dir != crate::rules::Dir::Up
                                || pr.build.wrap
                                || pr.build.step != 1
                            {
                                all_up = false;
                            }
                            if pr.build.dir != crate::rules::Dir::Down
                                || pr.build.wrap
                                || pr.build.step != 1
                            {
                                all_dn = false;
                            }
                            found_piles.push(p);
                        }
                    }
                    PileKind::Stock | PileKind::Waste => {
                        free_piles.extend(gr.piles());
                    }
                    _ => {
                        let only_to_found = !self.targets_for_group[gi].is_empty()
                            && self.targets_for_group[gi]
                                .iter()
                                .all(|&to| self.pile_kind(to) == PileKind::Foundation);
                        if !only_to_found
                            || !gr.refill_from.is_empty()
                            || gr.can_leave_cond.is_some()
                            || !gr.push_off_to.is_empty()
                            || gr.clear_when_full.is_some()
                            || gr.clear_tops.is_some()
                            || gr.flush_at_len.is_some()
                            || !gr.pair_flush.is_empty()
                            || gr.replace_on_drop.is_some()
                        {
                            other_ok = false;
                            break;
                        }
                        for p in gr.piles() {
                            if self.pile_rules[p as usize].moves != MoveUnit::Top {
                                other_ok = false;
                                break;
                            }
                            tab_piles.push(p);
                        }
                    }
                }
            }
            self.uniform_any_found_dir = if found_ok && !found_piles.is_empty() {
                if all_up {
                    Some(true)
                } else if all_dn {
                    Some(false)
                } else {
                    None
                }
            } else {
                None
            };
            self.dump_found_deadlock = if self.hooks.is_none()
                && self.score.is_none()
                && self.aux.is_none()
                && self.redeal.is_none()
                && self.extract.is_none()
                && self.removal.is_empty()
                && self.jokers == 0
                && self.copies == 1
                && self.choose_base.is_none()
                && !self.has_covers
                && self.pick_piles.is_empty()
                && matches!(self.win, Win::AllOnFoundations)
                && (2..=13).contains(&self.nranks)
                && found_ok
                && other_ok
                && !found_piles.is_empty()
                && found_piles.len() <= 8
                && !tab_piles.is_empty()
                && tab_piles.len() <= 16
            {
                Some(crate::game::DumpFoundDeadlock {
                    found_piles,
                    tab_piles,
                    free_piles,
                })
            } else {
                None
            };
        }

        let mut row_sym_group: Option<usize> = None;
        // Row-symmetric grid hashing for no-redeal `after_left` row-grid games (e.g. Gaps).
        if self.hooks.is_none()
            && self.score.is_none()
            && self.aux.is_none()
            && self.redeal.is_none()
            && self.stock.is_none()
            && self.extract.is_none()
            && self.removal.is_empty()
        {
            if let Win::Rows(wgi, _, _) = self.win {
                let gr = &self.groups[wgi as usize];
                if let Some(cols) = gr.columns {
                    let rows = if cols >= 2 && gr.count % cols == 0 {
                        gr.count / cols
                    } else {
                        0
                    };
                    let pr0 = &self.pile_rules[gr.start as usize];
                    let uniform = self.rules.groups[wgi as usize].piles.is_empty();
                    if rows >= 2
                        && uniform
                        && matches!(pr0.empty, EmptyRule::AfterLeft { .. })
                        && !gr.needs_settle()
                        && !gr.grid_vertical
                        && !gr.grid_bottom_open
                        && gr.reach.is_none()
                        && !gr.requires_rank_on_prev
                        && gr.from_pile_map.is_none()
                        && gr.from_pile_sets.is_none()
                        && gr.staged_empty.is_none()
                        && gr.even_segments.is_none()
                        && gr.swap_bases.is_none()
                        && gr.can_accept_cond.is_none()
                        && gr.can_empty_accept_cond.is_none()
                        && gr.can_leave_cond.is_none()
                        && gr.refill_from.is_empty()
                        && gr.push_off_to.is_empty()
                        && gr.clear_when_full.is_none()
                        && gr.clear_tops.is_none()
                        && gr.flush_at_len.is_none()
                        && gr.pair_flush.is_empty()
                        && gr.replace_on_drop.is_none()
                    {
                        row_sym_group = Some(wgi as usize);
                    }
                }
            }
        }

        // Exact pair-count deficit dead-end pruning for single-rule `PairsSum` removal games
        // (e.g. Pyramid): every card of rank `r` in a win-empty group (not in `alone`) needs
        // a distinct partner of rank `total - r` remaining somewhere in the playable groups + stock.
        self.pairs_sum_deadlock = if self.hooks.is_none()
            && self.score.is_none()
            && self.aux.is_none()
            && self.redeal.is_none()
            && self.extract.is_none()
            && self.jokers == 0
            && self.removal.len() == 1
        {
            if let (crate::rules::RemovalKind::PairsSum { total, ref alone }, Win::Empty(win_gs)) =
                (&self.removal[0].kind, &self.win)
            {
                let total = *total;
                let rem = &self.removal[0];
                let no_transfers_out = win_gs
                    .iter()
                    .all(|&gi| self.targets_for_group[gi as usize].is_empty());
                if (2..=26).contains(&total)
                    && rem.exclude_ranks.is_empty()
                    && no_transfers_out
                    && win_gs.iter().all(|&gi| {
                        let gr = &self.groups[gi as usize];
                        gr.clear_when_full.is_none()
                            && gr.clear_tops.is_none()
                            && gr.flush_at_len.is_none()
                            && gr.pair_flush.is_empty()
                            && gr.replace_on_drop.is_none()
                            && gr.push_off_to.is_empty()
                    })
                {
                    let mut extra_avail_groups: Vec<u16> = Vec::new();
                    for (gi, gr) in self.groups.iter().enumerate() {
                        let gi16 = gi as u16;
                        if gr.kind != PileKind::Foundation
                            && !win_gs.contains(&gi16)
                            && ((rem.from & (1u64 << gi)) != 0
                                || gr.kind == PileKind::Stock
                                || gr.kind == PileKind::Waste)
                        {
                            extra_avail_groups.push(gi16);
                        }
                    }
                    let _ = alone;
                    Some(crate::game::PairsSumDeadlock {
                        total,
                        win_groups: win_gs.clone(),
                        extra_avail_groups,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        // Exact dual-foundation (4 UP + 4 DOWN sink suit foundations) + non-accepting tableau dead-end pruning.
        self.dual_found_fixed_tab = if self.hooks.is_none()
            && self.score.is_none()
            && self.aux.is_none()
            && self.redeal.is_none()
            && self.extract.is_none()
            && self.removal.is_empty()
            && self.jokers == 0
            && self.nranks == 13
            && self.copies == 2
            && matches!(self.win, Win::AllOnFoundations)
            && self.stock.as_ref().is_none_or(|st| {
                st.redeal_from_groups.is_empty()
                    && st.bookend.is_none()
                    && st.sweep_group_on_waste.is_none()
                    && !st.redeal_waste_onto_group
                    && st.final_to.is_none()
                    && st.final_split_to.is_none()
                    && st.final_also_to.is_none()
            }) {
            let mut up_p = [u16::MAX; 4];
            let mut dn_p = [u16::MAX; 4];
            let mut found_ok = true;
            let mut found_cnt = 0usize;
            let mut has_tab = false;
            let mut tab_ok = true;
            for gr in &self.groups {
                match gr.kind {
                    PileKind::Foundation => {
                        for p in gr.piles() {
                            found_cnt += 1;
                            let pr = &self.pile_rules[p as usize];
                            if pr.build.by != BuildBy::Suit
                                || pr.build.wrap
                                || pr.build.step != 1
                                || pr.moves != MoveUnit::None
                            {
                                found_ok = false;
                                break;
                            }
                            let Some(su) = pr.empty_suit.or_else(|| {
                                (0..4u8).find_map(|si| {
                                    let sf = self.suit_faces[si as usize];
                                    ((pr.admits & crate::card::REAL_FACES) == sf)
                                        .then(|| crate::card::Suit::from_index(si))
                                })
                            }) else {
                                found_ok = false;
                                break;
                            };
                            let si = su as usize;
                            match pr.build.dir {
                                crate::rules::Dir::Up if up_p[si] == u16::MAX => up_p[si] = p,
                                crate::rules::Dir::Down if dn_p[si] == u16::MAX => dn_p[si] = p,
                                _ => {
                                    found_ok = false;
                                    break;
                                }
                            }
                        }
                    }
                    PileKind::Tableau => {
                        has_tab = true;
                        for p in gr.piles() {
                            let moves = self.pile_rules[p as usize].moves;
                            if !never_accepts(p as usize)
                                || !matches!(moves, MoveUnit::None | MoveUnit::Top)
                            {
                                tab_ok = false;
                                break;
                            }
                        }
                    }
                    PileKind::Stock | PileKind::Waste => {}
                    _ => {
                        for p in gr.piles() {
                            if !never_accepts(p as usize) {
                                tab_ok = false;
                                break;
                            }
                        }
                    }
                }
            }
            if found_ok
                && tab_ok
                && has_tab
                && found_cnt == 8
                && up_p.iter().all(|&p| p != u16::MAX)
                && dn_p.iter().all(|&p| p != u16::MAX)
            {
                Some((up_p, dn_p))
            } else {
                None
            }
        } else {
            None
        };

        // Compile-time-verified cyclic blocking-graph deadlock detector for single-deck
        // foundation-win games with ordered suit foundations and restricted empty spaces.
        self.deadlock_config = if self.hooks.is_none()
            && self.score.is_none()
            && self.removal.is_empty()
            && self.redeal.is_none()
            && self.jokers == 0
            && self.copies == 1
            && self.choose_base.is_none()
            && self.extract.is_none()
            && !self.has_covers
            && self.pick_piles.is_empty()
            && matches!(self.win, Win::AllOnFoundations)
            && self.nranks >= 2
        {
            let mut found_piles: Vec<u16> = Vec::new();
            let mut found_dir: Option<bool> = None; // Some(true) = Up, Some(false) = Down
            let mut found_ok = true;
            let mut found_is_sink = true;

            let min_rank = (1..=13u8).find(|&r| self.rank_idx[r as usize] == 0);
            let max_rank = (1..=13u8).find(|&r| self.rank_idx[r as usize] == self.nranks - 1);
            let empty_mask = |pr: &crate::game::PileRules| -> u64 {
                let base = match &pr.empty {
                    EmptyRule::None => 0u64,
                    EmptyRule::Rank(r) => self.rank_faces.get(*r as usize).copied().unwrap_or(0),
                    EmptyRule::Ranks(rs) => rs.iter().fold(0u64, |m, &r| {
                        m | self.rank_faces.get(r as usize).copied().unwrap_or(0)
                    }),
                    _ => crate::card::REAL_FACES,
                };
                let suit_mask = pr
                    .empty_suit
                    .map_or(crate::card::REAL_FACES, |su| self.suit_faces[su as usize]);
                base & suit_mask & pr.admits
            };

            for gr in &self.groups {
                if gr.kind != PileKind::Foundation {
                    continue;
                }
                for p in gr.piles() {
                    found_piles.push(p);
                    let pr = &self.pile_rules[p as usize];
                    if pr.build.by != BuildBy::Suit || pr.build.wrap || pr.build.step != 1 {
                        found_ok = false;
                        break;
                    }
                    if pr.moves != MoveUnit::None {
                        found_is_sink = false;
                    }
                    let is_up = match pr.build.dir {
                        crate::rules::Dir::Up => true,
                        crate::rules::Dir::Down => false,
                        _ => {
                            found_ok = false;
                            break;
                        }
                    };
                    if let Some(prev) = found_dir {
                        if prev != is_up {
                            found_ok = false;
                            break;
                        }
                    } else {
                        found_dir = Some(is_up);
                    }
                    // Empty foundation must only accept the starting rank for this direction.
                    let base_rank = if is_up { min_rank } else { max_rank };
                    let Some(br) = base_rank else {
                        found_ok = false;
                        break;
                    };
                    let allowed_base = self.rank_faces[br as usize];
                    if (empty_mask(pr) & !allowed_base) != 0 {
                        found_ok = false;
                        break;
                    }
                }
            }

            let stock_ok = self.stock.as_ref().is_none_or(|st| {
                (st.redeals == 0 || st.target_kind == PileKind::Waste)
                    && !st.fill_empty_or_reshuffle
                    && st.reshuffle_at_counter.is_none()
                    && !st.redeal_redistribute_reverse
                    && st.redeal_from_groups.is_empty()
                    && st.bookend.is_none()
                    && st.sweep_to_discard_round1.is_none()
                    && st.sweep_group_on_waste.is_none()
                    && st.sweep_scratch.is_none()
                    && st.fan_rows.is_none()
                    && st.drop_to_before_deal.is_none()
                    && st.redeal_bottom_count_from.is_none()
                    && st.top_up_group_to.is_none()
            });
            let groups_ok = self.groups.iter().all(|gr| {
                gr.swap_bases.is_none()
                    && gr.swap_on_waste_match.is_none()
                    && gr.flush_at_len.is_none()
                    && gr.pair_flush.is_empty()
                    && gr.tiered_set.is_none()
                    && gr.staging.is_none()
                    && gr.push_off_to.is_empty()
                    && !gr.spill_when_hollow
                    && gr.replace_on_drop.is_none()
                    && gr.clear_when_full.is_none()
                    && gr.clear_tops.is_none()
                    && !gr.accept_any_on_single
                    && gr.unrestricted_from == 0
                    && gr.empty_open_after_bases.is_none()
                    && gr.empty_open_when_full.is_none()
                    && gr.empty_match_suit_of.is_none()
                    && gr.staged_empty.is_none()
                    && !gr.fission_shift
                    && gr.secondary_stock.is_none()
                    && gr.move_fits.is_empty()
                    && !gr.accept_whole_from_group
                    && !gr.compact
                    && !gr.compact_face_up
                    && gr.one_way_split.is_none()
            });

            if found_ok && stock_ok && groups_ok && !found_piles.is_empty() {
                let up = found_dir.unwrap();
                let mut tab_parents = [0u64; FACES];
                let mut tab_empty_admits = 0u64;
                let mut blocked_piles: Vec<u16> = Vec::new();
                let mut all_pack_faces = 0u64;
                for (f, &in_p) in self.in_pack.iter().enumerate() {
                    if in_p {
                        all_pack_faces |= 1u64 << f;
                    }
                }

                for (gi, gr) in self.groups.iter().enumerate() {
                    if gr.kind == PileKind::Foundation {
                        continue;
                    }
                    let gi16 = gi as u16;
                    let is_stock_or_waste = matches!(gr.kind, PileKind::Stock | PileKind::Waste);
                    let touched_by_stock_gather = self.stock.as_ref().is_some_and(|st| {
                        st.redeal_from_groups.contains(&gi16)
                            || st.bookend == Some(gi16)
                            || st.sweep_group_on_waste == Some(gi16)
                    });
                    for p in gr.piles() {
                        let pr = &self.pile_rules[p as usize];
                        if !never_accepts(p as usize) {
                            tab_empty_admits |= empty_mask(pr) & all_pack_faces;
                            for g_face in 0..FACES {
                                if !self.in_pack[g_face] {
                                    continue;
                                }
                                let mut kids = pr.fits[g_face] & pr.admits & all_pack_faces;
                                while kids != 0 {
                                    let f = kids.trailing_zeros() as usize;
                                    tab_parents[f] |= 1u64 << g_face;
                                    kids &= kids - 1;
                                }
                            }
                        }
                        let safe_move_unit = matches!(
                            pr.moves,
                            MoveUnit::None
                                | MoveUnit::Top
                                | MoveUnit::Run
                                | MoveUnit::SuitRun
                                | MoveUnit::Supermove
                                | MoveUnit::AltColorRun
                                | MoveUnit::SameColorRun
                        );
                        if !is_stock_or_waste
                            && !touched_by_stock_gather
                            && self.stock_pile != Some(p)
                            && safe_move_unit
                        {
                            blocked_piles.push(p);
                        }
                    }
                }

                // Only enable when at least one face in the pack can potentially be unparkable
                // (not admitted on any empty non-foundation pile, and either statically parentless
                // or foundations are sinks so parents can disappear onto foundations).
                let can_ever_be_unparkable = (0..FACES).any(|f| {
                    self.in_pack[f]
                        && (tab_empty_admits & (1u64 << f)) == 0
                        && (tab_parents[f] == 0 || found_is_sink)
                });
                if can_ever_be_unparkable && !blocked_piles.is_empty() {
                    Some(crate::game::DeadlockConfig {
                        up,
                        found_is_sink,
                        tab_parents,
                        tab_empty_admits,
                        blocked_piles,
                        found_piles,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(gi) = row_sym_group {
            self.groups[gi].row_symmetric = true;
        }
    }
}
