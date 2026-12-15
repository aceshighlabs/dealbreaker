use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::atomic::AtomicBool;

use crate::card::Card;
use crate::game::{Action, Game, Move, State};

use super::{Ctx, Outcome, SolveOptions, SolveResult, Stop};

/// Contiguous slab-backed arena of position snapshots (`Card` slices + per-pile lengths + metadata).
///
/// Stores cards in a single `Vec<Card>` and pile lengths in a single `Vec<u16>`, so pushing and
/// restoring snapshots use pure `memcpy` (`extend_from_slice`) with zero per-node heap
/// allocations and zero per-card byte conversion.
struct BoardSnapshot {
    cards_start: u32,
    redeals_used: u32,
    aux: [i16; 2],
    base_rank: Option<u8>,
}

#[doc(hidden)]
pub struct BoardArena {
    num_piles: usize,
    cards: Vec<Card>,
    lens: Vec<u16>,
    snaps: Vec<BoardSnapshot>,
}

impl BoardArena {
    pub fn new(num_piles: usize) -> Self {
        Self {
            num_piles,
            cards: Vec::new(),
            lens: Vec::new(),
            snaps: Vec::new(),
        }
    }

    pub fn with_capacity(num_piles: usize, cap_nodes: usize, total_cards: usize) -> Self {
        Self {
            num_piles,
            cards: Vec::with_capacity(cap_nodes * total_cards),
            lens: Vec::with_capacity(cap_nodes * num_piles),
            snaps: Vec::with_capacity(cap_nodes),
        }
    }

    pub fn clear(&mut self) {
        self.cards.clear();
        self.lens.clear();
        self.snaps.clear();
    }

    #[inline]
    pub fn push_state(&mut self, s: &State) -> u32 {
        let id = self.snaps.len() as u32;
        let cards_start = self.cards.len() as u32;
        for p in &s.piles {
            self.lens.push(p.len() as u16);
            self.cards.extend_from_slice(p);
        }
        self.snaps.push(BoardSnapshot {
            cards_start,
            redeals_used: s.redeals_used,
            aux: s.aux,
            base_rank: s.base_rank,
        });
        id
    }

    #[inline]
    pub fn restore_into(&self, id: u32, s: &mut State) {
        let idx = id as usize;
        let snap = &self.snaps[idx];
        let mut off = snap.cards_start as usize;
        let len_start = idx * self.num_piles;
        let lens = &self.lens[len_start..len_start + self.num_piles];
        for (p, &len) in s.piles.iter_mut().zip(lens) {
            let len = len as usize;
            p.clear();
            p.extend_from_slice(&self.cards[off..off + len]);
            off += len;
        }
        s.redeals_used = snap.redeals_used;
        s.base_rank = snap.base_rank;
        s.aux = snap.aux;
    }

    #[inline]
    pub fn copy_from(&mut self, other: &BoardArena, id: u32) -> u32 {
        let idx = id as usize;
        let snap = &other.snaps[idx];
        let len_start = idx * self.num_piles;
        let lens = &other.lens[len_start..len_start + self.num_piles];
        let total: usize = lens.iter().map(|&l| l as usize).sum();
        let src_start = snap.cards_start as usize;
        let dst_id = self.snaps.len() as u32;
        let dst_start = self.cards.len() as u32;
        self.lens.extend_from_slice(lens);
        self.cards
            .extend_from_slice(&other.cards[src_start..src_start + total]);
        self.snaps.push(BoardSnapshot {
            cards_start: dst_start,
            redeals_used: snap.redeals_used,
            aux: snap.aux,
            base_rank: snap.base_rank,
        });
        dst_id
    }

    #[inline]
    pub(super) fn eq_state(&self, id: u32, s: &State) -> bool {
        let idx = id as usize;
        let snap = &self.snaps[idx];
        if snap.redeals_used != s.redeals_used || snap.base_rank != s.base_rank || snap.aux != s.aux
        {
            return false;
        }
        let mut off = snap.cards_start as usize;
        let len_start = idx * self.num_piles;
        let lens = &self.lens[len_start..len_start + self.num_piles];
        for (p, &len) in s.piles.iter().zip(lens) {
            let len = len as usize;
            if p.as_slice() != &self.cards[off..off + len] {
                return false;
            }
            off += len;
        }
        true
    }
}

