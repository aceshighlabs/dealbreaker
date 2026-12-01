use crate::game::{Game, Move, State};

use super::best_first::{encode, encode_into};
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
    let mut buf = Vec::new();
    loop {
        // Exact positions along the line, indexed by 128-bit state hash for fast lookup and
        // verified by exact encoding on hit.
        let mut s = start.clone();
        ctx.forget_all();
        let mut encoded: Vec<Box<[u8]>> = Vec::with_capacity(line.len() + 1);
        let mut index: std::collections::HashMap<u128, usize, BuildU128> =
            std::collections::HashMap::with_capacity_and_hasher(line.len() + 1, BuildU128);
        encoded.push(encode(&s));
        index.insert(ctx.hash(&s), 0);
        for (i, &m) in line.iter().enumerate() {
            let mark = ctx.play(&mut s, m);
            ctx.journal.truncate(mark);
            encoded.push(encode(&s));
            index.insert(ctx.hash(&s), i + 1);
        }
        let mut out = Vec::with_capacity(line.len());
        let mut s = start.clone();
        ctx.forget_all();
        let mut i = 0;
        while i < line.len() {
            let mut best: Option<(usize, Move)> = None;
            ctx.visit_children(&mut s, |c, st, m, _| {
                let h = c.hash(st);
                if let Some(&k) = index.get(&h) {
                    if k > i + 1 && best.is_none_or(|(b, _)| k > b) {
                        buf.clear();
                        encode_into(st, &mut buf);
                        if buf.as_slice() == encoded[k].as_ref() {
                            best = Some((k, m));
                        }
                    }
                }
                false
            });
            let (next, m) = best.unwrap_or((i + 1, line[i]));
            let mark = ctx.play(&mut s, m);
            ctx.journal.truncate(mark);
            out.push(m);
            i = next;
        }
        if out.len() == line.len() {
            return out;
        }
        line = out;
    }
}
