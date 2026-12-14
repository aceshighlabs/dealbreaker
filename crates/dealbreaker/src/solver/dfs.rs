use crate::game::{Move, State};

use super::{Ctx, Outcome, SolveResult};

struct Child {
    mv: Move,
    hash: u128,
    score: u32,
    won: bool,
}

impl<'g, 'c> Ctx<'g, 'c> {
    /// Push unseen children of a position onto `out`, best heuristic score first.
    fn push_dfs_children(&mut self, s: &mut State, out: &mut Vec<Child>) {
        let start = out.len();
        self.visit_children(s, |ctx, st, mv, need| {
            let hash = ctx.hash(st);
            if ctx.seen.contains(&hash) {
                return false;
            }
            let won = ctx.g.is_won(st);
            let score = if won {
                0
            } else {
                (ctx.heuristic_with_need(st, need) << 8) | (mv.talon.min(255) as u32)
            };
            out.push(Child {
                mv,
                hash,
                score,
                won,
            });
            won
        });
        out[start..].sort_by_key(|c| c.score);
    }

    pub(super) fn dfs(&mut self, start: &State, budget: u64) -> SolveResult {
        if self.stop.is_stopped_now() {
            return SolveResult {
                outcome: Outcome::GaveUp,
                states: 0,
            };
        }
        let g = self.g;
        let mut s = start.clone();
        let mut states = 1u64;
        let root = self.hash(&s);
        self.seen.insert(root);
        if g.is_won(&s) {
            return SolveResult {
                outcome: Outcome::Solved(Vec::new()),
                states,
            };
        }
        if self.is_dead_end(&s) {
            return SolveResult {
                outcome: Outcome::Unsolvable,
                states,
            };
        }
        struct Frame {
            start: usize,
            end: usize,
            next: usize,
        }
        let mut kids_buf: Vec<Child> = Vec::new();
        self.push_dfs_children(&mut s, &mut kids_buf);
        let mut frames = vec![Frame {
            start: 0,
            end: kids_buf.len(),
            next: 0,
        }];
        let mut path: Vec<(Move, usize)> = Vec::new();
        while let Some(f) = frames.last_mut() {
            if f.next == f.end {
                let start = f.start;
                frames.pop();
                kids_buf.truncate(start);
                if let Some((_, mark)) = path.pop() {
                    self.unplay(&mut s, mark);
                }
                continue;
            }
            let c = &kids_buf[f.next];
            let (mv, hash, won) = (c.mv, c.hash, c.won);
            f.next += 1;
            if !self.seen.insert(hash) {
                continue;
            }
            let mark = self.play(&mut s, mv);
            states += 1;
            path.push((mv, mark));
            if won {
                return SolveResult {
                    outcome: Outcome::Solved(path.into_iter().map(|(m, _)| m).collect()),
                    states,
                };
            }
            if states >= budget || self.stop.should_stop(states) {
                return SolveResult {
                    outcome: Outcome::GaveUp,
                    states,
                };
            }
            let start = kids_buf.len();
            self.push_dfs_children(&mut s, &mut kids_buf);
            let end = kids_buf.len();
            frames.push(Frame {
                start,
                end,
                next: start,
            });
        }
        SolveResult {
            outcome: Outcome::Unsolvable,
            states,
        }
    }
}
