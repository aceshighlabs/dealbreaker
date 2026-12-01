use std::sync::atomic::AtomicBool;

use crate::game::{Action, Game, Move, State};

use super::hash::BuildU128;
use super::{Ctx, Outcome, SolveOptions, SolveResult, Stop, Strategy};

/// Result of [`maximize`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct MaxResult {
    /// The best final score found. 0 if the game isn't scored.
    pub score: u32,
    /// A line of play that ends with that score.
    pub moves: Vec<Move>,
    /// Every line was searched or ruled out by a bound: no line scores more.
    pub proven: bool,
    /// Positions searched (a position searched again with more freedom counts again).
    pub states: u64,
}

/// Find the line of play that ends the game (no moves left) with the most points.
///
/// Every position gets an upper bound on the points still in reach, and the search drops any
/// line whose bound falls short. It starts from one greedy line, then runs depth-first branch
/// and bound with limited discrepancy: lines may stray from the best-bound move by a total
/// that doubles each round, so lines near the bound's favourite are tried first.
/// `Strategy::DepthFirst` instead runs one depth-first branch and bound. Either way, the
/// search stops at `max_states` positions and `proven` says whether it finished. `autoplay`
/// is ignored.
pub fn maximize(game: &Game, start: &State, opts: &SolveOptions) -> MaxResult {
    maximize_inner(game, start, opts, Stop::new(opts, None, None))
}

/// Like [`maximize`], stopping early with `proven: false` if `cancel` becomes `true`.
pub fn maximize_with_cancel(
    game: &Game,
    start: &State,
    opts: &SolveOptions,
    cancel: &AtomicBool,
) -> MaxResult {
    maximize_inner(game, start, opts, Stop::new(opts, Some(cancel), None))
}

/// Like [`maximize`], using an optional cooperative clock hook (`now_ms`) to enforce `timeout_ms`.
#[doc(hidden)]
pub fn maximize_with_clock(
    game: &Game,
    start: &State,
    opts: &SolveOptions,
    cancel: Option<&AtomicBool>,
    now_ms: Option<&dyn Fn() -> u64>,
) -> MaxResult {
    maximize_inner(game, start, opts, Stop::new(opts, cancel, now_ms))
}

fn maximize_inner(game: &Game, start: &State, opts: &SolveOptions, stop: Stop<'_>) -> MaxResult {
    if game.score.is_none() {
        return MaxResult {
            score: 0,
            moves: Vec::new(),
            proven: true,
            states: 0,
        };
    }
    let budget = opts.max_states;
    let mut ctx = Ctx::new(game, opts, stop);
    let (mut lo, mut line) = ctx.greedy(start);
    if stop.is_stopped_now() {
        return MaxResult {
            score: lo,
            moves: line,
            proven: false,
            states: 0,
        };
    }
    if opts.strategy == Strategy::DepthFirst {
        let p = ctx.bounded_dfs(start, lo.saturating_add(1), u32::MAX, budget, false);
        let (score, moves) = p.found.unwrap_or((lo, line));
        return MaxResult {
            score,
            moves,
            proven: p.complete,
            states: p.states,
        };
    }
    // Limited discrepancy search: branch and bound that may stray from the best-bound move
    // by a growing total, so lines close to the bound's favourite are tried first.
    let mut states = 0u64;
    let mut proven = false;
    let mut slack = 1u32;
    while states < budget && !stop.is_stopped_now() {
        ctx.journal.clear();
        ctx.forget_all();
        let p = ctx.bounded_dfs(start, lo.saturating_add(1), slack, budget - states, false);
        states += p.states;
        if let Some((v, m)) = p.found {
            lo = v;
            line = m;
        }
        if p.complete {
            proven = true;
            break;
        }
        slack = slack.saturating_mul(2);
    }
    MaxResult {
        score: lo,
        moves: line,
        proven,
        states,
    }
}