impl<'g, 'c> Ctx<'g, 'c> {
    pub(super) fn best_first(
        &mut self,
        start: &State,
        budget: u64,
        weighted: bool,
        stall_limit: u64,
    ) -> SolveResult {
        self.best_first_bounded(start, budget, weighted, stall_limit, u32::MAX)
    }

    pub(super) fn best_first_bounded(
        &mut self,
        start: &State,
        budget: u64,
        weighted: bool,
        stall_limit: u64,
        max_depth: u32,
    ) -> SolveResult {
        if self.stop.is_stopped_now() {
            return SolveResult {
                outcome: Outcome::GaveUp,
                states: 0,
            };
        }
        self.use_prefix = false;
        let g = self.g;
        struct Node {
            parent: u32,
            mv: Move,
            depth: u32,
            snap: u32,
        }
        let mut nodes: Vec<Node> = Vec::new();
        let mut arena = BoardArena::new(g.num_piles());
        let mut heap: BinaryHeap<Reverse<(u64, u32)>> = BinaryHeap::new();
        let root_h = self.hash(start);
        self.seen.insert(root_h);
        if g.is_won(start) {
            return SolveResult {
                outcome: Outcome::Solved(Vec::new()),
                states: 1,
            };
        }
        if self.is_dead_end(start) {
            return SolveResult {
                outcome: Outcome::Unsolvable,
                states: 1,
            };
        }
        let root_snap = arena.push_state(start);
        nodes.push(Node {
            parent: u32::MAX,
            mv: Move::new(Action::Deal),
            depth: 0,
            snap: root_snap,
        });
        heap.push(Reverse((0, 0)));
        let mut states = 1u64;
        let mut best_h = u32::MAX;
        let mut last_improve = 1u64;
        let mut depth_pruned = false;
        let mut s = start.clone();
        while let Some(Reverse((_, idx))) = heap.pop() {
            if self.stop.should_stop(states) {
                return SolveResult {
                    outcome: Outcome::GaveUp,
                    states,
                };
            }
            let node = &nodes[idx as usize];
            let depth = node.depth;
            if depth.saturating_add(1) >= max_depth {
                depth_pruned = true;
                continue;
            }
            arena.restore_into(node.snap, &mut s);
            self.forget_all();
            let mut won_mv: Option<(Move, Option<Move>)> = None;
            let mut hit_budget = false;
            self.visit_children(&mut s, |ctx, st, mv, follow_up, need| {
                let d = depth + if follow_up.is_some() { 2 } else { 1 };
                if d >= max_depth {
                    depth_pruned = true;
                    return false;
                }
                let hash = ctx.hash(st);
                if !ctx.seen.insert(hash) {
                    return false;
                }
                states += 1;
                if ctx.g.is_won(st) {
                    won_mv = Some((mv, follow_up));
                    return true;
                }
                let h = ctx.heuristic_with_need(st, need);
                if h < best_h {
                    best_h = h;
                    last_improve = states;
                }
                let snap = arena.push_state(st);
                let (parent_id, final_mv) = if let Some(mv2) = follow_up {
                    let mid = nodes.len() as u32;
                    nodes.push(Node {
                        parent: idx,
                        mv,
                        depth: depth + 1,
                        snap: u32::MAX,
                    });
                    (mid, mv2)
                } else {
                    (idx, mv)
                };
                let n = nodes.len() as u32;
                nodes.push(Node {
                    parent: parent_id,
                    mv: final_mv,
                    depth: d,
                    snap,
                });
                let pri = if weighted {
                    // Weighted A*: f = 2*h + depth, tie-broken by h and talon offset.
                    let f = (h as u64) * 2 + (d as u64);
                    (f << 28) | ((h.min(0xffff) as u64) << 12) | (mv.talon.min(4095) as u64)
                } else {
                    // Greedy; among equals, deeper first, which crosses plateaus far faster.
                    let score = (h << 8) | (mv.talon.min(255) as u32);
                    ((score as u64) << 20) + (0xfffff - (d as u64).min(0xfffff))
                };
                heap.push(Reverse((pri, n)));
                if states >= budget
                    || states.saturating_sub(last_improve) >= stall_limit
                    || ctx.stop.should_stop(states)
                {
                    hit_budget = true;
                    return true;
                }
                false
            });
            if let Some((mv, follow_up)) = won_mv {
                let mut line = Vec::new();
                if let Some(mv2) = follow_up {
                    line.push(mv2);
                }
                line.push(mv);
                let mut at = idx;
                while at != 0 {
                    line.push(nodes[at as usize].mv);
                    at = nodes[at as usize].parent;
                }
                line.reverse();
                return SolveResult {
                    outcome: Outcome::Solved(line),
                    states,
                };
            }
            if hit_budget {
                return SolveResult {
                    outcome: Outcome::GaveUp,
                    states,
                };
            }
        }
        SolveResult {
            outcome: if depth_pruned {
                Outcome::GaveUp
            } else {
                Outcome::Unsolvable
            },
            states,
        }
    }

