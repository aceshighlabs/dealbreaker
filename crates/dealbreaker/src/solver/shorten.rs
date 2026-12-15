use std::collections::{HashMap, HashSet};

use crate::game::{Game, Move, State};

use super::best_first::BoardArena;
use super::hash::BuildU128;
use super::{Ctx, SolveOptions, Stop};

const BFS_MAX_DEPTH: u16 = 16;
const BFS_ANCHOR_BUDGET: usize = 192;
const BFS_TOTAL_BUDGET: usize = 50_000;
const BFS_TARGET_ANCHORS_PER_PASS: usize = 300;

/// Build exact state snapshots `s[0..=line.len()]` and map each state hash to its furthest index.
fn index_line(
    ctx: &mut Ctx<'_, '_>,
    start: &State,
    line: &[Move],
    arena: &mut BoardArena,
    index: &mut HashMap<u128, usize, BuildU128>,
) {
    let mut s = start.clone();
    ctx.forget_all();
    arena.clear();
    index.clear();
    arena.push_state(&s);
    index.insert(ctx.hash(&s), 0);
    for (i, &m) in line.iter().enumerate() {
        let mark = ctx.play(&mut s, m);
        ctx.journal.truncate(mark);
        arena.push_state(&s);
        index.insert(ctx.hash(&s), i + 1);
    }
}

/// Fast 0-move (exact cycle) + 1-step greedy shortcut pass. Repeats until fixpoint.
fn shorten_one_step(
    ctx: &mut Ctx<'_, '_>,
    start: &State,
    mut line: Vec<Move>,
    arena: &mut BoardArena,
    index: &mut HashMap<u128, usize, BuildU128>,
) -> Vec<Move> {
    loop {
        index_line(ctx, start, &line, arena, index);
        let mut out = Vec::with_capacity(line.len());
        let mut s = start.clone();
        ctx.forget_all();
        let mut i = 0;
        while i < line.len() {
            // 0-move loop elimination: if the current state reappears later, skip directly to it.
            let cur_h = ctx.hash(&s);
            if let Some(&k) = index.get(&cur_h) {
                if k > i && arena.eq_state(k as u32, &s) {
                    i = k;
                    continue;
                }
            }
            let mut best: Option<(usize, Move, Option<Move>)> = None;
            ctx.visit_children(&mut s, |c, st, m, fu, _| {
                let h = c.hash(st);
                if let Some(&k) = index.get(&h) {
                    let step_len = if fu.is_some() { 2 } else { 1 };
                    if k > i + step_len
                        && best.is_none_or(|(b, _, _)| k > b)
                        && arena.eq_state(k as u32, st)
                    {
                        best = Some((k, m, fu));
                    }
                }
                false
            });
            let (next, m, fu) = best.unwrap_or((i + 1, line[i], None));
            let mark = ctx.play(&mut s, m);
            if let Some(m2) = fu {
                ctx.play(&mut s, m2);
            }
            ctx.journal.truncate(mark);
            out.push(m);
            if let Some(m2) = fu {
                out.push(m2);
            }
            i = next;
        }
        if out.len() == line.len() {
            return out;
        }
        line = out;
    }
}

struct BfsNode {
    parent: u32,
    mv: Move,
    depth: u16,
    snap: u32,
}

