//! Search.
//!
//! Two strategies share one move generator:
//!
//! * **Depth-first** with a transposition table and heuristic move ordering. Little memory, finds
//!   a solution fast, and, given enough budget, proves a deal unsolvable by exhausting it.
//! * **Best-first** (weighted A*-style) over compactly encoded positions. More memory, usually
//!   shorter solutions, and steadier on games where depth-first wanders (Klondike, Spider).
//!
//! Both see every card, face down or not: they solve the deal, not the player's view of it.
//! See [`crate::hint()`] for advice that respects hidden cards.
//!
//! Positions are deduplicated by a 128-bit canonical hash: piles in interchangeable groups are
//! sorted first, so mirror-image positions are searched once.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::card::{Card, FACES};
use crate::game::{Action, Game, Move, Op, State};
use crate::rules::{BuildBy, PileKind, WinRule};

/// Search strategy.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Strategy {
    /// Depth-first, heuristic ordering. Can prove unsolvability.
    DepthFirst,
    /// Best-first by heuristic. Can also prove unsolvability, at a higher memory cost.
    BestFirst,
    /// Best-first for a share of the budget, then depth-first with the rest.
    #[default]
    Auto,
}

/// Search limits and knobs.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
#[non_exhaustive]
pub struct SolveOptions {
    pub strategy: Strategy,
    /// Stop after visiting this many distinct positions.
    pub max_states: u64,
    /// Stop after this many milliseconds of wall-clock time (native targets only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Play provably safe foundation moves automatically (when the rules allow it).
    pub autoplay: bool,
    /// Shorten winning lines by cutting out detours (default true).
    pub shorten: bool,
}

impl Default for SolveOptions {
    fn default() -> Self {
        SolveOptions {
            strategy: Strategy::Auto,
            max_states: 2_000_000,
            timeout_ms: None,
            autoplay: true,
            shorten: true,
        }
    }
}

impl SolveOptions {
    /// Stop after visiting `n` distinct positions.
    pub fn max_states(mut self, n: u64) -> Self {
        self.max_states = n;
        self
    }

    /// Stop after `ms` milliseconds of wall-clock time (native targets only).
    pub fn timeout_ms(mut self, ms: u64) -> Self {
        self.timeout_ms = Some(ms);
        self
    }

    /// Stop after wall-clock duration `d` (native targets only).
    pub fn max_duration(mut self, d: Duration) -> Self {
        self.timeout_ms = Some(d.as_millis().min(u64::MAX as u128) as u64);
        self
    }

    pub fn strategy(mut self, s: Strategy) -> Self {
        self.strategy = s;
        self
    }

    pub fn autoplay(mut self, on: bool) -> Self {
        self.autoplay = on;
        self
    }

    pub fn shorten(mut self, on: bool) -> Self {
        self.shorten = on;
        self
    }
}

/// How a search ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A winning line of play.
    Solved(Vec<Move>),
    /// Every reachable position was searched: there is no win.
    Unsolvable,
    /// The budget ran out first.
    GaveUp,
}

impl Outcome {
    pub fn is_solved(&self) -> bool {
        matches!(self, Outcome::Solved(_))
    }

    pub fn label(&self) -> &'static str {
        match self {
            Outcome::Solved(_) => "solved",
            Outcome::Unsolvable => "unsolvable",
            Outcome::GaveUp => "gave-up",
        }
    }
}

/// Result of [`solve`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SolveResult {
    pub outcome: Outcome,
    /// Distinct positions visited.
    pub states: u64,
}

/// Cooperative stop condition: an external cancel flag and/or a wall-clock deadline.
#[derive(Copy, Clone)]
struct Stop<'c> {
    cancel: Option<&'c AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    deadline: Option<std::time::Instant>,
}

impl<'c> Stop<'c> {
    fn new(opts: &SolveOptions, cancel: Option<&'c AtomicBool>) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let deadline = opts
            .timeout_ms
            .and_then(|ms| std::time::Instant::now().checked_add(Duration::from_millis(ms)));
        #[cfg(target_arch = "wasm32")]
        let _ = opts;
        Stop {
            cancel,
            #[cfg(not(target_arch = "wasm32"))]
            deadline,
        }
    }

    fn none() -> Self {
        Stop {
            cancel: None,
            #[cfg(not(target_arch = "wasm32"))]
            deadline: None,
        }
    }

    #[inline]
    fn is_stopped_now(&self) -> bool {
        let cancelled = self.cancel.is_some_and(|c| c.load(Ordering::Relaxed));
        #[cfg(not(target_arch = "wasm32"))]
        {
            cancelled
                || self
                    .deadline
                    .is_some_and(|d| std::time::Instant::now() >= d)
        }
        #[cfg(target_arch = "wasm32")]
        {
            cancelled
        }
    }

    /// Periodic check in hot loops (every 1,024 states) to avoid overhead.
    #[inline]
    fn should_stop(&self, states: u64) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let has_stop = self.cancel.is_some() || self.deadline.is_some();
        #[cfg(target_arch = "wasm32")]
        let has_stop = self.cancel.is_some();
        has_stop && (states & 1023) == 0 && self.is_stopped_now()
    }
}

/// Solve from a position.
pub fn solve(game: &Game, start: &State, opts: &SolveOptions) -> SolveResult {
    solve_inner(game, start, opts, Stop::new(opts, None))
}

/// Solve from a position, stopping early with [`Outcome::GaveUp`] if `cancel` becomes `true`.
///
/// The flag is checked periodically (every 1,024 visited states) and between search phases.
/// A cancelled search never reports [`Outcome::Unsolvable`].
pub fn solve_with_cancel(
    game: &Game,
    start: &State,
    opts: &SolveOptions,
    cancel: &AtomicBool,
) -> SolveResult {
    solve_inner(game, start, opts, Stop::new(opts, Some(cancel)))
}

fn solve_inner(game: &Game, start: &State, opts: &SolveOptions, stop: Stop<'_>) -> SolveResult {
    if stop.is_stopped_now() {
        return SolveResult {
            outcome: Outcome::GaveUp,
            states: 0,
        };
    }
    let mut r = search(game, start, opts, stop);
    if opts.shorten && !stop.is_stopped_now() {
        if let Outcome::Solved(moves) = &r.outcome {
            r.outcome = Outcome::Solved(shorten(game, start, moves));
        }
    }
    r
}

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
    maximize_inner(game, start, opts, Stop::new(opts, None))
}