    // ----- Beam search -----------------------------------------------------------------------

    /// Adaptive-width breadth-first beam search ordered by heuristic, breaking ties with the
    /// state hash so flat plateaus explore diverse lines in parallel. Automatically narrows the
    /// beam on high-branching / deep games so it can reach goal depth within `budget`. Unsound
    /// (never returns `Unsolvable`).
    pub(super) fn beam_search(
        &mut self,
        start: &State,
        budget: u64,
        max_width: usize,
    ) -> SolveResult {
        if self.stop.is_stopped_now() || max_width == 0 {
            return SolveResult {
                outcome: Outcome::GaveUp,
                states: 0,
            };
        }
        self.use_prefix = false;
        let g = self.g;
        let root_h = self.hash(start);
        self.seen.insert(root_h);
        if g.is_won(start) {
            return SolveResult {
                outcome: Outcome::Solved(Vec::new()),
                states: 1,
            };
        }
        if self.is_dead_end(start) {
            return SolveResult {
                outcome: Outcome::GaveUp,
                states: 1,
            };
        }
        struct TreeNode {
            parent: u32,
            mv: Move,
        }
        struct BeamEntry {
            node_idx: u32,
            snap: u32,
        }
        struct Candidate {
            pri: u64,
            h: u32,
            parent: u32,
            mv: Move,
            follow_up: Option<Move>,
            snap: u32,
        }
        let mut tree: Vec<TreeNode> = vec![TreeNode {
            parent: u32::MAX,
            mv: Move::new(Action::Deal),
        }];
        let mut cur_arena = BoardArena::new(g.num_piles());
        let mut next_arena = BoardArena::new(g.num_piles());
        let root_snap = cur_arena.push_state(start);
        let mut frontier: Vec<BeamEntry> = vec![BeamEntry {
            node_idx: 0,
            snap: root_snap,
        }];
        let mut candidates: Vec<Candidate> = Vec::new();
        let mut states = 1u64;
        let mut s = start.clone();
        let pw = self.search.progress_weight.max(1);

        while !frontier.is_empty() {
            candidates.clear();
            next_arena.clear();
            let mut won: Option<(u32, Move, Option<Move>)> = None;
            let mut hit_budget = false;

            for entry in &frontier {
                if self.stop.should_stop(states) {
                    return SolveResult {
                        outcome: Outcome::GaveUp,
                        states,
                    };
                }
                cur_arena.restore_into(entry.snap, &mut s);
                self.forget_all();
                let parent_idx = entry.node_idx;
                self.visit_children(&mut s, |ctx, st, mv, follow_up, need| {
                    let hash = ctx.hash(st);
                    if !ctx.seen.insert(hash) {
                        return false;
                    }
                    states += 1;
                    if ctx.g.is_won(st) {
                        won = Some((parent_idx, mv, follow_up));
                        return true;
                    }
                    let h = ctx.heuristic_with_need(st, need);
                    let snap = next_arena.push_state(st);
                    // Primary key: heuristic h, then smaller talon skip, then low bits of hash
                    // for diversity across flat plateaus.
                    let pri = ((h.min(0x00ff_ffff) as u64) << 40)
                        | ((mv.talon.min(255) as u64) << 32)
                        | ((hash as u32) as u64);
                    candidates.push(Candidate {
                        pri,
                        h,
                        parent: parent_idx,
                        mv,
                        follow_up,
                        snap,
                    });
                    if states >= budget || ctx.stop.should_stop(states) {
                        hit_budget = true;
                        return true;
                    }
                    false
                });
                if won.is_some() || hit_budget {
                    break;
                }
            }

            if let Some((parent_idx, mv, follow_up)) = won {
                let mut line = Vec::new();
                if let Some(mv2) = follow_up {
                    line.push(mv2);
                }
                line.push(mv);
                let mut at = parent_idx;
                while at != 0 {
                    line.push(tree[at as usize].mv);
                    at = tree[at as usize].parent;
                }
                line.reverse();
                return SolveResult {
                    outcome: Outcome::Solved(line),
                    states,
                };
            }
            if hit_budget || candidates.is_empty() {
                return SolveResult {
                    outcome: Outcome::GaveUp,
                    states,
                };
            }

            // Adapt width to remaining budget, estimated remaining steps, and observed branching.
            let min_h = candidates.iter().map(|c| c.h).min().unwrap_or(0);
            let est_steps = ((min_h / pw) as u64).clamp(8, g.total_cards.max(16) as u64);
            let avg_branch = (candidates.len() / frontier.len().max(1)).max(2) as u64;
            let rem_budget = budget.saturating_sub(states);
            let width = (rem_budget / (est_steps * avg_branch)).clamp(6, max_width as u64) as usize;

            if candidates.len() > width {
                candidates.select_nth_unstable_by_key(width, |c| c.pri);
                candidates.truncate(width);
            }
            frontier.clear();
            cur_arena.clear();
            for c in &candidates {
                let (parent_id, final_mv) = if let Some(mv2) = c.follow_up {
                    let mid = tree.len() as u32;
                    tree.push(TreeNode {
                        parent: c.parent,
                        mv: c.mv,
                    });
                    (mid, mv2)
                } else {
                    (c.parent, c.mv)
                };
                let node_idx = tree.len() as u32;
                tree.push(TreeNode {
                    parent: parent_id,
                    mv: final_mv,
                });
                let snap = cur_arena.copy_from(&next_arena, c.snap);
                frontier.push(BeamEntry { node_idx, snap });
            }
        }
        SolveResult {
            outcome: Outcome::GaveUp,
            states,
        }
    }