/// Bounded BFS from `start_state` (at line index `anchor`) looking for any multi-step bridge
/// `anchor -> k` with `k > anchor + bridge_len` that maximizes net moves saved.
#[allow(clippy::too_many_arguments)]
fn find_bfs_bridge(
    ctx: &mut Ctx<'_, '_>,
    start_state: &State,
    anchor: usize,
    line_arena: &BoardArena,
    index: &HashMap<u128, usize, BuildU128>,
    bfs_arena: &mut BoardArena,
    bfs_nodes: &mut Vec<BfsNode>,
    bfs_seen: &mut HashSet<u128, BuildU128>,
    work: &mut State,
    budget: usize,
) -> (Option<(usize, Vec<Move>)>, usize) {
    bfs_arena.clear();
    bfs_nodes.clear();
    bfs_seen.clear();

    work.clone_from(start_state);
    ctx.forget_all();
    let root_h = ctx.hash(work);
    bfs_seen.insert(root_h);
    let root_snap = bfs_arena.push_state(work);
    bfs_nodes.push(BfsNode {
        parent: u32::MAX,
        mv: Move::new(crate::game::Action::Deal),
        depth: 0,
        snap: root_snap,
    });

    // Best bridge found: (gain, target_k, parent_node_idx, final_mv, follow_up).
    let mut best: Option<(usize, usize, u32, Move, Option<Move>)> = None;
    let mut head = 0usize;
    let mut visited = 0usize;

    while head < bfs_nodes.len() && visited < budget * 4 {
        if ctx.stop.should_stop(visited as u64) {
            break;
        }
        let snap = bfs_nodes[head].snap;
        let depth = bfs_nodes[head].depth;
        if snap == u32::MAX || depth >= BFS_MAX_DEPTH {
            head += 1;
            continue;
        }
        bfs_arena.restore_into(snap, work);
        ctx.forget_all();
        let cur_idx = head as u32;
        head += 1;

        ctx.visit_children(work, |c, st, mv, fu, _| {
            visited += 1;
            let step_len: u16 = if fu.is_some() { 2 } else { 1 };
            let next_depth = depth + step_len;
            let h = c.hash(st);

            if let Some(&k) = index.get(&h) {
                let min_target = anchor + next_depth as usize;
                if k > min_target && line_arena.eq_state(k as u32, st) {
                    let gain = k - min_target;
                    if best.is_none_or(|(bg, bk, _, _, _)| gain > bg || (gain == bg && k > bk)) {
                        best = Some((gain, k, cur_idx, mv, fu));
                    }
                }
            }

            if next_depth < BFS_MAX_DEPTH && bfs_nodes.len() < budget && bfs_seen.insert(h) {
                let child_snap = bfs_arena.push_state(st);
                let (parent_id, final_mv) = if let Some(mv2) = fu {
                    let mid = bfs_nodes.len() as u32;
                    bfs_nodes.push(BfsNode {
                        parent: cur_idx,
                        mv,
                        depth: depth + 1,
                        snap: u32::MAX,
                    });
                    (mid, mv2)
                } else {
                    (cur_idx, mv)
                };
                bfs_nodes.push(BfsNode {
                    parent: parent_id,
                    mv: final_mv,
                    depth: next_depth,
                    snap: child_snap,
                });
            }
            false
        });
    }

    let found = best.map(|(_, k, mut at, mv, fu)| {
        let mut bridge = Vec::new();
        if let Some(m2) = fu {
            bridge.push(m2);
        }
        bridge.push(mv);
        while at != 0 {
            bridge.push(bfs_nodes[at as usize].mv);
            at = bfs_nodes[at as usize].parent;
        }
        bridge.reverse();
        (k, bridge)
    });
    (found, visited.max(1))
}

/// Remove detours from a winning line: first collapses 0-move exact cycles and 1-move shortcuts
/// to fixpoint, then runs budgeted multi-step BFS bridging along the line to collapse deeper
/// detours (e.g. 2..16-move bridges across arbitrary plateaus) while preserving exact legality.
pub fn shorten(game: &Game, start: &State, moves: &[Move]) -> Vec<Move> {
    shorten_with_stop(game, start, moves, Stop::none())
}