/// Like [`maximize`], stopping early with `proven: false` if `cancel` becomes `true`.
pub fn maximize_with_cancel(
    game: &Game,
    start: &State,
    opts: &SolveOptions,
    cancel: &AtomicBool,
) -> MaxResult {
    maximize_inner(game, start, opts, Stop::new(opts, Some(cancel)))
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
        let mut ctx = Ctx::new(game, opts, stop);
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
fn reach_score(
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
    loop {
        if stop.is_stopped_now() {
            return SolveResult {
                outcome: Outcome::GaveUp,
                states,
            };
        }
        let mut ctx = Ctx::new(game, opts, stop);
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

/// Result of [`autocomplete`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct AutoComplete {
    /// Whether playing `steps` reaches a won position.
    pub completes_game: bool,
    /// Ordered steps to play (provably safe moves, or a full trivial foundation cascade).
    pub steps: Vec<crate::game::Step>,
}

/// Greedily collect all provably safe forced moves (e.g. safe foundation plays and safe single-card
/// removals) from `state`, without searching. Every returned step is legal in sequence and never
/// turns a winnable position into an unwinnable one.
pub fn safe_steps(game: &Game, state: &State) -> Vec<crate::game::Step> {
    let mut s = state.clone();
    let opts = SolveOptions {
        autoplay: true,
        ..SolveOptions::default()
    };
    let ctx = Ctx::new(game, &opts, Stop::none());
    let mut moves_buf = Vec::new();
    let mut out = Vec::new();
    let mut j = Vec::new();
    for _ in 0..512 {
        if game.is_won(&s) {
            break;
        }
        moves_buf.clear();
        game.gen_actions(&s, None, &mut moves_buf);
        let Some(mv) = ctx.forced(&s, &moves_buf) else {
            break;
        };
        if let Some(step) = game.steps(&s, &[mv]).into_iter().next() {
            out.push(step);
        }
        game.apply(&mut s, mv, &mut j);
        j.clear();
    }
    out
}

/// Detect whether `state` can be auto-completed trivially (without search) and return the steps to
/// animate.
///
/// First plays all provably safe moves (see [`safe_steps`]). If that already wins the game,
/// returns `completes_game: true`. Otherwise, for foundation-win games where all visible cards are
/// face-up and no stock/waste cards remain, checks whether an eager greedy foundation cascade
/// finishes the game; if so, returns the full winning cascade (`completes_game: true`). Otherwise
/// returns only the provably safe moves (`completes_game: false`).
pub fn autocomplete(game: &Game, state: &State) -> AutoComplete {
    let safe = safe_steps(game, state);
    let mut after_safe = state.clone();
    for st in &safe {
        if game.play_step(&mut after_safe, st).is_err() {
            break;
        }
    }
    if game.is_won(&after_safe) {
        return AutoComplete {
            completes_game: true,
            steps: safe,
        };
    }

    // Check if an eager foundation-only cascade finishes the game when all cards are exposed.
    if matches!(game.win, crate::game::Win::AllOnFoundations)
        && game.score.is_none()
        && game.jokers == 0
    {
        let all_exposed = game
            .groups
            .iter()
            .filter(|g| !g.hidden)
            .all(|g| match g.kind {
                PileKind::Stock | PileKind::Waste => {
                    g.piles().all(|p| after_safe.piles[p as usize].is_empty())
                }
                _ => g
                    .piles()
                    .all(|p| after_safe.piles[p as usize].iter().all(|c| c.is_face_up())),
            });
        if all_exposed {
            let mut s = after_safe;
            let mut opts = SolveOptions {
                autoplay: true,
                ..SolveOptions::default()
            };
            opts.shorten = false;
            let mut ctx = Ctx::new(game, &opts, Stop::none());
            ctx.fast = true;
            ctx.eager_autoplay = true;
            let mut extra = Vec::new();
            let mut moves_buf = Vec::new();
            let mut j = Vec::new();
            for _ in 0..512 {
                if game.is_won(&s) {
                    let mut all_steps = safe;
                    all_steps.extend(extra);
                    return AutoComplete {
                        completes_game: true,
                        steps: all_steps,
                    };
                }
                moves_buf.clear();
                game.gen_actions(&s, None, &mut moves_buf);
                let next_mv = ctx.forced(&s, &moves_buf).or_else(|| {
                    moves_buf.iter().copied().find(|m| {
                        matches!(
                            m.action,
                            Action::Transfer { to, count: 1, .. }
                                if game.pile_kind(to) == PileKind::Foundation
                        )
                    })
                });
                let Some(mv) = next_mv else {
                    break;
                };
                if let Some(step) = game.steps(&s, &[mv]).into_iter().next() {
                    extra.push(step);
                }
                game.apply(&mut s, mv, &mut j);
                j.clear();
            }
            if game.is_won(&s) {
                let mut all_steps = safe;
                all_steps.extend(extra);
                return AutoComplete {
                    completes_game: true,
                    steps: all_steps,
                };
            }
        }
    }

    AutoComplete {
        completes_game: false,
        steps: safe,
    }
}

/// Result of [`last_winnable`] and [`last_winnable_with_cancel`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct LastWinnable {
    /// Index in `0..=history.len()` of the latest winnable position (`0` = initial state,
    /// `history.len()` = current position), or `None` if even the initial state was not solved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    /// Number of steps to undo from the end of `history` to reach `index`, if found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_steps: Option<usize>,
    /// Total distinct positions visited across all solver probes.
    pub states: u64,
}

/// Find the most recent winnable position along `history` played from `initial`.
///
/// Uses binary search over `0..=history.len()` (since solvability is monotonically non-increasing
/// along a line of play), checking the current position first. Returns `Err(IllegalStep)` if any
/// step in `history` is illegal.
pub fn last_winnable(
    game: &Game,
    initial: &State,
    history: &[crate::game::Step],
    opts: &SolveOptions,
) -> Result<LastWinnable, crate::game::IllegalStep> {
    last_winnable_inner(game, initial, history, opts, None)
}

/// Like [`last_winnable`], stopping early if `cancel` becomes `true`.
pub fn last_winnable_with_cancel(
    game: &Game,
    initial: &State,
    history: &[crate::game::Step],
    opts: &SolveOptions,
    cancel: &AtomicBool,
) -> Result<LastWinnable, crate::game::IllegalStep> {
    last_winnable_inner(game, initial, history, opts, Some(cancel))
}

fn last_winnable_inner(
    game: &Game,
    initial: &State,
    history: &[crate::game::Step],
    opts: &SolveOptions,
    cancel: Option<&AtomicBool>,
) -> Result<LastWinnable, crate::game::IllegalStep> {
    let mut positions = Vec::with_capacity(history.len() + 1);
    let mut cur = initial.clone();
    positions.push(cur.clone());
    for step in history {
        game.play_step(&mut cur, step)?;
        positions.push(cur.clone());
    }

    let n = history.len();
    let check_opts = SolveOptions {
        shorten: false,
        ..opts.clone()
    };
    let mut total_states = 0u64;

    let mut is_winnable = |idx: usize| -> Option<bool> {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return None;
        }
        let r = match cancel {
            Some(c) => solve_with_cancel(game, &positions[idx], &check_opts, c),
            None => solve(game, &positions[idx], &check_opts),
        };
        total_states += r.states;
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) && !r.outcome.is_solved() {
            return None;
        }
        Some(r.outcome.is_solved())
    };

    // Fast path: check current position first.
    match is_winnable(n) {
        None => {
            return Ok(LastWinnable {
                index: None,
                undo_steps: None,
                states: total_states,
            })
        }
        Some(true) => {
            return Ok(LastWinnable {
                index: Some(n),
                undo_steps: Some(0),
                states: total_states,
            })
        }
        Some(false) => {}
    }
    if n == 0 {
        return Ok(LastWinnable {
            index: None,
            undo_steps: None,
            states: total_states,
        });
    }

    // Binary search for the highest winnable index in 0..n.
    let mut lo = 0usize;
    let mut hi = n; // exclusive upper bound (n is known not-solved)
    let mut best: Option<usize> = None;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        match is_winnable(mid) {
            None => break,
            Some(true) => {
                best = Some(mid);
                lo = mid + 1;
            }
            Some(false) => {
                hi = mid;
            }
        }
    }

    Ok(LastWinnable {
        index: best,
        undo_steps: best.map(|i| n - i),
        states: total_states,
    })
}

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

fn search(game: &Game, start: &State, opts: &SolveOptions, stop: Stop<'_>) -> SolveResult {
    if let (Some(target), Some(sc)) = (game.target_score(), game.score.as_ref()) {
        if !sc.is_unbounded() {
            return reach_score(game, start, target, opts, stop);
        }
    }
    let mut ctx = Ctx::new(game, opts, stop);
    match opts.strategy {
        Strategy::DepthFirst => ctx.dfs(start, opts.max_states),
        Strategy::BestFirst => ctx.best_first(start, opts.max_states, false, u64::MAX),
        Strategy::Auto => {
            // Fast phases prune moves that are rarely useful, to find a win fast. They can miss
            // wins, so only the final sound search can report unsolvable.
            // Phase 1: greedy best-first with default heuristic.
            let share = ctx.search.fast_share.min(100) as u64;
            let fast_budget = opts.max_states / 100 * share;
            let p1_budget = if fast_budget >= 4_000 {
                fast_budget * 2 / 5
            } else if fast_budget >= 2_000 {
                fast_budget * 3 / 5
            } else {
                fast_budget
            };
            ctx.fast = true;
            ctx.eager_autoplay = true;
            let stall_limit = if fast_budget >= 8_000 {
                (p1_budget / 3).max(4_000)
            } else {
                u64::MAX
            };
            let r1 = ctx.best_first(start, p1_budget, false, stall_limit);
            if r1.outcome.is_solved() {
                return r1;
            }
            let mut spent = r1.states;
            if stop.is_stopped_now() {
                return SolveResult {
                    outcome: Outcome::GaveUp,
                    states: spent,
                };
            }
            // Phase 2: adaptive beam search explores multiple lines in parallel by depth,
            // escaping greedy local minima that trap best-first in a single basin.
            if r1.outcome == Outcome::GaveUp && fast_budget >= 4_000 {
                let rem = fast_budget.saturating_sub(spent);
                let p2_budget = (rem / 2).min(rem);
                if p2_budget > 0 {
                    let mut ctx_beam = Ctx::new(game, opts, stop);
                    ctx_beam.fast = true;
                    ctx_beam.eager_autoplay = true;
                    let max_width = (p2_budget / 150).clamp(32, 160) as usize;
                    let rb = ctx_beam.beam_search(start, p2_budget, max_width);
                    spent += rb.states;
                    if rb.outcome.is_solved() {
                        return SolveResult {
                            outcome: rb.outcome,
                            states: spent,
                        };
                    }
                    if stop.is_stopped_now() {
                        return SolveResult {
                            outcome: Outcome::GaveUp,
                            states: spent,
                        };
                    }
                }
            }
            // Phase 3: weighted A* (2*h + depth) with standard dependents-checked autoplay,
            // catching deals that need to hold a card off a foundation or escape deep minima.
            if r1.outcome == Outcome::GaveUp && fast_budget > spent {
                let mut ctx2 = Ctx::new(game, opts, stop);
                ctx2.fast = true;
                let p3_budget = fast_budget.saturating_sub(spent);
                if p3_budget > 0 {
                    let r2 = ctx2.best_first(start, p3_budget, true, u64::MAX);
                    spent += r2.states;
                    if r2.outcome.is_solved() {
                        return SolveResult {
                            outcome: r2.outcome,
                            states: spent,
                        };
                    }
                    if stop.is_stopped_now() {
                        return SolveResult {
                            outcome: Outcome::GaveUp,
                            states: spent,
                        };
                    }
                }
            }
            let mut ctx3 = Ctx::new(game, opts, stop);
            let mut r3 = ctx3.dfs(start, opts.max_states.saturating_sub(spent));
            r3.states += spent;
            r3
        }
    }
}

struct Child {
    mv: Move,
    hash: u128,
    score: u32,
    won: bool,
}