    /// Deterministic restarting noisy-greedy rollouts. Explores deep lines linearly with no
    /// open-list heap, cycling noise amplitude across restarts to escape local minima on deep or
    /// high-branching games. Unsound (never returns `Unsolvable`).
    pub(super) fn rollout_search(&mut self, start: &State, budget: u64) -> SolveResult {
        if self.stop.is_stopped_now() || budget == 0 {
            return SolveResult {
                outcome: Outcome::GaveUp,
                states: 0,
            };
        }
        self.use_prefix = false;
        let g = self.g;
        if g.is_won(start) {
            return SolveResult {
                outcome: Outcome::Solved(Vec::new()),
                states: 1,
            };
        }
        if self.is_dead_end(start) {
            return SolveResult {
                outcome: Outcome::GaveUp,
                states: 1,
            };
        }
        let root_hash = self.hash(start);
        let mut rng = crate::rng::Rng::new(
            (root_hash as u64) ^ ((root_hash >> 64) as u64) ^ 0x9e37_79b9_7f4a_7c15,
        );
        let max_depth = (g.total_cards as usize * 4).clamp(128, 1024);
        let mut states = 1u64;
        let mut s = start.clone();
        let mut line: Vec<Move> = Vec::with_capacity(max_depth.min(256));
        let mut attempt = 0u32;

        while states < budget && !self.stop.is_stopped_now() {
            for (dst, src) in s.piles.iter_mut().zip(&start.piles) {
                dst.clear();
                dst.extend_from_slice(src);
            }
            s.redeals_used = start.redeals_used;
            s.base_rank = start.base_rank;
            s.seed = start.seed;
            s.aux = start.aux;
            self.seen.clear();
            self.seen.insert(root_hash);
            self.journal.clear();
            self.forget_all();
            line.clear();

            let noise_mask: u32 = match attempt & 3 {
                0 => 3,
                1 => 7,
                2 => 15,
                _ => 31,
            };
            attempt = attempt.wrapping_add(1);

            for _ in 0..max_depth {
                if states >= budget || self.stop.should_stop(states) {
                    return SolveResult {
                        outcome: Outcome::GaveUp,
                        states,
                    };
                }
                let mut won_mv: Option<(Move, Option<Move>)> = None;
                let mut best: Option<(u32, Move, Option<Move>, u128)> = None;
                let mut hit_budget = false;
                self.visit_children(&mut s, |ctx, st, mv, follow_up, need| {
                    let hash = ctx.hash(st);
                    if ctx.seen.contains(&hash) {
                        return false;
                    }
                    states += 1;
                    if ctx.g.is_won(st) {
                        won_mv = Some((mv, follow_up));
                        return true;
                    }
                    let h = ctx.heuristic_with_need(st, need);
                    let jitter = (rng.next_u64() as u32) & noise_mask;
                    let score = h.saturating_add(jitter);
                    if best.is_none_or(|(b, _, _, _)| score < b) {
                        best = Some((score, mv, follow_up, hash));
                    }
                    if states >= budget || ctx.stop.should_stop(states) {
                        hit_budget = true;
                        return true;
                    }
                    false
                });
                if let Some((mv, follow_up)) = won_mv {
                    line.push(mv);
                    if let Some(mv2) = follow_up {
                        line.push(mv2);
                    }
                    return SolveResult {
                        outcome: Outcome::Solved(line),
                        states,
                    };
                }
                if hit_budget {
                    return SolveResult {
                        outcome: Outcome::GaveUp,
                        states,
                    };
                }
                let Some((_, mv, follow_up, hash)) = best else {
                    break;
                };
                self.seen.insert(hash);
                let mark = self.play(&mut s, mv);
                if let Some(mv2) = follow_up {
                    self.play(&mut s, mv2);
                }
                self.journal.truncate(mark);
                line.push(mv);
                if let Some(mv2) = follow_up {
                    line.push(mv2);
                }
            }
        }
        SolveResult {
            outcome: Outcome::GaveUp,
            states,
        }
    }
}