pub(crate) fn shorten_with_stop(
    game: &Game,
    start: &State,
    moves: &[Move],
    stop: Stop<'_>,
) -> Vec<Move> {
    if moves.len() <= 1 || stop.is_stopped_now() {
        return moves.to_vec();
    }
    let mut ctx = Ctx::new(
        game,
        &SolveOptions {
            autoplay: false,
            ..SolveOptions::default()
        },
        stop,
    );
    ctx.use_prefix = false;

    let mut arena = BoardArena::new(game.num_piles());
    let mut index: HashMap<u128, usize, BuildU128> =
        HashMap::with_capacity_and_hasher(moves.len() + 1, BuildU128);

    let mut line = shorten_one_step(&mut ctx, start, moves.to_vec(), &mut arena, &mut index);
    if line.len() <= 2 || ctx.stop.is_stopped_now() {
        return line;
    }

    let mut bfs_arena = BoardArena::new(game.num_piles());
    let mut bfs_nodes: Vec<BfsNode> = Vec::with_capacity(BFS_ANCHOR_BUDGET + 2);
    let mut bfs_seen: HashSet<u128, BuildU128> =
        HashSet::with_capacity_and_hasher(BFS_ANCHOR_BUDGET * 2, BuildU128);
    let mut work = start.clone();
    let mut remaining_budget = BFS_TOTAL_BUDGET;

    while remaining_budget > 0 && line.len() > 2 && !ctx.stop.is_stopped_now() {
        index_line(&mut ctx, start, &line, &mut arena, &mut index);
        let stride = (line.len() / BFS_TARGET_ANCHORS_PER_PASS).max(1);
        let mut out = Vec::with_capacity(line.len());
        let mut s = start.clone();
        ctx.forget_all();
        let mut i = 0usize;
        let mut next_anchor = 0usize;

        while i < line.len() {
            if i >= next_anchor
                && i + 3 <= line.len()
                && remaining_budget > 0
                && !ctx.stop.is_stopped_now()
            {
                let anchor_budget = BFS_ANCHOR_BUDGET.min(remaining_budget);
                let (bridge, spent) = find_bfs_bridge(
                    &mut ctx,
                    &s,
                    i,
                    &arena,
                    &index,
                    &mut bfs_arena,
                    &mut bfs_nodes,
                    &mut bfs_seen,
                    &mut work,
                    anchor_budget,
                );
                remaining_budget = remaining_budget.saturating_sub(spent);
                if let Some((k, bridge_moves)) = bridge {
                    ctx.forget_all();
                    for &m in &bridge_moves {
                        let mark = ctx.play(&mut s, m);
                        ctx.journal.truncate(mark);
                        out.push(m);
                    }
                    i = k;
                    next_anchor = i;
                    continue;
                }
                next_anchor = i + stride;
            }
            ctx.forget_all();
            let mark = ctx.play(&mut s, line[i]);
            ctx.journal.truncate(mark);
            out.push(line[i]);
            i += 1;
        }

        if out.len() == line.len() {
            break;
        }
        line = shorten_one_step(&mut ctx, start, out, &mut arena, &mut index);
    }

    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Action;
    use crate::presets;
    use crate::solver::{solve, Outcome};

    #[test]
    fn shorten_collapses_multi_step_detour() {
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal(1);
        let tab0 = fc
            .groups
            .iter()
            .find(|g| g.name == "tableau")
            .unwrap()
            .start;
        let tab1 = tab0 + 1;
        let cell0 = fc.groups.iter().find(|g| g.name == "cell").unwrap().start;
        let cell1 = cell0 + 1;
        let cell2 = cell0 + 2;
        let cell3 = cell0 + 3;

        // 4-move detour that places tab0's top card in cell1 and tab1's top card in cell3,
        // bouncing each through an intermediate cell. No single move jumps from start to after-4,
        // but a 2-move bridge (tab0->cell1, tab1->cell3) reaches the exact same state.
        let detour = [
            Move::new(Action::Transfer {
                from: tab0,
                to: cell0,
                count: 1,
            }),
            Move::new(Action::Transfer {
                from: cell0,
                to: cell1,
                count: 1,
            }),
            Move::new(Action::Transfer {
                from: tab1,
                to: cell2,
                count: 1,
            }),
            Move::new(Action::Transfer {
                from: cell2,
                to: cell3,
                count: 1,
            }),
        ];
        let mut after = deal.clone();
        for &m in &detour {
            fc.play(&mut after, m).unwrap();
        }
        let r = solve(&fc, &after, &SolveOptions::default().max_states(200_000));
        let Outcome::Solved(rest) = r.outcome else {
            panic!("expected FreeCell seed 1 after 2 cell moves to solve");
        };

        let mut line = detour.to_vec();
        line.extend_from_slice(&rest);

        // Verify 1-step shortening alone leaves at least the 2-step bridge gap,
        // while full shorten collapses the 4-move prefix into <= 2 moves.
        let shortened = shorten(&fc, &deal, &line);
        assert!(
            shortened.len() <= rest.len() + 2,
            "expected 4-move prefix to collapse to <= 2 moves: line={}, rest={}, shortened={}",
            line.len(),
            rest.len(),
            shortened.len()
        );
        let mut replay = deal;
        for &m in &shortened {
            fc.play(&mut replay, m).unwrap();
        }
        assert!(fc.is_won(&replay));
    }
}