struct Ctx<'g, 'c> {
    g: &'g Game,
    stop: Stop<'c>,
    autoplay: bool,
    seen: HashSet<u128, BuildU128>,
    journal: Vec<Op>,
    scratch: Vec<Move>,
    talon_buf: Vec<Move>,
    pile_hashes: Vec<u128>,
    pile_hash_valid: Vec<bool>,
    dirty_piles: Vec<u16>,
    all_dirty: bool,
    /// `prefix[p][i]`: running hash of pile p's bottom i cards, valid while those cards are
    /// unchanged. Used in DFS where play/unplay walks incrementally; best-first and beam search
    /// pop decoded states and hash piles directly in 8-card chunks instead.
    prefix: Vec<Vec<u128>>,
    use_prefix: bool,
    /// Scratch: how deep each pile was disturbed by the ops being accounted for.
    disturbed: Vec<u32>,
    touched: Vec<u16>,
    /// Precomputed per-pile heuristic metadata to avoid repeated rule/stock lookups in the hot loop.
    pile_heur: Vec<PileHeur>,
    /// True if the stock deals to a building tableau.
    stock_deals_to_building: bool,
    /// True if any foundation or reserve is gated on stock being empty.
    needs_empty_stock: bool,
    /// True if any foundation is gated on waste being empty.
    needs_empty_waste: bool,
    /// Finite stock redeal limit (`None` if no stock or unlimited redeals).
    stock_finite_redeals: Option<u32>,
    /// Foundation piles built in a fixed direction, for the "needed sooner" blocker term.
    ordered_foundations: Vec<u16>,
    /// True if any foundation requires complete same-suit runs (e.g. Spider, Black Widow).
    suit_complete_runs: bool,
    /// Effective heuristic weights (explicit rules override, or derived from game structure).
    search: crate::rules::SearchHints,
    /// Heuristic pruning (unsound): see `Strategy::Auto`.
    fast: bool,
    /// Eagerly autoplay any non-competing foundation play without waiting for dependents (unsound).
    eager_autoplay: bool,
    /// When true, heuristic terms ignore face-down cards (used by non-peeking playouts).
    visible_only: bool,
}

#[derive(Copy, Clone)]
struct PileHeur {
    kind: PileKind,
    builds: bool,
    suit_runs: bool,
    alt_color_runs: bool,
    is_dump: bool,
    is_free_cell_tab: bool,
    is_supply_tab: bool,
    check_valid_base: bool,
}

/// Derive search weights from the compiled game when the rules leave `search` at its default.
fn effective_search(g: &Game, ordered_foundations: &[u16]) -> crate::rules::SearchHints {
    if !g.rules().search.is_default() {
        return g.rules().search.clone();
    }
    let mut s = crate::rules::SearchHints::default();
    let has_complete_runs = g.pile_rules.iter().any(|r| r.complete_runs);
    let deals_to_tableau = g
        .stock
        .as_ref()
        .is_some_and(|st| st.target_kind == PileKind::Tableau);
    if has_complete_runs && deals_to_tableau {
        // Spider-like games: spend most of the budget in the fast best-first phase. With four
        // suits, disorder and face-down cards matter more; keep stock weight at least equal to
        // disorder weight so dealing a row isn't avoided indefinitely.
        s.fast_share = 90;
        if g.rules().pack.suits.len() >= 4 {
            s.disorder_weight = 3;
            s.down_weight = 5;
            s.stock_weight = 3;
        }
    } else if g.force_lower_of_suit {
        s.fast_share = 90;
    } else if !ordered_foundations.is_empty()
        && g.groups.iter().any(|gr| {
            gr.kind == PileKind::Tableau
                && g.pile_rules[gr.start as usize].moves == crate::rules::MoveUnit::Top
                && g.pile_rules[gr.start as usize].build.by != BuildBy::None
        })
    {
        // Single-card builders (Baker's Dozen, Forty Thieves, Numerica, etc.): burying a
        // card needed sooner by a foundation is the main trap.
        s.blocker_weight = 4;
    }
    if g.total_cards > 60 || g.score.as_ref().is_some_and(|sc| sc.is_unbounded()) {
        s.fast_share = s.fast_share.max(98);
    }
    s
}

impl<'g, 'c> Ctx<'g, 'c> {
    fn new(g: &'g Game, opts: &SolveOptions, stop: Stop<'c>) -> Ctx<'g, 'c> {
        let ordered_foundations: Vec<u16> = (0..g.num_piles() as u16)
            .filter(|&p| {
                let r = g.rule(p);
                let gi = g.pile_group[p as usize] as usize;
                g.pile_kind(p) == PileKind::Foundation
                    && !r.complete_runs
                    && (!g.groups[gi].rank_sequence.is_empty()
                        || (r.build.by != BuildBy::None
                            && matches!(
                                r.build.dir,
                                crate::rules::Dir::Up | crate::rules::Dir::Down
                            )))
            })
            .collect();
        let suit_complete_runs = g
            .pile_rules
            .iter()
            .any(|r| r.complete_runs && r.build.by == BuildBy::Suit);
        let search = effective_search(g, &ordered_foundations);
        let builds: Vec<bool> = g
            .pile_rules
            .iter()
            .map(|r| r.build.by != BuildBy::None)
            .collect();
        let stock_deals_to_building = g.stock.as_ref().is_some_and(|st| {
            st.target_kind == PileKind::Tableau
                && st.targets.first().is_some_and(|&tp| builds[tp as usize])
        });
        let needs_empty_stock = g.groups.iter().any(|gr| {
            (gr.kind == PileKind::Foundation && gr.accept_when_stock_empty)
                || (gr.kind == PileKind::Reserve && gr.moves_when_stock_empty)
        });
        let needs_empty_waste = g
            .groups
            .iter()
            .any(|gr| gr.kind == PileKind::Foundation && gr.accept_when_waste_empty);
        let stock_finite_redeals = g
            .stock
            .as_ref()
            .and_then(|st| (st.redeals != u32::MAX).then_some(st.redeals));
        let pile_heur: Vec<PileHeur> = (0..g.num_piles())
            .map(|p| {
                let gi = g.pile_group[p] as usize;
                let gr = &g.groups[gi];
                let pr = &g.pile_rules[p];
                let b = builds[p];
                PileHeur {
                    kind: gr.kind,
                    builds: b,
                    suit_runs: matches!(
                        pr.moves,
                        crate::rules::MoveUnit::SuitRun | crate::rules::MoveUnit::SuitRunOrSameRank
                    ) || suit_complete_runs,
                    alt_color_runs: pr.moves == crate::rules::MoveUnit::AltColorRun,
                    is_dump: pr.build.by == BuildBy::Any
                        && pr.build.dir == crate::rules::Dir::Any
                        && pr.build.blocked_ranks.is_empty(),
                    is_free_cell_tab: gr.kind == PileKind::Tableau
                        && !b
                        && pr.max_cards == 1
                        && gr.refill_from.is_empty(),
                    is_supply_tab: gr.kind == PileKind::Tableau
                        && !b
                        && g.stock.as_ref().is_some_and(|st| {
                            st.target as usize == gi && st.target_kind == PileKind::Tableau
                        }),
                    check_valid_base: gr.kind == PileKind::Tableau
                        && (gr.require_valid_base || gr.swap_bases.is_some())
                        && !matches!(g.win, crate::game::Win::AllFull(wgi) if wgi as usize == gi),
                }
            })
            .collect();
        Ctx {
            g,
            stop,
            autoplay: opts.autoplay && g.rules().safe_autoplay,
            seen: HashSet::with_hasher(BuildU128),
            journal: Vec::new(),
            scratch: Vec::new(),
            talon_buf: Vec::new(),
            pile_hashes: vec![0; g.num_piles()],
            pile_hash_valid: vec![false; g.num_piles()],
            dirty_piles: Vec::new(),
            all_dirty: true,
            prefix: vec![vec![PREFIX_SEED]; g.num_piles()],
            use_prefix: true,
            disturbed: vec![0; g.num_piles()],
            touched: Vec::new(),
            pile_heur,
            stock_deals_to_building,
            needs_empty_stock,
            needs_empty_waste,
            stock_finite_redeals,
            ordered_foundations,
            suit_complete_runs,
            search,
            fast: false,
            eager_autoplay: false,
            visible_only: false,
        }
    }

    // ----- Move generation for search --------------------------------------------------------

    /// Play a move, keeping the prefix hashes honest. Returns the undo mark.
    fn play(&mut self, s: &mut State, mv: Move) -> usize {
        let mark = self.journal.len();
        self.g.apply(s, mv, &mut self.journal);
        self.forget_range(s, mark);
        mark
    }

    /// Undo back to `mark`, keeping the prefix hashes honest.
    fn unplay(&mut self, s: &mut State, mark: usize) {
        self.record_disturbed(mark);
        self.g.undo_to(s, &mut self.journal, mark);
        self.apply_disturbed(s);
    }