/// Search for a position scoring at least `target`: the limited discrepancy search of
/// [`maximize`], stopping at the first win. Positions whose bound falls short are dead.
pub(super) fn reach_score(
    game: &Game,
    start: &State,
    target: u32,
    opts: &SolveOptions,
    stop: Stop<'_>,
) -> SolveResult {
    let budget = opts.max_states;
    let mut states = 0u64;
    let mut slack = if opts.strategy == Strategy::DepthFirst {
        u32::MAX
    } else {
        0
    };
    let mut ctx = Ctx::new(game, opts, stop);
    loop {
        if stop.is_stopped_now() {
            return SolveResult {
                outcome: Outcome::GaveUp,
                states,
            };
        }
        ctx.journal.clear();
        ctx.forget_all();
        let p = ctx.bounded_dfs(start, target, slack, budget - states, true);
        states += p.states;
        if let Some((_, line)) = p.found {
            return SolveResult {
                outcome: Outcome::Solved(line),
                states,
            };
        }
        if p.complete {
            return SolveResult {
                outcome: Outcome::Unsolvable,
                states,
            };
        }
        if states >= budget || stop.is_stopped_now() {
            return SolveResult {
                outcome: Outcome::GaveUp,
                states,
            };
        }
        slack = slack.saturating_mul(2).max(1);
    }
}

/// How a bounded depth-first search ended.
struct Probe {
    found: Option<(u32, Vec<Move>)>,
    /// Every line was searched or ruled out.
    complete: bool,
    states: u64,
}

impl<'g, 'c> Ctx<'g, 'c> {
    /// Every next move with the bound on the score after it, best bound first. For
    /// [`maximize`].
    fn ranked(&mut self, s: &mut State) -> Vec<(Move, u32)> {
        let g = self.g;
        let Some(sc) = g.score.as_ref() else {
            return Vec::new();
        };
        let mut moves = std::mem::take(&mut self.scratch);
        moves.clear();
        g.gen_actions(s, None, &mut moves);
        if g.compress_talon {
            self.talon_moves(s, &mut moves);
        } else if g.can_deal(s) {
            moves.push(Move::new(Action::Deal));
        }
        self.drop_redundant(s, &mut moves);
        let mut out: Vec<(Move, u32)> = Vec::with_capacity(moves.len());
        for &mv in &moves {
            let mark = self.play(s, mv);
            out.push((mv, sc.bound(g, s)));
            self.unplay(s, mark);
        }
        self.scratch = moves;
        out.sort_by_key(|&(_, b)| std::cmp::Reverse(b));
        out
    }

    /// Talon compression: for each number of stock actions k, the moves that play the card the
    /// k-th action leaves on top of the waste.
    fn talon_moves(&mut self, s: &mut State, out: &mut Vec<Move>) {
        let g = self.g;
        let (Some(waste), Some(st)) = (g.waste, g.stock.as_ref()) else {
            return;
        };
        let mark = self.journal.len();
        let mut k: u16 = 0;
        let mut redeals_seen = 0u32;
        let mut buf = std::mem::take(&mut self.talon_buf);
        loop {
            if !g.can_deal(s) || k == u16::MAX {
                break;
            }
            let was_redeal = s.piles[st.pile as usize].is_empty();
            if was_redeal {
                redeals_seen += 1;
                // With unlimited redeals the talon cycles: after the second turn-over everything
                // repeats.
                if st.redeals == u32::MAX && redeals_seen >= 2 {
                    break;
                }
            }
            g.talon_step(s, &mut self.journal);
            k += 1;
            buf.clear();
            g.gen_actions(s, Some(waste), &mut buf);
            out.extend(buf.iter().map(|m| Move {
                talon: k,
                action: m.action,
            }));
        }
        self.talon_buf = buf;
        self.unplay(s, mark);
    }

    // ----- Branch and bound (scores) ---------------------------------------------------------

