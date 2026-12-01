use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::atomic::AtomicBool;

use crate::card::Card;
use crate::game::{Action, Game, Move, State};

use super::{Ctx, Outcome, SolveOptions, SolveResult, Stop};

impl<'g, 'c> Ctx<'g, 'c> {
    pub(super) fn best_first(
        &mut self,
        start: &State,
        budget: u64,
        weighted: bool,
        stall_limit: u64,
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
            enc_start: u32,
            enc_len: u16,
        }
        let mut nodes: Vec<Node> = Vec::new();
        let mut enc_arena: Vec<u8> = Vec::new();
        let mut heap: BinaryHeap<Reverse<(u64, u32)>> = BinaryHeap::new();
        let root_h = self.hash(start);
        self.seen.insert(root_h);
        if g.is_won(start) {
            return SolveResult {
                outcome: Outcome::Solved(Vec::new()),
                states: 1,
            };
        }
        let root_start = enc_arena.len() as u32;
        encode_into(start, &mut enc_arena);
        let root_len = (enc_arena.len() as u32 - root_start) as u16;
        nodes.push(Node {
            parent: u32::MAX,
            mv: Move::new(Action::Deal),
            depth: 0,
            enc_start: root_start,
            enc_len: root_len,
        });
        heap.push(Reverse((0, 0)));
        let mut states = 1u64;
        let mut best_h = u32::MAX;
        let mut last_improve = 1u64;
        let mut s = start.clone();
        while let Some(Reverse((_, idx))) = heap.pop() {
            if self.stop.should_stop(states) {
                return SolveResult {
                    outcome: Outcome::GaveUp,
                    states,
                };
            }
            let node = &nodes[idx as usize];
            let es = node.enc_start as usize;
            let el = node.enc_len as usize;
            decode_into(&enc_arena[es..es + el], &mut s);
            self.forget_all();
            let depth = node.depth;
            let mut won_mv: Option<Move> = None;
            let mut hit_budget = false;
            self.visit_children(&mut s, |ctx, st, mv, need| {
                let hash = ctx.hash(st);
                if !ctx.seen.insert(hash) {
                    return false;
                }
                states += 1;
                if ctx.g.is_won(st) {
                    won_mv = Some(mv);
                    return true;
                }
                let h = ctx.heuristic_with_need(st, need);
                if h < best_h {
                    best_h = h;
                    last_improve = states;
                }
                let enc_start = enc_arena.len() as u32;
                encode_into(st, &mut enc_arena);
                let enc_len = (enc_arena.len() as u32 - enc_start) as u16;
                let n = nodes.len() as u32;
                let d = depth + 1;
                nodes.push(Node {
                    parent: idx,
                    mv,
                    depth: d,
                    enc_start,
                    enc_len,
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
            if let Some(mv) = won_mv {
                let mut line = vec![mv];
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
            outcome: Outcome::Unsolvable,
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
        struct TreeNode {
            parent: u32,
            mv: Move,
        }
        struct BeamEntry {
            node_idx: u32,
            enc_start: u32,
            enc_len: u16,
        }
        struct Candidate {
            pri: u64,
            h: u32,
            parent: u32,
            mv: Move,
            enc_start: u32,
            enc_len: u16,
        }
        let mut tree: Vec<TreeNode> = vec![TreeNode {
            parent: u32::MAX,
            mv: Move::new(Action::Deal),
        }];
        let mut cur_arena: Vec<u8> = Vec::new();
        let mut next_arena: Vec<u8> = Vec::new();
        let root_start = cur_arena.len() as u32;
        encode_into(start, &mut cur_arena);
        let root_len = (cur_arena.len() as u32 - root_start) as u16;
        let mut frontier: Vec<BeamEntry> = vec![BeamEntry {
            node_idx: 0,
            enc_start: root_start,
            enc_len: root_len,
        }];
        let mut candidates: Vec<Candidate> = Vec::new();
        let mut states = 1u64;
        let mut s = start.clone();
        let pw = self.search.progress_weight.max(1);

        while !frontier.is_empty() {
            candidates.clear();
            next_arena.clear();
            let mut won: Option<(u32, Move)> = None;
            let mut hit_budget = false;

            for entry in &frontier {
                if self.stop.should_stop(states) {
                    return SolveResult {
                        outcome: Outcome::GaveUp,
                        states,
                    };
                }
                let es = entry.enc_start as usize;
                let el = entry.enc_len as usize;
                decode_into(&cur_arena[es..es + el], &mut s);
                self.forget_all();
                let parent_idx = entry.node_idx;
                self.visit_children(&mut s, |ctx, st, mv, need| {
                    let hash = ctx.hash(st);
                    if !ctx.seen.insert(hash) {
                        return false;
                    }
                    states += 1;
                    if ctx.g.is_won(st) {
                        won = Some((parent_idx, mv));
                        return true;
                    }
                    let h = ctx.heuristic_with_need(st, need);
                    let c_start = next_arena.len() as u32;
                    encode_into(st, &mut next_arena);
                    let c_len = (next_arena.len() as u32 - c_start) as u16;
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
                        enc_start: c_start,
                        enc_len: c_len,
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

            if let Some((parent_idx, mv)) = won {
                let mut line = vec![mv];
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
                let node_idx = tree.len() as u32;
                tree.push(TreeNode {
                    parent: c.parent,
                    mv: c.mv,
                });
                let dst_start = cur_arena.len() as u32;
                let src = c.enc_start as usize..(c.enc_start as usize + c.enc_len as usize);
                cur_arena.extend_from_slice(&next_arena[src]);
                frontier.push(BeamEntry {
                    node_idx,
                    enc_start: dst_start,
                    enc_len: c.enc_len,
                });
            }
        }
        SolveResult {
            outcome: Outcome::GaveUp,
            states,
        }
    }
}

/// Compact position encoding: per pile, its length then its cards; then the counters.
pub(super) fn encode_into(s: &State, v: &mut Vec<u8>) {
    for p in &s.piles {
        v.push(p.len() as u8);
        v.extend(p.iter().map(|c| c.to_byte()));
    }
    v.extend_from_slice(&s.redeals_used.to_le_bytes());
    v.push(s.base_rank.unwrap_or(0));
    v.extend_from_slice(&s.aux[0].to_le_bytes());
    v.extend_from_slice(&s.aux[1].to_le_bytes());
}

pub(super) fn encode(s: &State) -> Box<[u8]> {
    let n: usize = s.piles.iter().map(|p| p.len() + 1).sum();
    let mut v = Vec::with_capacity(n + 9);
    encode_into(s, &mut v);
    v.into_boxed_slice()
}

pub(super) fn decode_into(b: &[u8], s: &mut State) {
    let mut i = 0;
    for p in &mut s.piles {
        let n = b[i] as usize;
        i += 1;
        p.clear();
        p.extend(b[i..i + n].iter().map(|&x| card_from_byte(x)));
        i += n;
    }
    s.redeals_used = u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    s.base_rank = if b[i + 4] == 0 { None } else { Some(b[i + 4]) };
    s.aux = [
        i16::from_le_bytes([b[i + 5], b[i + 6]]),
        i16::from_le_bytes([b[i + 7], b[i + 8]]),
    ];
    // `seed` never changes during play, so it isn't encoded; `s` keeps the start's.
}

fn card_from_byte(x: u8) -> Card {
    let c = Card::from_face(x & 0x3f);
    if x & 0x80 != 0 {
        c.down()
    } else {
        c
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

    let mut nodes: Vec<Box<[u8]>> = Vec::with_capacity(PLAYOUT_BUDGET as usize);
    let mut heap: BinaryHeap<Reverse<(u32, u32)>> =
        BinaryHeap::with_capacity(PLAYOUT_BUDGET as usize);
    let mut work = start.clone();

    for _ in 0..count {
        if stop.is_stopped_now() {
            break;
        }
        let mut s = start.clone();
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
        nodes.clear();
        heap.clear();

        let root = ctx.hash(&s);
        ctx.seen.insert(root);
        nodes.push(encode(&s));
        heap.push(Reverse((0, 0)));

        let mut expanded = 0u64;
        let mut won_this = false;
        while let Some(Reverse((_, id))) = heap.pop() {
            if expanded >= PLAYOUT_BUDGET || stop.is_stopped_now() {
                break;
            }
            expanded += 1;
            decode_into(&nodes[id as usize], &mut work);
            ctx.forget_all();
            ctx.visit_children(&mut work, |c, st, _mv, need| {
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
                let nid = nodes.len() as u32;
                nodes.push(encode(st));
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