    fn record_disturbed(&mut self, mark: usize) {
        let mut touch = |p: u16, n: u16| {
            let slot = &mut self.disturbed[p as usize];
            if *slot == 0 && n > 0 {
                self.touched.push(p);
            }
            *slot += n as u32;
        };
        for op in &self.journal[mark..] {
            match *op {
                Op::Shift { from, to, count }
                | Op::Turn {
                    from, to, count, ..
                } => {
                    touch(from, count);
                    touch(to, count);
                }
                Op::Pick { from, to, .. } => {
                    touch(from, u16::MAX);
                    touch(to, 1);
                }
                Op::Flip(p) => touch(p, 1),
                Op::Redeal | Op::SetBaseRank(_) | Op::SetLatch { .. } | Op::SetAux { .. } => {}
                Op::Swap { pile, .. } => touch(pile, u16::MAX),
                Op::SwapPiles(a, b) => {
                    touch(a, u16::MAX);
                    touch(b, u16::MAX);
                }
            }
        }
    }

    fn apply_disturbed(&mut self, s: &State) {
        for p in self.touched.drain(..) {
            let p_idx = p as usize;
            let d = std::mem::take(&mut self.disturbed[p_idx]) as usize;
            if self.use_prefix {
                let keep = s.piles[p_idx].len().saturating_sub(d) + 1;
                self.prefix[p_idx].truncate(keep.max(1));
            }
            if self.pile_hash_valid[p_idx] {
                self.pile_hash_valid[p_idx] = false;
                if !self.all_dirty {
                    self.dirty_piles.push(p);
                }
            }
        }
    }

    /// Invalidate prefix hashes above the depth `journal[mark..]` could have disturbed.
    fn forget_range(&mut self, s: &State, mark: usize) {
        self.record_disturbed(mark);
        self.apply_disturbed(s);
    }

    fn forget_all(&mut self) {
        if self.use_prefix {
            for v in &mut self.prefix {
                v.truncate(1);
            }
        }
        self.pile_hash_valid.fill(false);
        self.dirty_piles.clear();
        self.all_dirty = true;
    }

    #[inline]
    fn touches_foundation(&self, mv: Move) -> bool {
        match mv.action {
            Action::Transfer { from, to, .. } => {
                self.g.pile_kind(from) == PileKind::Foundation
                    || self.g.pile_kind(to) == PileKind::Foundation
            }
            Action::Deal => {
                self.g.redeal.is_some()
                    || self
                        .g
                        .stock
                        .as_ref()
                        .is_some_and(|st| st.target_kind == PileKind::Foundation)
            }
            Action::Pick { from, to, .. } => {
                self.g.pile_kind(from) == PileKind::Foundation
                    || self.g.pile_kind(to) == PileKind::Foundation
            }
            Action::Remove { .. } | Action::RemoveRange { .. } => false,
            Action::DealSecondary { to, .. } | Action::Extract { to, .. } => {
                self.g.pile_kind(to) == PileKind::Foundation
            }
        }
    }

    /// Visit every child of `s`, evaluating talon-compressed moves in place (one forward pass
    /// through the stock instead of replaying `k` deals per child). The callback is invoked
    /// while `s` is at the child state, and returns `true` to stop early.
    fn visit_children(
        &mut self,
        s: &mut State,
        mut on_child: impl FnMut(&mut Ctx<'g, 'c>, &State, Move, Option<&[u8; FACES]>) -> bool,
    ) {
        let g = self.g;
        let mut moves = std::mem::take(&mut self.scratch);
        moves.clear();
        let first_empty = g.compute_first_empty(s);
        g.gen_actions_with_empty(s, None, &first_empty, &mut moves);
        let forced = if let Some(m) = self.forced(s, &moves) {
            moves.clear();
            moves.push(m);
            true
        } else {
            if self.fast {
                moves.retain(|m| !self.pointless_split(s, *m));
            } else {
                self.prune_dominated(s, &mut moves);
            }
            if !g.compress_talon && g.can_deal(s) {
                moves.push(Move::new(Action::Deal));
            }
            false
        };
        self.drop_redundant(s, &mut moves);
        let target = match g.win {
            crate::game::Win::Score(t) => g.score.as_ref().map(|sc| (sc, t)),
            _ => None,
        };
        let parent_need = (!self.ordered_foundations.is_empty() && self.search.blocker_weight > 0)
            .then(|| self.need(s));
        let mut stop = false;
        for &mv in &moves {
            let mark = self.play(s, mv);
            if let Some((sc, t)) = target {
                if sc.bound(g, s) < t {
                    self.unplay(s, mark);
                    continue;
                }
            }
            let child_need = if parent_need.is_some() && self.touches_foundation(mv) {
                Some(self.need(s))
            } else {
                None
            };
            let need_ref = child_need.as_ref().or(parent_need.as_ref());
            stop = on_child(self, s, mv, need_ref);
            self.unplay(s, mark);
            if stop {
                break;
            }
        }
        self.scratch = moves;
        if stop || forced || !g.compress_talon {
            return;
        }
        // Walk the talon once in place, evaluating each playable waste card at its current depth k.
        let waste = g.waste.expect("compression needs a waste");
        let st = g.stock.as_ref().unwrap();
        let waste_accept_mask: Option<u64> = if g.simple_talon_filter {
            let wgi = g.pile_group[waste as usize] as usize;
            let mut mask = 0u64;
            for &to in &g.targets_for_group[wgi] {
                let tgi = g.pile_group[to as usize] as usize;
                let tg = &g.groups[tgi];
                let tr = g.rule(to);
                if tr.min_accept > 1 || tr.max_accept < 1 {
                    continue;
                }
                let dst = &s.piles[to as usize];
                if dst.is_empty() {
                    if tg.empty_accepts_from & (1u64 << wgi) != 0
                        && tr.empty_max_accept >= 1
                        && tr.max_cards >= 1
                    {
                        mask |= g.empty_set(to, s);
                    }
                } else if dst.len() < tr.max_cards as usize
                    && tg.accepts_from & (1u64 << wgi) != 0
                    && tr.non_empty_max_accept >= 1
                {
                    let top = *dst.last().unwrap();
                    if top.is_face_up() {
                        mask |= tr.fits[top.face() as usize];
                    }
                }
            }
            if mask == 0 {
                return;
            }
            Some(mask)
        } else {
            None
        };
        let talon_mark = self.journal.len();
        let mut last_forget_mark = talon_mark;
        let mut k: u16 = 0;
        let mut redeals_seen = 0u32;
        let mut seen_talon_faces = 0u64;
        let mut buf = std::mem::take(&mut self.talon_buf);
        loop {
            if !g.can_deal(s) || k == u16::MAX {
                break;
            }
            let was_redeal = s.piles[st.pile as usize].is_empty();
            if was_redeal {
                redeals_seen += 1;
                if st.redeals == u32::MAX && redeals_seen >= 2 {
                    break;
                }
            }
            g.talon_step(s, &mut self.journal);
            k += 1;
            let Some(&top_waste) = s.piles[waste as usize].last() else {
                continue;
            };
            if g.free_draw1_talon {
                let bit = 1u64 << top_waste.face();
                if seen_talon_faces & bit != 0 {
                    continue;
                }
                seen_talon_faces |= bit;
            }
            if let Some(mask) = waste_accept_mask {
                if (mask >> top_waste.face()) & 1 == 0 {
                    continue;
                }
            }
            self.forget_range(s, last_forget_mark);
            last_forget_mark = self.journal.len();
            buf.clear();
            if g.simple_settle {
                g.gen_actions_with_empty(s, Some(waste), &first_empty, &mut buf);
            } else {
                g.gen_actions(s, Some(waste), &mut buf);
            }
            let mut talon_forced = false;
            if st.only_when_empty
                || (g.free_draw1_talon && self.autoplay)
                || (self.fast && st.deal_count(s.redeals_used) == 1)
            {
                if let Some(m) = self.forced(s, &buf) {
                    buf.clear();
                    buf.push(m);
                    talon_forced = true;
                }
            }
            self.drop_redundant(s, &mut buf);
            for &m in &buf {
                let mv = Move {
                    talon: k,
                    action: m.action,
                };
                let act_mark = self.play(s, m);
                if let Some((sc, t)) = target {
                    if sc.bound(g, s) < t {
                        self.unplay(s, act_mark);
                        continue;
                    }
                }
                let child_need = if parent_need.is_some() && self.touches_foundation(m) {
                    Some(self.need(s))
                } else {
                    None
                };
                let need_ref = child_need.as_ref().or(parent_need.as_ref());
                stop = on_child(self, s, mv, need_ref);
                self.unplay(s, act_mark);
                if stop {
                    break;
                }
            }
            if stop || talon_forced {
                break;
            }
        }
        self.talon_buf = buf;
        self.unplay(s, talon_mark);
    }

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

    /// Drop moves that a symmetry makes equivalent to another (scored grids).
    fn drop_redundant(&self, s: &State, moves: &mut Vec<Move>) {
        let g = self.g;
        if let Some(sc) = g.score.as_ref().filter(|sc| sc.symmetric) {
            moves.retain(|m| match m.action {
                Action::Transfer { to, .. } => !sc.redundant(g, s, to),
                _ => true,
            });
        }
    }

    /// Every next move with the bound on the score after it, best bound first. For
    /// [`maximize`].
    fn ranked(&mut self, s: &mut State) -> Vec<(Move, u32)> {
        let g = self.g;
        let sc = g.score.as_ref().expect("scored game");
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
        let waste = g.waste.expect("compression needs a waste");
        let st = g.stock.as_ref().unwrap();
        let mark = self.journal.len();
        let mut k: u16 = 0;
        let mut redeals_seen = 0u32;
        let mut buf = Vec::new();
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
        self.unplay(s, mark);
    }