    /// Depth-first branch and bound for lines ending with at least `need` points, best bound
    /// first, dropping any position whose bound is below `need`; each line found raises `need`
    /// past its score. Taking a node's i-th best child spends i of `slack` (limited
    /// discrepancy search); `complete` is true only if the slack never cut anything off.
    /// With `to_win`, the search instead stops at the first position that wins (a score target
    /// reached at any point).
    fn bounded_dfs(
        &mut self,
        start: &State,
        mut need: u32,
        slack: u32,
        budget: u64,
        to_win: bool,
    ) -> Probe {
        if self.stop.is_stopped_now() {
            return Probe {
                found: None,
                complete: false,
                states: 0,
            };
        }
        let g = self.g;
        let Some(sc) = g.score.as_ref() else {
            return Probe {
                found: None,
                complete: true,
                states: 0,
            };
        };
        let mut s = start.clone();
        // Slack left when each position was last entered: enter again only with more.
        let mut seen: std::collections::HashMap<u128, u32, BuildU128> =
            std::collections::HashMap::with_hasher(BuildU128);
        let root = self.hash(&s);
        seen.insert(root, slack);
        let mut cut = false;
        let mut states = 1u64;
        let mut found: Option<(u32, Vec<Move>)> = None;
        if to_win && g.is_won(&s) {
            return Probe {
                found: Some((sc.score(&s), Vec::new())),
                complete: true,
                states,
            };
        }
        if sc.bound(g, &s) < need {
            return Probe {
                found,
                complete: true,
                states,
            };
        }
        struct Frame {
            kids: Vec<(Move, u32)>,
            next: usize,
            slack: u32,
        }
        let kids = self.ranked(&mut s);
        if kids.is_empty() {
            let v = sc.score(&s);
            return Probe {
                found: (v >= need).then(|| (v, Vec::new())),
                complete: true,
                states,
            };
        }
        let mut frames = vec![Frame {
            kids,
            next: 0,
            slack,
        }];
        let mut path: Vec<(Move, usize)> = Vec::new();
        while let Some(f) = frames.last_mut() {
            // Children come best bound first: once one falls short, the rest do too.
            let i = f.next as u32;
            if f.next == f.kids.len() || f.kids[f.next].1 < need || i > f.slack {
                if f.next < f.kids.len() && f.kids[f.next].1 >= need {
                    cut = true;
                }
                frames.pop();
                if let Some((_, mark)) = path.pop() {
                    self.unplay(&mut s, mark);
                }
                continue;
            }
            let left = f.slack - i;
            let mv = f.kids[f.next].0;
            f.next += 1;
            let mark = self.play(&mut s, mv);
            let h = self.hash(&s);
            if seen.get(&h).is_some_and(|&had| had >= left) {
                self.unplay(&mut s, mark);
                continue;
            }
            // Entering again with more slack is new work, so it counts.
            states += 1;
            seen.insert(h, left);
            path.push((mv, mark));
            if to_win && g.is_won(&s) {
                found = Some((sc.score(&s), path.iter().map(|&(m, _)| m).collect()));
                break;
            }
            let kids = self.ranked(&mut s);
            if kids.is_empty() {
                // The game is over here.
                let v = sc.score(&s);
                if v >= need {
                    found = Some((v, path.iter().map(|&(m, _)| m).collect()));
                    need = v + 1;
                }
                path.pop();
                self.unplay(&mut s, mark);
            } else {
                frames.push(Frame {
                    kids,
                    next: 0,
                    slack: left,
                });
            }
            if states >= budget || self.stop.should_stop(states) {
                return Probe {
                    found,
                    complete: false,
                    states,
                };
            }
        }
        Probe {
            found,
            complete: !cut,
            states,
        }
    }

    /// Follow the best-bound move until the game ends.
    fn greedy(&mut self, start: &State) -> (u32, Vec<Move>) {
        let g = self.g;
        let Some(sc) = g.score.as_ref() else {
            return (0, Vec::new());
        };
        let mut s = start.clone();
        let mut line = Vec::new();
        while let Some(&(mv, _)) = self.ranked(&mut s).first() {
            self.play(&mut s, mv);
            line.push(mv);
        }
        self.journal.clear();
        self.forget_all();
        (sc.score(&s), line)
    }
}