/// Run `count` fast, bounded noisy best-first playouts from `start` without peeking at
/// face-down cards. Each playout models a human player with modest tactical lookahead (a
/// small state budget) and slight move-ordering variation. Returns how many playouts won.
pub(crate) fn run_playouts(
    game: &Game,
    start: &State,
    count: u32,
    seed: u64,
    cancel: Option<&AtomicBool>,
) -> u32 {
    if count == 0 {
        return 0;
    }
    const PLAYOUT_BUDGET: u64 = 400;
    let opts = SolveOptions {
        autoplay: true,
        shorten: false,
        ..SolveOptions::default()
    };
    let stop = Stop::new(&opts, cancel, None);
    let mut ctx = Ctx::new(game, &opts, stop);
    ctx.fast = true;
    ctx.eager_autoplay = true;
    ctx.visible_only = true;
    ctx.use_prefix = false;
    let mut rng = crate::rng::Rng::new(seed);
    let mut wins = 0u32;
    let random_future = game.rules().redeal.as_ref().is_some_and(|r| {
        matches!(
            r.how,
            crate::rules::RedealHow::Shuffle { .. }
                | crate::rules::RedealHow::ShuffleTopUp { .. }
                | crate::rules::RedealHow::ShuffleRedeal
                | crate::rules::RedealHow::ShuffleFill { .. }
                | crate::rules::RedealHow::GridShuffle
                | crate::rules::RedealHow::GridShuffleRandomGaps
                | crate::rules::RedealHow::GridShuffleEndGaps
        )
    }) || game.rules().stock.as_ref().is_some_and(|st| {
        st.redeal_shuffle || st.fill_empty_or_reshuffle || st.reshuffle_at_counter.is_some()
    });

    let mut arena = BoardArena::with_capacity(
        game.num_piles(),
        PLAYOUT_BUDGET as usize,
        game.total_cards as usize,
    );
    let mut heap: BinaryHeap<Reverse<(u32, u32)>> =
        BinaryHeap::with_capacity(PLAYOUT_BUDGET as usize);
    let mut s = start.clone();
    let mut work = start.clone();

    for _ in 0..count {
        if stop.is_stopped_now() {
            break;
        }
        for (dst, src) in s.piles.iter_mut().zip(&start.piles) {
            dst.clear();
            dst.extend_from_slice(src);
        }
        s.redeals_used = start.redeals_used;
        s.base_rank = start.base_rank;
        s.seed = start.seed;
        s.aux = start.aux;
        if random_future {
            s.seed = rng.next_u64();
        }
        if game.is_won(&s) {
            wins += 1;
            continue;
        }
        ctx.seen.clear();
        ctx.journal.clear();
        ctx.forget_all();
        arena.clear();
        heap.clear();

        let root = ctx.hash(&s);
        ctx.seen.insert(root);
        let root_id = arena.push_state(&s);
        heap.push(Reverse((0, root_id)));

        let mut expanded = 0u64;
        let mut won_this = false;
        while let Some(Reverse((_, id))) = heap.pop() {
            if expanded >= PLAYOUT_BUDGET || stop.is_stopped_now() {
                break;
            }
            expanded += 1;
            arena.restore_into(id, &mut work);
            if random_future {
                work.seed = s.seed;
            }
            ctx.forget_all();
            ctx.visit_children(&mut work, |c, st, _mv, _fu, need| {
                if c.g.is_won(st) {
                    won_this = true;
                    return true;
                }
                let h_hash = c.hash(st);
                if !c.seen.insert(h_hash) {
                    return false;
                }
                let h = c.heuristic_with_need(st, need);
                let jitter = (rng.next_u64() & 3) as u32;
                let nid = arena.push_state(st);
                heap.push(Reverse((h.saturating_add(jitter), nid)));
                false
            });
            if won_this {
                break;
            }
        }
        if won_this {
            wins += 1;
        }
    }
    wins
}