    /// Splitting a movable run onto another non-foundation pile, when the card it uncovers
    /// can't go to a foundation, rarely helps.
    fn pointless_split(&self, s: &State, m: Move) -> bool {
        let g = self.g;
        let Action::Transfer { from, to, count } = m.action else {
            return false;
        };
        if g.group_of(to).kind == PileKind::Foundation {
            return false;
        }
        // Pulling a card back off a foundation rarely helps when the goal is to fill foundations.
        if g.pile_kind(from) == PileKind::Foundation
            && matches!(g.win, crate::game::Win::AllOnFoundations)
        {
            return true;
        }
        let gr = g.rule(from);
        // Only a movable run can be split pointlessly: when only the top card can move,
        // peeling it off is the only way to move the card beneath.
        if !matches!(
            gr.moves,
            crate::rules::MoveUnit::Run
                | crate::rules::MoveUnit::SuitRun
                | crate::rules::MoveUnit::AnyFaceUp
                | crate::rules::MoveUnit::Supermove
                | crate::rules::MoveUnit::TopOrWhole
        ) {
            return false;
        }
        let pile = &s.piles[from as usize];
        let n = count as usize;
        if n >= pile.len() {
            return false;
        }
        let exposed = pile[pile.len() - n - 1];
        let bottom = pile[pile.len() - n];
        let suit_runs = gr.moves == crate::rules::MoveUnit::SuitRun || self.suit_complete_runs;
        let built = exposed.is_face_up()
            && (g.group_of(from).move_fits.is_empty() || g.movable(s, from) > n)
            && gr.fits[exposed.face() as usize] >> bottom.face() & 1 != 0
            && (!suit_runs || exposed.suit() == bottom.suit());
        if !built {
            return false;
        }
        !(0..g.num_piles() as u16)
            .filter(|&p| g.pile_kind(p) == PileKind::Foundation)
            .any(|p| match s.piles[p as usize].last() {
                None => g.empty_accepts(p, exposed, s),
                Some(t) => g.rule(p).fits[t.face() as usize] >> exposed.face() & 1 != 0,
            })
    }

    /// Sound dominance pruning for exact search (`self.fast == false`).
    ///
    /// Drops moves that are provably never needed in any minimal winning line:
    /// 1. **Safe worry-back**: pulling a card off an autoplay-safe foundation when every card on
    ///    that foundation already has all of its table dependents on foundations.
    /// 2. **Equivalent run-split**: splitting a built run between two non-empty piles of the same
    ///    symmetric unbounded `Run` group when the exposed card and destination top accept the
    ///    exact same cards (`fits[exposed] == fits[top_to]`) and the exposed card cannot go to a
    ///    foundation.
    fn prune_dominated(&self, s: &State, moves: &mut Vec<Move>) {
        let g = self.g;
        if g.hooks.is_some()
            || g.jokers > 0
            || g.score.is_some()
            || g.redeal.is_some()
            || !matches!(g.win, crate::game::Win::AllOnFoundations)
            || !g.removal.is_empty()
            || g.extract.is_some()
            || !g.pick_piles.is_empty()
        {
            return;
        }
        let mut on_found: Option<[u8; FACES]> = None;
        let base_ready = g.choose_base.is_none() || s.base_rank.is_some();
        moves.retain(|&m| {
            let Action::Transfer { from, to, count } = m.action else {
                return true;
            };
            // 1. Safe worry-back dominance.
            if self.autoplay
                && base_ready
                && g.pile_kind(from) == PileKind::Foundation
                && g.rule(from).autoplay
            {
                let tg = g.group_of(to);
                if tg.replace_on_drop.is_none()
                    && tg.swap_bases.is_none()
                    && tg.push_off_to.is_empty()
                    && !tg.empty_needs_first_full
                {
                    let counts = on_found.get_or_insert_with(|| self.foundation_counts(s));
                    let all_safe = s.piles[from as usize].iter().all(|c| {
                        g.dependents[c.face() as usize]
                            .iter()
                            .all(|&f| counts[f as usize] >= g.copies)
                    });
                    if all_safe {
                        return false;
                    }
                }
            }
            // 2. Equivalent run-split dominance.
            if !self.stock_deals_to_building {
                let fgi = g.pile_group[from as usize] as usize;
                let tgi = g.pile_group[to as usize] as usize;
                if fgi == tgi && g.is_group_symmetric(fgi, s) {
                    let fr = g.rule(from);
                    let fg = &g.groups[fgi];
                    if fr.moves == crate::rules::MoveUnit::Run
                        && fg.move_fits.is_empty()
                        && fg.simple_accept
                        && fr.max_cards == u16::MAX
                        && fr.max_accept == u16::MAX
                        && fr.empty_max_accept == u16::MAX
                        && fr.non_empty_max_accept == u16::MAX
                        && fr.min_accept <= 1
                        && g.targets_for_group[fgi].iter().all(|&p| {
                            g.pile_group[p as usize] as usize == fgi
                                || g.pile_kind(p) == PileKind::Foundation
                        })
                    {
                        let src = &s.piles[from as usize];
                        let dst = &s.piles[to as usize];
                        let n = count as usize;
                        if !dst.is_empty() && n < src.len() {
                            let exposed = src[src.len() - n - 1];
                            let bottom = src[src.len() - n];
                            let top_to = *dst.last().unwrap();
                            if exposed.is_face_up()
                                && top_to.is_face_up()
                                && (fr.fits[exposed.face() as usize] >> bottom.face()) & 1 != 0
                                && fr.fits[exposed.face() as usize]
                                    == fr.fits[top_to.face() as usize]
                            {
                                let can_found = (0..g.num_piles() as u16)
                                    .filter(|&p| g.pile_kind(p) == PileKind::Foundation)
                                    .any(|p| match s.piles[p as usize].last() {
                                        None => g.empty_accepts(p, exposed, s),
                                        Some(t) => {
                                            g.rule(p).fits[t.face() as usize] >> exposed.face() & 1
                                                != 0
                                        }
                                    });
                                if !can_found {
                                    return false;
                                }
                            }
                        }
                    }
                }
            }
            true
        });
    }

