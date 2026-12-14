use crate::game::{Game, Move, State};

use super::best_first::BoardArena;
use super::hash::BuildU128;
use super::{Ctx, SolveOptions, Stop};

/// Remove detours from a winning line: wherever one move from position i reaches the exact
/// position at some later j, skip from i to j. Repeats until nothing changes.
pub fn shorten(game: &Game, start: &State, moves: &[Move]) -> Vec<Move> {
    let mut line = moves.to_vec();
    let mut ctx = Ctx::new(
        game,
        &SolveOptions {
            autoplay: false,
            ..SolveOptions::default()
        },
        Stop::none(),
    );
    let mut arena = BoardArena::new(game.num_piles());
    let mut index: std::collections::HashMap<u128, usize, BuildU128> =
        std::collections::HashMap::with_capacity_and_hasher(line.len() + 1, BuildU128);
    loop {
        // Exact positions along the line, indexed by 128-bit state hash for fast lookup and
        // verified by exact comparison on hit.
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
        let mut out = Vec::with_capacity(line.len());
        let mut s = start.clone();
        ctx.forget_all();
        let mut i = 0;
        while i < line.len() {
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