/// Rank all distinct legal next steps from `sample` using the visible-only heuristic
/// (lower score is better). Callers must pass a determinized/masked state if `sample`
/// contains hidden cards so that newly flipped cards do not leak true hidden identities.
pub(crate) fn rank_visible_moves(game: &Game, sample: &State) -> Vec<(crate::game::Step, u32)> {
    let opts = SolveOptions {
        autoplay: false,
        shorten: false,
        ..SolveOptions::default()
    };
    let mut ctx = Ctx::new(game, &opts, Stop::none());
    ctx.fast = true;
    ctx.visible_only = true;
    ctx.use_prefix = false;
    let moves = game.distinct_moves(sample);
    let mut ranked: Vec<(crate::game::Step, u32)> = Vec::with_capacity(moves.len());
    let mut s = sample.clone();
    let mut j = Vec::new();
    for mv in moves {
        let Some(step) = game.steps(sample, &[mv]).into_iter().next() else {
            continue;
        };
        let mark = j.len();
        game.apply(&mut s, mv, &mut j);
        let h = if game.is_won(&s) {
            0
        } else {
            ctx.heuristic_with_need(&s, None)
        };
        game.undo_to(&mut s, &mut j, mark);
        ranked.push((step, h));
    }
    ranked.sort_by_key(|&(_, h)| h);
    ranked
}