    /// A move that can be made without losing anything, if the rules allow finding one.
    fn forced(&self, s: &State, moves: &[Move]) -> Option<Move> {
        // A joker might want any card as somewhere to stand, so nothing is forced with jokers.
        if self.g.jokers > 0
            || (self.g.choose_base.is_some() && s.base_rank.is_none())
            || (!self.autoplay && !self.g.pile_rules.iter().any(|r| r.complete_runs))
        {
            return None;
        }
        let g = self.g;
        let mut on_found: Option<[u8; FACES]> = None;
        for &m in moves {
            match m.action {
                Action::Transfer { from, to, count } => {
                    let tg = g.rule(to);
                    if tg.complete_runs {
                        return Some(m);
                    }
                    let tgr = g.group_of(to);
                    let fast_found = self.fast
                        && g.pile_kind(to) == PileKind::Foundation
                        && count == 1
                        && g.score.is_none()
                        && (g.redeal.is_none() || tg.build.by == BuildBy::Suit)
                        && !tg.complete_runs
                        && !tg.competing_foundation
                        && (tg.autoplay
                            || tg.build.dir == crate::rules::Dir::Same
                            || (matches!(
                                tg.build.by,
                                BuildBy::Suit | BuildBy::Alternate | BuildBy::Any
                            ) && matches!(
                                tg.build.dir,
                                crate::rules::Dir::Up | crate::rules::Dir::Down
                            ) && !tgr.requires_prev_non_empty
                                && tgr.requires_same_index_non_empty.is_none()
                                && tgr.accept_when_same_index_empty.is_none()
                                && !tgr.accept_any_on_single
                                && tgr.empty_requires_same_index_non_empty.is_none()
                                && tgr.empty_match_suit_of.is_none()
                                && !tgr.requires_rank_on_prev
                                && !tgr.match_longest_rank
                                && !tgr.match_depth_suit
                                && tgr.requires_same_index_groups_non_empty.is_empty()
                                && tgr.flush_at_len.is_none()
                                && tgr.from_pile_map.is_none()
                                && tgr.from_pile_sets.is_none()
                                && !tg.wild_permissive
                                && tg.min_accept <= 1
                                && !tgr.accept_first_round_only
                                && tgr.min_accept_len.is_none()));
                    if !self.autoplay || count != 1 || (!tg.autoplay && !fast_found) {
                        continue;
                    }
                    // Emptying a pile that refills itself changes more than the foundation.
                    if s.piles[from as usize].len() == 1 && !g.group_of(from).refill_from.is_empty()
                    {
                        continue;
                    }
                    if fast_found
                        && (tg.build.dir == crate::rules::Dir::Same
                            || (self.eager_autoplay
                                && matches!(g.win, crate::game::Win::AllOnFoundations)))
                    {
                        return Some(m);
                    }
                    let card = *s.piles[from as usize].last().unwrap();
                    let counts = on_found.get_or_insert_with(|| self.foundation_counts(s));
                    // With multiple copies, autoplaying an earlier copy can consume the only
                    // foundation slot another copy on the table needs to uncover a buried card.
                    // It is still sound when every remaining copy has an open foundation slot,
                    // and the fast phase can always autoplay since it never proves unsolvability.
                    if g.copies > 1 && !self.fast {
                        let rem = g.copies - counts[card.face() as usize];
                        if rem > 1 {
                            let slots = g
                                .groups
                                .iter()
                                .filter(|gr| gr.kind == PileKind::Foundation)
                                .flat_map(|gr| gr.piles())
                                .filter(|&p| {
                                    let pr = g.rule(p);
                                    pr.autoplay
                                        && match s.piles[p as usize].last() {
                                            None => g.empty_accepts(p, card, s),
                                            Some(t) => {
                                                pr.fits[t.face() as usize] >> card.face() & 1 != 0
                                            }
                                        }
                                })
                                .count();
                            if slots < rem as usize {
                                continue;
                            }
                        }
                    }
                    let need_copies = if self.fast && g.copies > 1 {
                        1
                    } else {
                        g.copies
                    };
                    if g.dependents[card.face() as usize]
                        .iter()
                        .all(|&f| counts[f as usize] >= need_copies)
                    {
                        return Some(m);
                    }
                }
                // A card removed on its own that could never be part of a pair (Pyramid's
                // kings), or a lower-of-suit discard when nothing can build on the table:
                // removing it now loses nothing.
                Action::Remove { rule, n: 1, piles } if self.autoplay => {
                    if g.force_lower_of_suit {
                        return Some(m);
                    }
                    if let crate::rules::RemovalKind::PairsSum { total, .. } =
                        g.removal[rule as usize].kind
                    {
                        let r = s.piles[piles[0] as usize].last().unwrap().rank();
                        let partner = total.checked_sub(r).filter(|p| (1..=13).contains(p));
                        if partner.is_none_or(|p| g.rank_idx[p as usize] == 255) {
                            return Some(m);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn foundation_counts(&self, s: &State) -> [u8; FACES] {
        let mut c = [0u8; FACES];
        for gr in self
            .g
            .groups
            .iter()
            .filter(|gr| gr.kind == PileKind::Foundation)
        {
            for p in gr.piles() {
                for card in &s.piles[p as usize] {
                    c[card.face() as usize] += 1;
                }
            }
        }
        c
    }

    // ----- Heuristic -------------------------------------------------------------------------

    /// Lower is closer to a win. Not admissible; it orders the search.
    fn heuristic_with_need(&self, s: &State, need: Option<&[u8; FACES]>) -> u32 {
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
        let mut h = 0u32;
        match &g.rules().win {
            WinRule::AllOnFoundations => {
                h += pw * g.cards_to_home().saturating_sub(g.cards_home(s)) as u32;
            }
            _ => {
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
                    for (i, p) in g.groups[gi as usize].piles().enumerate() {
                        let ok = matches!(
                            s.piles[p as usize].as_slice(),
                            [c] if !c.is_joker()
                                && c.suit() == suits[i / n]
                                && c.rank() == ranks[i % n]
                        );
                        if !ok {
                            h += pw;
                        }
                    }
                }
                if let crate::game::Win::Rows(gi, len, _) = g.win {
                    let gr = &g.groups[gi as usize];
                    let cols = gr.columns.unwrap_or(gr.count);
                    let rows = gr.count / cols;
                    let win_fits = g
                        .row_win_fits
                        .as_ref()
                        .unwrap_or(&g.pile_rules[gr.start as usize].fits);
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
                    for &eg in empty {
                        for p in g.groups[eg as usize].piles() {
                            h += pw * s.piles[p as usize].len() as u32;
                        }
                    }
                    if let Some(pi) = pile {
                        let p = (g.groups[*group as usize].start + *pi) as usize;
                        let want = length.unwrap_or(g.total_cards) as usize;
                        h += pw * want.saturating_sub(s.piles[p].len()) as u32;
                    } else if *has_build {
                        let fits = g.row_win_fits.as_ref().unwrap();
                        let mut bad = 0u32;
                        for p in g.groups[*group as usize].piles() {
                            let cards = &s.piles[p as usize];
                            if cards.is_empty() {
                                continue;
                            }
                            if !cards[0].is_face_up() || !g.empty_accepts(p, cards[0], s) {
                                bad += 1;
                            }
                            for w in cards.windows(2) {
                                if !(w[0].is_face_up()
                                    && w[1].is_face_up()
                                    && fits[w[0].face() as usize] >> w[1].face() & 1 != 0)
                                {
                                    bad += 1;
                                }
                            }
                        }
                        h += pw * bad;
                    } else if let Some(want) = *length {
                        let want = want as usize;
                        for p in g.groups[*group as usize].piles() {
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
            }
        }
        for (p, pile) in s.piles.iter().enumerate() {
            let ph = self.pile_heur[p];
            if ph.kind == PileKind::Stock {
                if self.needs_empty_stock {
                    h += pw * pile.len() as u32;
                } else if self.stock_deals_to_building {
                    h += wt.stock_weight * pile.len() as u32;
                }
                continue;
            }
            if ph.kind == PileKind::Foundation {
                continue;
            }
            if pile.is_empty() {
                if ph.check_valid_base {
                    h += pw;
                }
                continue;
            }
            // Face-down cards are unknowns to dig out.
            let down = if !pile[0].is_face_up() {
                pile.iter().take_while(|c| !c.is_face_up()).count()
            } else {
                0
            };
            h += wt.down_weight * down as u32;
            if ph.kind == PileKind::Cell {
                h += wt.cell_weight * pile.len() as u32;
                continue;
            }
            if ph.kind == PileKind::Reserve {
                // Only penalize cards buried in a stacked reserve; single-card reserve slots
                // (e.g. a bouquet) are exposed and act like free cards.
                h += wt.down_weight * (pile.len() - 1) as u32;
            }
            if ph.kind == PileKind::Waste {
                if self.needs_empty_waste {
                    h += pw * pile.len() as u32;
                } else if self
                    .stock_finite_redeals
                    .is_some_and(|max_r| s.redeals_used >= max_r)
                {
                    // On the final pass through a waste talon, cards buried below the top of the
                    // waste can't come back around and must be dug out.
                    h += (pile.len() - 1) as u32;
                }
            }
            // Cards out of sequence in a building pile.
            if ph.is_free_cell_tab {
                // Non-refilling single-card tableau slots act as free cells.
                h += wt.cell_weight * pile.len() as u32;
            } else if ph.is_supply_tab {
                // Cards buried below the top of a non-building supply row must be dug out.
                h += wt.down_weight * (pile.len() - 1) as u32;
            }
            if ph.check_valid_base && !g.empty_accepts(p as u16, pile[0], s) {
                h += pw;
            }
            if ph.builds {
                if ph.kind == PileKind::Tableau {
                    h += wt.disorder_weight;
                }
                let pr = &g.pile_rules[p];
                for w in pile[down..].windows(2) {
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
                    &pile[down..]
                } else {
                    pile.as_slice()
                };
                if ph.is_dump {
                    let mut prev_n = u8::MAX;
                    for c in cards {
                        let n = need[c.face() as usize];
                        if n > soonest {
                            h += wt.blocker_weight + (n - soonest) as u32;
                        }
                        if n > prev_n {
                            h += wt.blocker_weight;
                        }
                        soonest = soonest.min(n);
                        prev_n = n;
                    }
                } else {
                    for c in cards {
                        let n = need[c.face() as usize];
                        if n > soonest {
                            h += wt.blocker_weight;
                        } else {
                            soonest = n;
                        }
                    }
                }
            }
        }
        // Penalize consuming finite redeals so best-first doesn't burn passes early.
        if let Some(st) = &g.stock {
            if st.redeals != u32::MAX && s.redeals_used > 0 {
                h += pw * 3 * s.redeals_used;
            }
        } else if let Some(rd) = &g.redeal {
            if rd.times != u32::MAX && s.redeals_used > 0 {
                h += pw * s.redeals_used;
            }
        }
        h
    }

    /// For each face, how many plays some foundation needs before it can take that card (255:
    /// none can).
    fn need(&self, s: &State) -> [u8; FACES] {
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

    // ----- Hashing ---------------------------------------------------------------------------

    #[inline]
    fn rehash_pile(&mut self, s: &State, i: usize) {
        let p = &s.piles[i];
        let ph = if p.is_empty() {
            EMPTY_PILE_HASH
        } else if self.g.pile_rules[i].sink && p.len() > 1 {
            // Only the top card and the count of a pile nothing leaves can matter.
            finish_prefix(prefix_step(PREFIX_SEED, p[p.len() - 1].to_byte()), p.len())
        } else if !self.use_prefix {
            hash_pile_fast(p)
        } else {
            let pre = &mut self.prefix[i];
            pre.truncate(p.len() + 1);
            while pre.len() <= p.len() {
                let h = prefix_step(*pre.last().unwrap(), p[pre.len() - 1].to_byte());
                pre.push(h);
            }
            finish_prefix(pre[p.len()], p.len())
        };
        self.pile_hashes[i] = ph;
        self.pile_hash_valid[i] = true;
    }

    fn hash(&mut self, s: &State) -> u128 {
        if self.all_dirty {
            for i in 0..s.piles.len() {
                if !self.pile_hash_valid[i] {
                    self.rehash_pile(s, i);
                }
            }
            self.all_dirty = false;
            self.dirty_piles.clear();
        } else if !self.dirty_piles.is_empty() {
            let mut dirty = std::mem::take(&mut self.dirty_piles);
            for &p in &dirty {
                let i = p as usize;
                if !self.pile_hash_valid[i] {
                    self.rehash_pile(s, i);
                }
            }
            dirty.clear();
            self.dirty_piles = dirty;
        }
        let g = self.g;
        let mut h = Hasher::new();
        for (gi, gr) in g.groups.iter().enumerate() {
            if g.free_draw1_talon && matches!(gr.kind, PileKind::Stock | PileKind::Waste) {
                continue;
            }
            let r = gr.start as usize..(gr.start + gr.count) as usize;
            if g.is_group_symmetric(gi, s) && gr.count > 1 {
                let mut sum = 0u128;
                for &ph in &self.pile_hashes[r] {
                    sum = sum.wrapping_add(ph);
                }
                h.write_u128(sum);
            } else if !gr.sym_classes.is_empty() {
                for cls in &gr.sym_classes {
                    if cls.len() > 1 {
                        let mut sum = 0u128;
                        for &p in cls {
                            sum = sum.wrapping_add(self.pile_hashes[p as usize]);
                        }
                        h.write_u128(sum);
                    } else {
                        h.write_u128(self.pile_hashes[cls[0] as usize]);
                    }
                }
            } else {
                for &ph in &self.pile_hashes[r] {
                    h.write_u128(ph);
                }
            }
            h.write_u128(0x5eed);
        }
        if g.free_draw1_talon {
            // Order and stock/waste split do not affect reachability: hash as a face multiset.
            let sp = g.stock.as_ref().unwrap().pile as usize;
            let wp = g.waste.unwrap() as usize;
            let mut sum = 0u128;
            for &c in s.piles[sp].iter().chain(s.piles[wp].iter()) {
                sum = sum.wrapping_add(prefix_step(PREFIX_SEED, c.face()));
            }
            h.write_u128(sum);
            h.write_u128((s.piles[sp].len() + s.piles[wp].len()) as u128);
        }
        h.write_u128(s.redeals_used as u128);
        h.write_u128(s.base_rank.unwrap_or(0) as u128);
        if self.g.uses_aux() {
            h.write_u128(((s.aux[0] as u16 as u128) << 16) | s.aux[1] as u16 as u128);
        }
        h.finish()
    }

    // ----- Depth-first -----------------------------------------------------------------------

    fn dfs(&mut self, start: &State, budget: u64) -> SolveResult {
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
        let sc = g.score.as_ref().expect("scored game");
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
                let (_, mark) = path.pop().unwrap();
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
        let sc = g.score.as_ref().expect("scored game");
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

    // ----- Best-first ------------------------------------------------------------------------

    fn best_first(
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
    fn beam_search(&mut self, start: &State, budget: u64, max_width: usize) -> SolveResult {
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
fn encode_into(s: &State, v: &mut Vec<u8>) {
    for p in &s.piles {
        v.push(p.len() as u8);
        v.extend(p.iter().map(|c| c.to_byte()));
    }
    v.extend_from_slice(&s.redeals_used.to_le_bytes());
    v.push(s.base_rank.unwrap_or(0));
    v.extend_from_slice(&s.aux[0].to_le_bytes());
    v.extend_from_slice(&s.aux[1].to_le_bytes());
}

fn encode(s: &State) -> Box<[u8]> {
    let n: usize = s.piles.iter().map(|p| p.len() + 1).sum();
    let mut v = Vec::with_capacity(n + 9);
    encode_into(s, &mut v);
    v.into_boxed_slice()
}

fn decode_into(b: &[u8], s: &mut State) {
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

// ----- Hashing ---------------------------------------------------------------------------------

const K1: u64 = 0x9e37_79b9_7f4a_7c15;
const K2: u64 = 0xc2b2_ae3d_27d4_eb4f;

#[inline]
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
    z = (z ^ (z >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    z ^ (z >> 33)
}

const PREFIX_SEED: u128 = 0x243f_6a88_85a3_08d3_1319_8a2e_0370_7344;
const EMPTY_PILE_HASH: u128 = {
    let hi = (PREFIX_SEED >> 64) as u64;
    let lo = PREFIX_SEED as u64;
    let m1 = {
        let mut z = hi;
        z = (z ^ (z >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
        z = (z ^ (z >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        z ^ (z >> 33)
    };
    let m2 = {
        let mut z = lo ^ hi.rotate_left(7);
        z = (z ^ (z >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
        z = (z ^ (z >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        z ^ (z >> 33)
    };
    ((m1 as u128) << 64) | m2 as u128
};

#[inline]
fn hash_pile_fast(p: &[Card]) -> u128 {
    let mut a = PREFIX_SEED as u64;
    let mut b = (PREFIX_SEED >> 64) as u64;
    let mut chunks = p.chunks_exact(8);
    for ch in &mut chunks {
        let w = u64::from_le_bytes([
            ch[0].to_byte(),
            ch[1].to_byte(),
            ch[2].to_byte(),
            ch[3].to_byte(),
            ch[4].to_byte(),
            ch[5].to_byte(),
            ch[6].to_byte(),
            ch[7].to_byte(),
        ]);
        a = (a ^ w).wrapping_mul(K1).rotate_left(29);
        b = (b ^ w.rotate_left(17)).wrapping_mul(K2).rotate_left(31) ^ a;
    }
    let rem = chunks.remainder();
    if !rem.is_empty() {
        let mut buf = [0u8; 8];
        for (dst, &c) in buf.iter_mut().zip(rem) {
            *dst = c.to_byte();
        }
        let w = u64::from_le_bytes(buf);
        a = (a ^ w).wrapping_mul(K1).rotate_left(29);
        b = (b ^ w.rotate_left(17)).wrapping_mul(K2).rotate_left(31) ^ a;
    }
    finish_prefix(((b as u128) << 64) | a as u128, p.len())
}

#[inline]
fn prefix_step(h: u128, c: u8) -> u128 {
    let (hi, lo) = ((h >> 64) as u64, h as u64);
    let a = (lo ^ c as u64).wrapping_mul(K1).rotate_left(29);
    let b = (hi ^ (c as u64) << 9).wrapping_mul(K2).rotate_left(31) ^ a;
    ((b as u128) << 64) | a as u128
}

#[inline]
fn finish_prefix(h: u128, len: usize) -> u128 {
    let (hi, lo) = ((h >> 64) as u64, h as u64);
    ((mix(hi ^ len as u64) as u128) << 64) | mix(lo ^ hi.rotate_left(7) ^ len as u64) as u128
}

struct Hasher {
    a: u64,
    b: u64,
}

impl Hasher {
    fn new() -> Hasher {
        Hasher {
            a: 0xa409_3822_299f_31d0,
            b: 0x082e_fa98_ec4e_6c89,
        }
    }

    #[inline]
    fn write_u128(&mut self, v: u128) {
        let (hi, lo) = ((v >> 64) as u64, v as u64);
        self.a = (self.a ^ hi).wrapping_mul(K1).rotate_left(29) ^ lo;
        self.b = (self.b ^ lo).wrapping_mul(K2).rotate_left(31) ^ hi;
    }

    #[inline]
    fn finish(&self) -> u128 {
        ((mix(self.a) as u128) << 64) | mix(self.b ^ self.a.rotate_left(7)) as u128
    }
}

/// The keys are already hashes: use them directly.
#[derive(Clone, Copy, Default)]
struct BuildU128;

impl std::hash::BuildHasher for BuildU128 {
    type Hasher = PassThrough;
    fn build_hasher(&self) -> PassThrough {
        PassThrough(0)
    }
}

#[derive(Default)]
struct PassThrough(u64);

impl std::hash::Hasher for PassThrough {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ b as u64;
        }
    }
    fn write_u128(&mut self, v: u128) {
        self.0 = (v as u64) ^ ((v >> 64) as u64);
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
    let stop = Stop::new(&opts, cancel);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::microsoft_deal;
    use crate::presets;
    use std::sync::Arc;

    #[test]
    fn preset_cancel_flag_aborts_immediately_for_all_strategies() {
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal_ordered(&microsoft_deal(1)).unwrap();
        let flag = AtomicBool::new(true);

        for strategy in [Strategy::Auto, Strategy::DepthFirst, Strategy::BestFirst] {
            let opts = SolveOptions::default().strategy(strategy);
            let r = solve_with_cancel(&fc, &deal, &opts, &flag);
            assert_eq!(r.outcome, Outcome::GaveUp, "strategy={strategy:?}");
            assert_eq!(r.states, 0, "strategy={strategy:?}");
        }

        // Scored game: maximize_with_cancel returns greedy baseline with proven=false.
        let ps = Game::new(presets::poker_squares()).unwrap();
        let pdeal = ps.deal(1);
        let mr = maximize_with_cancel(&ps, &pdeal, &SolveOptions::default(), &flag);
        assert!(!mr.proven);
        assert_eq!(mr.states, 0);

        // Scored target game: solve_with_cancel returns GaveUp, never Unsolvable.
        let mut target_rules = presets::poker_squares();
        target_rules.win = WinRule::Score { at_least: 500 };
        let target_game = Game::new(target_rules).unwrap();
        let tr = solve_with_cancel(&target_game, &pdeal, &SolveOptions::default(), &flag);
        assert_eq!(tr.outcome, Outcome::GaveUp);
        assert_eq!(tr.states, 0);
    }

    #[test]
    fn mid_search_cancel_never_reports_unsolvable() {
        // FreeCell #11982 is famously unsolvable (~60k states); cancelling mid-flight must yield
        // GaveUp, never Unsolvable.
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal_ordered(&microsoft_deal(11982)).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            cancel_bg.store(true, Ordering::Relaxed);
        });
        let opts = SolveOptions::default()
            .strategy(Strategy::DepthFirst)
            .max_states(5_000_000);
        let r = solve_with_cancel(&fc, &deal, &opts, &cancel);
        handle.join().unwrap();
        assert_ne!(r.outcome, Outcome::Solved(Vec::new()));
        // If it finished before the timer on a super-fast machine it could be Unsolvable;
        // if cancelled, it must be GaveUp.
        if cancel.load(Ordering::Relaxed) && r.states < 50_000 {
            assert_eq!(r.outcome, Outcome::GaveUp);
        }
    }

    #[test]
    fn timeout_ms_bounds_search_and_maximize() {
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal_ordered(&microsoft_deal(11982)).unwrap();

        // Zero timeout stops immediately.
        let r0 = solve(&fc, &deal, &SolveOptions::default().timeout_ms(0));
        assert_eq!(r0.outcome, Outcome::GaveUp);
        assert_eq!(r0.states, 0);

        // Short wall-clock timeout stops well before exhausting the state budget.
        let r_short = solve(
            &fc,
            &deal,
            &SolveOptions::default()
                .max_states(10_000_000)
                .max_duration(Duration::from_millis(5)),
        );
        assert_eq!(r_short.outcome, Outcome::GaveUp);

        // Scored maximize with timeout_ms=0 returns greedy result with proven=false.
        let ps = Game::new(presets::poker_squares()).unwrap();
        let pdeal = ps.deal(1);
        let mr = maximize(&ps, &pdeal, &SolveOptions::default().timeout_ms(0));
        assert!(!mr.proven);
        assert_eq!(mr.states, 0);

        // JSON serialization round-trips timeout_ms and omits it when None.
        #[cfg(feature = "json")]
        {
            let def_json = serde_json::to_string(&SolveOptions::default()).unwrap();
            assert!(!def_json.contains("timeout_ms"), "{def_json}");
            let with_t = SolveOptions::default().timeout_ms(250);
            let t_json = serde_json::to_string(&with_t).unwrap();
            assert!(t_json.contains("\"timeout_ms\":250"), "{t_json}");
            let parsed: SolveOptions = serde_json::from_str(&t_json).unwrap();
            assert_eq!(parsed.timeout_ms, Some(250));
        }
    }

    #[test]
    fn shorten_removes_detours_and_preserves_win() {
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal_ordered(&microsoft_deal(1)).unwrap();
        let r = solve(
            &fc,
            &deal,
            &SolveOptions::default().max_states(200_000).shorten(false),
        );
        let Outcome::Solved(base_moves) = r.outcome else {
            panic!("expected MS #1 to solve");
        };

        // Prepend a reversible detour: tableau 0 -> cell 0 -> tableau 0 (Wait: moving back
        // to tableau 0 may not be legal; move tableau 0 -> cell 0 -> cell 1, then back to cell 0
        // isn't needed if we move to cell 0, then move cell 0 -> cell 1, and compare against
        // a direct move; even simpler: start from a state with a reversible cell-to-cell hop
        // right before a move from cell 0, or a Klondike stock full-cycle detour).
        // In FreeCell, after moving a card to cell 0, hopping cell 0 -> cell 1 -> cell 0
        // returns to the exact prior state and must be eliminated completely.
        let tab0 = fc.pile_index("tableau", 0).unwrap();
        let cell0 = fc.pile_index("cell", 0).unwrap();
        let cell1 = fc.pile_index("cell", 1).unwrap();
        let mut s = deal.clone();
        let m_to_cell = Move::new(Action::Transfer {
            from: tab0,
            to: cell0,
            count: 1,
        });
        fc.play(&mut s, m_to_cell).unwrap();

        let r2 = solve(&fc, &s, &SolveOptions::default().max_states(200_000));
        let Outcome::Solved(rest) = r2.outcome else {
            panic!("expected position after 1 move to solve");
        };

        let mut detoured = Vec::with_capacity(rest.len() + 2);
        detoured.push(Move::new(Action::Transfer {
            from: cell0,
            to: cell1,
            count: 1,
        }));
        detoured.push(Move::new(Action::Transfer {
            from: cell1,
            to: cell0,
            count: 1,
        }));
        detoured.extend_from_slice(&rest);

        let shortened = shorten(&fc, &s, &detoured);
        assert!(
            shortened.len() <= rest.len(),
            "expected detour to be removed: detoured={}, rest={}, shortened={}",
            detoured.len(),
            rest.len(),
            shortened.len()
        );
        // Replays legally to a win.
        let mut end = s.clone();
        for &m in &shortened {
            fc.play(&mut end, m).unwrap();
        }
        assert!(fc.is_won(&end));

        // Shortening an already-shortened line is idempotent in length.
        let again = shorten(&fc, &s, &shortened);
        assert_eq!(again.len(), shortened.len());

        // Also verify shorten on the unshortened MS #1 solution replays cleanly.
        let short_base = shorten(&fc, &deal, &base_moves);
        assert!(short_base.len() <= base_moves.len());
        let mut end2 = deal;
        for &m in &short_base {
            fc.play(&mut end2, m).unwrap();
        }
        assert!(fc.is_won(&end2));
    }

    #[test]
    fn autoplay_disabled_still_solves_and_replays() {
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal_ordered(&microsoft_deal(1)).unwrap();
        let r = solve(
            &fc,
            &deal,
            &SolveOptions::default().max_states(200_000).autoplay(false),
        );
        let Outcome::Solved(moves) = r.outcome else {
            panic!(
                "expected MS #1 to solve with autoplay=false, got {:?}",
                r.outcome
            );
        };
        let mut s = deal;
        for &m in &moves {
            fc.play(&mut s, m).unwrap();
        }
        assert!(fc.is_won(&s));
    }

    #[test]
    fn autocomplete_finishes_trivial_freecell_endgame() {
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal_ordered(&microsoft_deal(1)).unwrap();
        let r = solve(&fc, &deal, &SolveOptions::default().max_states(200_000));
        let Outcome::Solved(moves) = r.outcome else {
            panic!("MS #1 should solve");
        };
        let steps = fc.steps(&deal, &moves);
        // Play up to 8 moves before the end — remaining cards should cascade to foundations.
        let mut s = deal.clone();
        let split = steps.len().saturating_sub(8);
        for st in &steps[..split] {
            fc.play_step(&mut s, st).unwrap();
        }
        let ac = autocomplete(&fc, &s);
        assert!(
            ac.completes_game,
            "expected endgame to autocomplete: {ac:?}"
        );
        assert!(!ac.steps.is_empty());
        for st in &ac.steps {
            fc.play_step(&mut s, st).unwrap();
        }
        assert!(fc.is_won(&s));

        // Opening deal is not trivially auto-completable.
        let opening = autocomplete(&fc, &deal);
        assert!(!opening.completes_game);
    }

    #[test]
    fn last_winnable_detects_winnable_and_dead_end_positions() {
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal_ordered(&microsoft_deal(1)).unwrap();
        let r = solve(&fc, &deal, &SolveOptions::default().max_states(200_000));
        let Outcome::Solved(moves) = r.outcome else {
            panic!("MS #1 should solve");
        };
        let steps = fc.steps(&deal, &moves);
        let prefix = &steps[..5];
        let lw = last_winnable(
            &fc,
            &deal,
            prefix,
            &SolveOptions::default().max_states(200_000),
        )
        .unwrap();
        assert_eq!(lw.index, Some(5));
        assert_eq!(lw.undo_steps, Some(0));

        // Unsolvable deal (#11982) returns index=None.
        let dead = fc.deal_ordered(&microsoft_deal(11982)).unwrap();
        let lw_dead = last_winnable(
            &fc,
            &dead,
            &[],
            &SolveOptions::default().max_states(500_000),
        )
        .unwrap();
        assert_eq!(lw_dead.index, None);
        assert_eq!(lw_dead.undo_steps, None);

        // Golf deal that becomes unsolvable after a bad move (or draining stock) finds earlier index.
        let golf = Game::new(presets::golf()).unwrap();
        for seed in 1..=30 {
            let gs = golf.deal(seed);
            let sr = solve(&golf, &gs, &SolveOptions::default().max_states(50_000));
            if !sr.outcome.is_solved() {
                continue;
            }
            // Repeatedly deal from stock until dead-ended.
            let mut cur = gs.clone();
            let mut hist = Vec::new();
            while golf.play_step(&mut cur, &crate::game::Step::Deal).is_ok() {
                hist.push(crate::game::Step::Deal);
            }
            let end_sol = solve(&golf, &cur, &SolveOptions::default().max_states(50_000));
            if end_sol.outcome == Outcome::Unsolvable {
                let lw = last_winnable(
                    &golf,
                    &gs,
                    &hist,
                    &SolveOptions::default().max_states(50_000),
                )
                .unwrap();
                let idx = lw.index.expect("initial deal was solvable");
                assert!(idx < hist.len());
                assert_eq!(lw.undo_steps, Some(hist.len() - idx));
                break;
            }
        }
    }
}
