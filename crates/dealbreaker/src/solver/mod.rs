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

mod analysis;
mod best_first;
mod dfs;
mod hash;
mod heuristic;
mod maximize;
mod shorten;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::card::FACES;
use crate::game::{Action, Game, Move, Op, State};
use crate::rules::{BuildBy, PileKind};

use hash::BuildU128;
use heuristic::{effective_search, PileHeur};

pub use analysis::{
    autocomplete, last_winnable, last_winnable_with_cancel, last_winnable_with_clock, safe_steps,
    solve_with_relaxation, solve_with_relaxation_with_cancel, AutoComplete, LastWinnable,
};
#[cfg(feature = "internal-bench")]
#[doc(hidden)]
pub use best_first::BoardArena;
pub(crate) use best_first::{rank_visible_moves, run_playouts};
pub use maximize::{maximize, maximize_with_cancel, maximize_with_clock, MaxResult};
pub use shorten::shorten;
use shorten::shorten_with_stop;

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
    /// Stop after this many milliseconds of wall-clock time.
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

    /// Stop after `ms` milliseconds of wall-clock time.
    pub fn timeout_ms(mut self, ms: u64) -> Self {
        self.timeout_ms = Some(ms);
        self
    }

    /// Stop after wall-clock duration `d`.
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
struct Stop<'a> {
    cancel: Option<&'a AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    deadline: Option<std::time::Instant>,
    now_ms: Option<&'a dyn Fn() -> u64>,
    clock_deadline: Option<(u64, u64)>,
}

impl<'a> Stop<'a> {
    fn new(
        opts: &SolveOptions,
        cancel: Option<&'a AtomicBool>,
        now_ms: Option<&'a dyn Fn() -> u64>,
    ) -> Self {
        let clock_deadline = match (now_ms, opts.timeout_ms) {
            (Some(clock), Some(ms)) => Some((clock(), ms)),
            _ => None,
        };
        #[cfg(not(target_arch = "wasm32"))]
        let deadline = if now_ms.is_none() {
            opts.timeout_ms
                .and_then(|ms| std::time::Instant::now().checked_add(Duration::from_millis(ms)))
        } else {
            None
        };
        Stop {
            cancel,
            #[cfg(not(target_arch = "wasm32"))]
            deadline,
            now_ms,
            clock_deadline,
        }
    }

    fn none() -> Self {
        Stop {
            cancel: None,
            #[cfg(not(target_arch = "wasm32"))]
            deadline: None,
            now_ms: None,
            clock_deadline: None,
        }
    }

    #[inline]
    fn check(&self) -> bool {
        let clock_expired = || {
            matches!(
                (self.now_ms, self.clock_deadline),
                (Some(clock), Some((start_ms, ms))) if clock().saturating_sub(start_ms) >= ms
            )
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.cancel.is_some_and(|c| c.load(Ordering::Relaxed))
                || clock_expired()
                || self
                    .deadline
                    .is_some_and(|d| std::time::Instant::now() >= d)
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) || clock_expired()
        }
    }

    #[inline]
    fn is_stopped_now(&self) -> bool {
        self.check()
    }

    /// Periodic check in hot loops (every 1,024 states) to avoid overhead.
    #[inline]
    fn should_stop(&self, states: u64) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let has_stop =
            self.cancel.is_some() || self.clock_deadline.is_some() || self.deadline.is_some();
        #[cfg(target_arch = "wasm32")]
        let has_stop = self.cancel.is_some() || self.clock_deadline.is_some();
        has_stop && (states & 1023) == 0 && self.check()
    }
}

/// Solve from a position.
pub fn solve(game: &Game, start: &State, opts: &SolveOptions) -> SolveResult {
    solve_inner(game, start, opts, Stop::new(opts, None, None))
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
    solve_inner(game, start, opts, Stop::new(opts, Some(cancel), None))
}

/// Solve from a position, using an optional cooperative clock hook (`now_ms`) to enforce
/// `timeout_ms`.
#[doc(hidden)]
pub fn solve_with_clock(
    game: &Game,
    start: &State,
    opts: &SolveOptions,
    cancel: Option<&AtomicBool>,
    now_ms: Option<&dyn Fn() -> u64>,
) -> SolveResult {
    solve_inner(game, start, opts, Stop::new(opts, cancel, now_ms))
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
            let mut best = shorten_with_stop(game, start, moves, stop);
            let total_cards: usize = start.piles.iter().map(|p| p.len()).sum();
            let polish_threshold = total_cards.saturating_mul(4).max(120);
            if best.len() > polish_threshold
                && game.target_score().is_none()
                && !stop.is_stopped_now()
            {
                let polish_budget = opts.max_states.saturating_sub(r.states).min(30_000);
                if polish_budget >= 2_000 {
                    let mut ctx = Ctx::new(game, opts, stop);
                    let rp = ctx.best_first_bounded(
                        start,
                        polish_budget,
                        true,
                        u64::MAX,
                        best.len().min(u32::MAX as usize) as u32,
                    );
                    r.states += rp.states;
                    if let Outcome::Solved(cand) = rp.outcome {
                        let cand_short = shorten_with_stop(game, start, &cand, stop);
                        if cand_short.len() < best.len() {
                            best = cand_short;
                        }
                    }
                }
            }
            r.outcome = Outcome::Solved(best);
        }
    }
    r
}

fn search(game: &Game, start: &State, opts: &SolveOptions, stop: Stop<'_>) -> SolveResult {
    if let (Some(target), Some(sc)) = (game.target_score(), game.score.as_ref()) {
        if !sc.is_unbounded() {
            return maximize::reach_score(game, start, target, opts, stop);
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
                let p2_budget = if fast_budget >= 8_000 {
                    rem * 5 / 12
                } else {
                    rem / 2
                };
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
            // Phase 2b: restarting noisy-greedy rollouts reach deep lines with zero heap
            // overhead on high-branching games where best-first and narrow beams stall.
            if r1.outcome == Outcome::GaveUp && fast_budget >= 8_000 && fast_budget > spent {
                let rem = fast_budget.saturating_sub(spent);
                let p2b_budget = rem * 3 / 7;
                if p2b_budget > 0 {
                    let mut ctx_roll = Ctx::new(game, opts, stop);
                    ctx_roll.fast = true;
                    ctx_roll.eager_autoplay = true;
                    let rr = ctx_roll.rollout_search(start, p2b_budget);
                    spent += rr.states;
                    if rr.outcome.is_solved() {
                        return SolveResult {
                            outcome: rr.outcome,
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
    /// True if the stock deals to a reserve group gated by a deal condition (e.g. reserve empty).
    stock_deals_to_gated_reserve: bool,
    /// True if any foundation or reserve is gated on stock being empty.
    needs_empty_stock: bool,
    /// True if any foundation is gated on waste being empty.
    needs_empty_waste: bool,
    /// Finite stock redeal limit (`None` if no stock or unlimited redeals).
    stock_finite_redeals: Option<u32>,
    /// Foundation piles built in a fixed direction, for the "needed sooner" blocker term.
    ordered_foundations: Vec<u16>,
    /// Cell groups with `clear_when_full` (filling them is progress, not a penalty).
    clear_cell_groups: Vec<u16>,
    /// Ordered foundation groups whose empty piles gate later piles (e.g. `requires_prev_non_empty`).
    ordered_empty_foundations: Vec<u16>,
    /// True if the game has at least one tableau group.
    has_tableau: bool,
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
        let stock_deals_to_building = g.stock.as_ref().is_some_and(|st| {
            st.target_kind == PileKind::Tableau
                && st
                    .targets
                    .first()
                    .is_some_and(|&tp| g.pile_rules[tp as usize].build.by != BuildBy::None)
        });
        let stock_deals_to_gated_reserve = g
            .stock
            .as_ref()
            .is_some_and(|st| st.target_kind == PileKind::Reserve && st.can_deal_cond.is_some());
        let stock_group = g.stock_pile.map(|sp| g.pile_group[sp as usize]);
        let waste_group = g.waste.map(|wp| g.pile_group[wp as usize]);
        let needs_empty_stock = g.groups.iter().any(|gr| {
            (gr.kind == PileKind::Foundation
                && gr
                    .can_accept_cond
                    .as_ref()
                    .is_some_and(|c| c.mentions_empty_stock(stock_group)))
                || (gr.kind == PileKind::Reserve
                    && gr
                        .can_leave_cond
                        .as_ref()
                        .is_some_and(|c| c.mentions_empty_stock(stock_group)))
        });
        let needs_empty_waste = g.groups.iter().any(|gr| {
            gr.kind == PileKind::Foundation
                && gr
                    .can_accept_cond
                    .as_ref()
                    .is_some_and(|c| c.mentions_empty_waste(waste_group))
        });
        let stock_finite_redeals = g
            .stock
            .as_ref()
            .and_then(|st| (st.redeals != u32::MAX).then_some(st.redeals));
        let clear_cell_groups: Vec<u16> = g
            .groups
            .iter()
            .enumerate()
            .filter_map(|(gi, gr)| {
                (gr.kind == PileKind::Cell && gr.clear_when_full.is_some()).then_some(gi as u16)
            })
            .collect();
        let ordered_empty_foundations: Vec<u16> = g
            .groups
            .iter()
            .enumerate()
            .filter_map(|(gi, gr)| {
                (gr.kind == PileKind::Foundation
                    && gr
                        .effects
                        .contains(crate::game::EffectFlags::BREAKS_GROUP_SYMMETRY)
                    && gr.can_empty_accept_cond.is_some())
                .then_some(gi as u16)
            })
            .collect();
        let has_tableau = g.groups.iter().any(|gr| gr.kind == PileKind::Tableau);
        let pile_heur: Vec<PileHeur> = (0..g.num_piles())
            .map(|p| {
                let gi = g.pile_group[p] as usize;
                let gr = &g.groups[gi];
                let pr = &g.pile_rules[p];
                let b = pr.build.by != BuildBy::None;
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
                    is_clear_cell: gr.kind == PileKind::Cell && gr.clear_when_full.is_some(),
                    is_stacking_cell: gr.kind == PileKind::Cell
                        && pr.max_cards > 1
                        && gr.clear_when_full.is_none(),
                    is_empty_gated_reserve: gr.kind == PileKind::Reserve
                        && g.stock.as_ref().is_some_and(|st| {
                            st.target as usize == gi && st.can_deal_cond.is_some()
                        }),
                    is_unlimited_rotate_reserve: gr.kind == PileKind::Reserve
                        && g.redeal.as_ref().is_some_and(|rd| {
                            rd.group as usize == gi
                                && rd.times == u32::MAX
                                && matches!(rd.how, crate::rules::RedealHow::RotateBottom)
                        }),
                    is_free_step_found: gr.kind == PileKind::Foundation
                        && matches!(
                            pr.build.dir,
                            crate::rules::Dir::UpAny | crate::rules::Dir::DownAny
                        ),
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
            prefix: Vec::new(),
            use_prefix: true,
            disturbed: vec![0; g.num_piles()],
            touched: Vec::new(),
            pile_heur,
            stock_deals_to_building,
            stock_deals_to_gated_reserve,
            needs_empty_stock,
            needs_empty_waste,
            stock_finite_redeals,
            ordered_foundations,
            clear_cell_groups,
            ordered_empty_foundations,
            has_tableau,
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
                Op::Redeal
                | Op::SetBaseRank(_)
                | Op::SetLatch { .. }
                | Op::SetAux { .. }
                | Op::Shuffled(_) => {}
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
            if self.use_prefix && !self.prefix.is_empty() {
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
        if self.use_prefix && !self.prefix.is_empty() {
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
    /// Exact, sound dead-end check for structural rule patterns.
    /// Returning `true` guarantees no winning line exists from `s`.
    #[inline]
    fn is_dead_end(&self, s: &State) -> bool {
        if self.visible_only {
            return false;
        }
        let g = self.g;
        if let Some(ref sf) = g.single_found_either {
            const ALL_13: u16 = (1 << 13) - 1;
            #[inline]
            fn rank_neighbors(m: u16, wrap: bool) -> u16 {
                let up = (m << 1) & ALL_13;
                let dn = m >> 1;
                let w = if wrap {
                    ((m >> 12) & 1) | ((m & 1) << 12)
                } else {
                    0
                };
                up | dn | w
            }
            let fp = sf.found_pile as usize;
            if let Some(&ftop) = s.piles[fp].last() {
                let sp = sf.stock_pile.map(|p| p as usize);
                let mut tab_mask = 0u16;
                let mut blocked_in_tab = 0usize;
                let mut any_blocked_at_bottom = !sf.fixed_table;
                for (pi, p) in s.piles.iter().enumerate() {
                    if pi == fp || sp == Some(pi) || p.is_empty() {
                        continue;
                    }
                    if sf.blocked_mask != 0
                        && !any_blocked_at_bottom
                        && ((1u16 << (p[0].rank() - 1)) & sf.blocked_mask) != 0
                    {
                        any_blocked_at_bottom = true;
                    }
                    for &c in p {
                        let bit = 1u16 << (c.rank() - 1);
                        tab_mask |= bit;
                        if (bit & sf.blocked_mask) != 0 {
                            blocked_in_tab += 1;
                        }
                    }
                }
                if tab_mask != 0 {
                    let fbit = 1u16 << (ftop.rank() - 1);
                    let stock_slice = sp.map_or(&[][..], |i| s.piles[i].as_slice());
                    if stock_slice.is_empty() {
                        if (fbit & sf.blocked_mask) != 0
                            || blocked_in_tab > 1
                            || (blocked_in_tab == 1 && !any_blocked_at_bottom)
                        {
                            return true;
                        }
                        let mut reachable = 0u16;
                        let mut frontier = fbit;
                        loop {
                            let step = rank_neighbors(frontier & !sf.blocked_mask, sf.wrap)
                                & tab_mask
                                & !reachable;
                            if step == 0 {
                                break;
                            }
                            reachable |= step;
                            frontier = step;
                        }
                        if reachable != tab_mask {
                            return true;
                        }
                    } else {
                        let mut useful_entries = 0usize;
                        let mut all_entry_targets = 0u16;
                        let mut unblocked_entries = 0u16;
                        if (fbit & sf.blocked_mask) == 0 {
                            unblocked_entries |= fbit;
                            let t = rank_neighbors(fbit, sf.wrap) & tab_mask;
                            if t != 0 {
                                useful_entries += 1;
                                all_entry_targets |= t;
                            }
                        }
                        for &sc in stock_slice {
                            let bit = 1u16 << (sc.rank() - 1);
                            if (bit & sf.blocked_mask) == 0 {
                                unblocked_entries |= bit;
                                let t = rank_neighbors(bit, sf.wrap) & tab_mask;
                                if t != 0 {
                                    useful_entries += 1;
                                    all_entry_targets |= t;
                                }
                            }
                        }
                        let blocked_chains = if blocked_in_tab == 0 {
                            0
                        } else if any_blocked_at_bottom {
                            blocked_in_tab
                        } else {
                            blocked_in_tab + 1
                        };
                        if blocked_chains > useful_entries {
                            return true;
                        }
                        let unblocked_tab = tab_mask & !sf.blocked_mask;
                        let blocked_tab = tab_mask & sf.blocked_mask;
                        if blocked_tab != 0 {
                            let reachable_from =
                                rank_neighbors(unblocked_tab | unblocked_entries, sf.wrap);
                            if (blocked_tab & !reachable_from) != 0 {
                                return true;
                            }
                        }
                        let mut rem = unblocked_tab;
                        let mut comps = 0usize;
                        while rem != 0 {
                            comps += 1;
                            let mut comp = rem & rem.wrapping_neg();
                            loop {
                                let next = rank_neighbors(comp, sf.wrap) & rem & !comp;
                                if next == 0 {
                                    break;
                                }
                                comp |= next;
                            }
                            if (comp & all_entry_targets) == 0 {
                                return true;
                            }
                            rem &= !comp;
                        }
                        if comps > useful_entries {
                            return true;
                        }
                    }
                }
            }
        }
        if let Some(ref df) = g.dump_found_deadlock {
            let nr = g.nranks as i16;
            let nf = df.found_piles.len();
            let nt = df.tab_piles.len();
            let mut seq = [[0u8; 13]; 8];
            let mut seq_len = [0usize; 8];
            let mut prog = [0usize; 8];
            for (j, &fp) in df.found_piles.iter().enumerate() {
                let pr = &g.pile_rules[fp as usize];
                let step = if pr.build.dir == crate::rules::Dir::Up {
                    pr.build.step as i16
                } else {
                    -(pr.build.step as i16)
                };
                let advance = |i: i16| -> Option<i16> {
                    let k = i + step;
                    if (0..nr).contains(&k) {
                        Some(k)
                    } else if pr.build.wrap {
                        Some(k.rem_euclid(nr))
                    } else {
                        None
                    }
                };
                let cur_len = s.piles[fp as usize].len();
                let max_len = (pr.max_cards as usize).min(g.nranks as usize);
                let mut next = match s.piles[fp as usize].last() {
                    Some(&top) => advance(g.rank_idx[top.rank() as usize] as i16),
                    None => match pr.empty {
                        crate::rules::EmptyRule::Rank(r) => {
                            let ri = g.rank_idx[r as usize] as i16;
                            (ri < nr).then_some(ri)
                        }
                        _ => None,
                    },
                };
                let mut len = 0usize;
                while let Some(ri) = next {
                    if cur_len + len >= max_len || len >= 13 {
                        break;
                    }
                    seq[j][len] = ri as u8;
                    len += 1;
                    next = advance(ri);
                }
                seq_len[j] = len;
            }
            let mut avail_mask = 0u16;
            for &fp in &df.free_piles {
                for &c in &s.piles[fp as usize] {
                    avail_mask |= 1u16 << g.rank_idx[c.rank() as usize];
                }
            }
            let mut top_idx = [0usize; 16];
            for (i, &tp) in df.tab_piles.iter().enumerate() {
                top_idx[i] = s.piles[tp as usize].len();
            }
            loop {
                let mut changed = false;
                for j in 0..nf {
                    while prog[j] < seq_len[j] && (avail_mask >> seq[j][prog[j]]) & 1 != 0 {
                        prog[j] += 1;
                        changed = true;
                    }
                }
                let mut needed_mask = 0u16;
                for j in 0..nf {
                    let lim = (prog[j] + 1).min(seq_len[j]);
                    for &ri in seq[j].iter().take(lim) {
                        needed_mask |= 1u16 << ri;
                    }
                }
                for (i, &tp) in df.tab_piles.iter().enumerate() {
                    let pile = &s.piles[tp as usize];
                    while top_idx[i] > 0 {
                        let ri = g.rank_idx[pile[top_idx[i] - 1].rank() as usize];
                        if (needed_mask >> ri) & 1 != 0 {
                            top_idx[i] -= 1;
                            avail_mask |= 1u16 << ri;
                            changed = true;
                        } else {
                            break;
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
            if top_idx[..nt].iter().any(|&k| k > 0) {
                return true;
            }
        }
        if let Some(ref ps) = g.pairs_sum_deadlock {
            let mut need_cnt = [0u16; 14];
            let mut avail_cnt = [0u16; 14];
            for &gi in &ps.win_groups {
                for p in g.groups[gi as usize].piles() {
                    for &c in &s.piles[p as usize] {
                        let r = c.rank() as usize;
                        need_cnt[r] += 1;
                        avail_cnt[r] += 1;
                    }
                }
            }
            for &gi in &ps.extra_avail_groups {
                for p in g.groups[gi as usize].piles() {
                    for &c in &s.piles[p as usize] {
                        avail_cnt[c.rank() as usize] += 1;
                    }
                }
            }
            let alone = match &g.removal[0].kind {
                crate::rules::RemovalKind::PairsSum { alone, .. } => alone.as_slice(),
                _ => &[],
            };
            for r in 1..=13u8 {
                if need_cnt[r as usize] == 0 || alone.contains(&r) {
                    continue;
                }
                let partner = ps.total.checked_sub(r).filter(|&p| (1..=13).contains(&p));
                match partner {
                    None => return true,
                    Some(pr) if pr == r => {
                        if avail_cnt[r as usize] < 2 {
                            return true;
                        }
                    }
                    Some(pr) => {
                        if need_cnt[r as usize] > avail_cnt[pr as usize] {
                            return true;
                        }
                    }
                }
            }
        }
        if let Some((up_p, dn_p)) = g.dual_found_fixed_tab {
            let mut up = [0u8; 4];
            let mut dn = [14u8; 4];
            for si in 0..4 {
                if let Some(&c) = s.piles[up_p[si] as usize].last() {
                    up[si] = c.rank();
                }
                if let Some(&c) = s.piles[dn_p[si] as usize].last() {
                    dn[si] = c.rank();
                }
            }
            let mut tab_cnt = [[0u8; 14]; 4];
            for gr in &g.groups {
                if gr.kind != PileKind::Tableau {
                    continue;
                }
                for tp in gr.piles() {
                    let pile = &s.piles[tp as usize];
                    let mut max_up_only = [0u8; 4];
                    let mut min_dn_only = [14u8; 4];
                    for &c in pile.iter().rev() {
                        let si = c.suit() as usize;
                        let r = c.rank();
                        let fits_up = r > up[si];
                        let fits_dn = r < dn[si];
                        if !fits_up && !fits_dn {
                            return true;
                        }
                        tab_cnt[si][r as usize] += 1;
                        if tab_cnt[si][r as usize] == 2 && !(fits_up && fits_dn) {
                            return true;
                        }
                        if fits_up && !fits_dn {
                            if r <= max_up_only[si] {
                                return true;
                            }
                            max_up_only[si] = r;
                        } else if fits_dn && !fits_up {
                            if r >= min_dn_only[si] {
                                return true;
                            }
                            min_dn_only[si] = r;
                        }
                    }
                }
            }
        }
        if let Some(ref dc) = g.deadlock_config {
            let mut on_sink_found = 0u64;
            if dc.found_is_sink {
                for &fp in &dc.found_piles {
                    for &c in &s.piles[fp as usize] {
                        on_sink_found |= 1u64 << c.face();
                    }
                }
            }
            let mut unpark_suit = [0u8; 52];
            let mut unpark_rank = [0u8; 52];
            let mut unpark_ext = [[0u8; 4]; 52];
            let mut n_unpark = 0usize;

            for &bp in &dc.blocked_piles {
                let pile = &s.piles[bp as usize];
                if pile.len() < 2 {
                    continue;
                }
                let mut ext = if dc.up { [u8::MAX; 4] } else { [0u8; 4] };
                for (idx, &c) in pile.iter().enumerate() {
                    let f = c.face() as usize;
                    let su = c.suit() as usize;
                    let ri = g.rank_idx[c.rank() as usize];
                    if idx > 0
                        && (dc.tab_empty_admits & (1u64 << f)) == 0
                        && (dc.tab_parents[f] & !on_sink_found) == 0
                    {
                        // Self-loop: unparkable card directly blocks a prerequisite of its own suit.
                        if dc.up {
                            if ext[su] < ri {
                                return true;
                            }
                        } else if ext[su] > ri + 1 {
                            return true;
                        }
                        if n_unpark < 52 {
                            unpark_suit[n_unpark] = su as u8;
                            unpark_rank[n_unpark] = ri;
                            unpark_ext[n_unpark] = ext;
                            n_unpark += 1;
                        }
                    }
                    if dc.up {
                        if ri < ext[su] {
                            ext[su] = ri;
                        }
                    } else if ri + 1 > ext[su] {
                        ext[su] = ri + 1;
                    }
                }
            }

            // Detect any directed cycle among unparkable cards (typically <= 4 nodes).
            if n_unpark >= 2 {
                // 0 = unvisited, 1 = on recursion stack, 2 = finished
                let mut color = [0u8; 52];
                let mut stack_node = [0usize; 52];
                let mut stack_next = [0usize; 52];
                for start in 0..n_unpark {
                    if color[start] != 0 {
                        continue;
                    }
                    let mut sp = 0usize;
                    color[start] = 1;
                    stack_node[0] = start;
                    stack_next[0] = 0;
                    loop {
                        let u = stack_node[sp];
                        let v = stack_next[sp];
                        if v >= n_unpark {
                            color[u] = 2;
                            if sp == 0 {
                                break;
                            }
                            sp -= 1;
                            continue;
                        }
                        stack_next[sp] = v + 1;
                        let sv = unpark_suit[v] as usize;
                        let rv = unpark_rank[v];
                        let has_edge = if dc.up {
                            unpark_ext[u][sv] < rv
                        } else {
                            unpark_ext[u][sv] > rv + 1
                        };
                        if !has_edge {
                            continue;
                        }
                        if color[v] == 1 {
                            return true;
                        }
                        if color[v] == 0 {
                            sp += 1;
                            color[v] = 1;
                            stack_node[sp] = v;
                            stack_next[sp] = 0;
                        }
                    }
                }
            }
        }
        false
    }

    fn visit_children(
        &mut self,
        s: &mut State,
        mut on_child: impl FnMut(
            &mut Ctx<'g, 'c>,
            &State,
            Move,
            Option<Move>,
            Option<&[u8; FACES]>,
        ) -> bool,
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
            let follow_up = if !forced && !self.visible_only {
                self.theorem4_followup(s, mv)
            } else {
                None
            };
            let mark = self.play(s, mv);
            if let Some(mv2) = follow_up {
                self.play(s, mv2);
            }
            if let Some((sc, t)) = target {
                if sc.bound(g, s) < t {
                    self.unplay(s, mark);
                    continue;
                }
            }
            if self.is_dead_end(s) {
                self.unplay(s, mark);
                continue;
            }
            let child_need =
                if parent_need.is_some() && (self.touches_foundation(mv) || follow_up.is_some()) {
                    Some(self.need(s))
                } else {
                    None
                };
            let need_ref = child_need.as_ref().or(parent_need.as_ref());
            stop = on_child(self, s, mv, follow_up, need_ref);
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
        let (Some(waste), Some(st)) = (g.waste, g.stock.as_ref()) else {
            return;
        };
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
                    if let Some(&top) = dst.last() {
                        if top.is_face_up() {
                            mask |= tr.fits[top.face() as usize];
                        }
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
            if st.only_when_target_empty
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
                stop = on_child(self, s, mv, None, need_ref);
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

    /// True if filling foundation pile `p` directly advances the win condition.
    #[inline]
    fn is_foundation_goal(&self, p: u16) -> bool {
        let g = self.g;
        match &g.win {
            crate::game::Win::AllOnFoundations => true,
            crate::game::Win::Count(gi, _) | crate::game::Win::CountAndEmpty(gi, _, _) => {
                g.pile_group[p as usize] == *gi
            }
            crate::game::Win::Empty(gs) => !gs.contains(&g.pile_group[p as usize]),
            _ => false,
        }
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
        if g.pile_kind(from) == PileKind::Foundation && self.is_foundation_goal(from) {
            return true;
        }
        // Moving a card from outside a win-empty group back into a non-building win-empty group
        // directly reverses the win condition (dual of pulling off a foundation).
        if let crate::game::Win::Empty(gs) = &g.win {
            let fgi = g.pile_group[from as usize];
            let tgi = g.pile_group[to as usize];
            if fgi != tgi
                && gs.contains(&tgi)
                && !gs.contains(&fgi)
                && g.rule(to).build.by == BuildBy::None
            {
                return true;
            }
        }
        // Moving the sole card of a non-building pile into an empty pile of the same
        // otherwise-symmetric group just permutes slots while the stock/redeal keeps it asymmetric.
        let fg = g.group_of(from);
        if g.pile_group[from as usize] == g.pile_group[to as usize]
            && count == 1
            && s.piles[from as usize].len() == 1
            && s.piles[to as usize].is_empty()
            && g.rule(from).build.by == BuildBy::None
            && (fg.symmetric_when_no_stock || fg.symmetric_when_no_redeal)
            && fg.refill_from.is_empty()
            && fg.can_leave_cond.is_none()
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
                | crate::rules::MoveUnit::SuitRunOrSameRank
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
        let suit_runs = matches!(
            gr.moves,
            crate::rules::MoveUnit::SuitRun | crate::rules::MoveUnit::SuitRunOrSameRank
        ) || self.suit_complete_runs;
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
                    && tg.can_empty_accept_cond.is_none()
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
            if let Some((_, exposed)) = self.run_split_exposed(s, from, to, count) {
                let can_found = (0..g.num_piles() as u16)
                    .filter(|&p| g.pile_kind(p) == PileKind::Foundation)
                    .any(|p| match s.piles[p as usize].last() {
                        None => g.empty_accepts(p, exposed, s),
                        Some(t) => g.rule(p).fits[t.face() as usize] >> exposed.face() & 1 != 0,
                    });
                if !can_found {
                    return false;
                }
            }
            true
        });
    }

    /// Check whether `Transfer { from, to, count }` is an equivalent split of a built run in a
    /// symmetric `MoveUnit::Run` group (`fits[exposed] == fits[top_to]`), returning `(group_idx, exposed)`.
    fn run_split_exposed(
        &self,
        s: &State,
        from: u16,
        to: u16,
        count: u16,
    ) -> Option<(usize, crate::card::Card)> {
        let g = self.g;
        if self.stock_deals_to_building {
            return None;
        }
        let fgi = g.pile_group[from as usize] as usize;
        let tgi = g.pile_group[to as usize] as usize;
        if fgi != tgi || !g.is_group_symmetric(fgi, s) {
            return None;
        }
        let fr = g.rule(from);
        let fg = &g.groups[fgi];
        if fr.moves != crate::rules::MoveUnit::Run
            || !fg.move_fits.is_empty()
            || !fg.simple_accept
            || fr.max_cards != u16::MAX
            || fr.max_accept != u16::MAX
            || fr.empty_max_accept != u16::MAX
            || fr.non_empty_max_accept != u16::MAX
            || fr.min_accept > 1
            || !g.targets_for_group[fgi].iter().all(|&p| {
                g.pile_group[p as usize] as usize == fgi || g.pile_kind(p) == PileKind::Foundation
            })
        {
            return None;
        }
        let src = &s.piles[from as usize];
        let dst = &s.piles[to as usize];
        let n = count as usize;
        let top_to = *dst.last()?;
        if n >= src.len() {
            return None;
        }
        let exposed = src[src.len() - n - 1];
        let bottom = src[src.len() - n];
        if exposed.is_face_up()
            && top_to.is_face_up()
            && (fr.fits[exposed.face() as usize] >> bottom.face()) & 1 != 0
            && fr.fits[exposed.face() as usize] == fr.fits[top_to.face() as usize]
        {
            Some((fgi, exposed))
        } else {
            None
        }
    }

    /// Stronger Theorem 4 (Blake & Gent): when splitting a built run `[..., exposed, bottom, ...]`
    /// onto an indistinguishable `top_to` (`fits[exposed] == fits[top_to]`) in a symmetric
    /// `MoveUnit::Run` group, the only sound reason to split is to immediately send `exposed` to
    /// its foundation. When a unique/canonical foundation pile accepts `exposed`, return that
    /// forced follow-up move so the intermediate branching state is collapsed.
    fn theorem4_followup(&self, s: &State, mv: Move) -> Option<Move> {
        let g = self.g;
        if !self.autoplay
            || mv.talon != 0
            || g.hooks.is_some()
            || g.jokers > 0
            || g.score.is_some()
            || g.redeal.is_some()
            || !matches!(g.win, crate::game::Win::AllOnFoundations)
            || !g.removal.is_empty()
            || g.extract.is_some()
            || !g.pick_piles.is_empty()
        {
            return None;
        }
        let Action::Transfer { from, to, count } = mv.action else {
            return None;
        };
        let (fgi, exposed) = self.run_split_exposed(s, from, to, count)?;
        let fg = &g.groups[fgi];
        if fg.can_leave_cond.is_some()
            || fg.compact
            || fg.compact_face_up
            || !fg.refill_from.is_empty()
        {
            return None;
        }
        // Find canonical foundation target for `exposed`.
        let mut chosen: Option<u16> = None;
        let mut chosen_empty_group: Option<u16> = None;
        for fp in 0..g.num_piles() as u16 {
            if g.pile_kind(fp) != PileKind::Foundation {
                continue;
            }
            let fgr = g.group_of(fp);
            let fpr = g.rule(fp);
            let fp_len = s.piles[fp as usize].len();
            if fp_len >= fpr.max_cards as usize {
                continue;
            }
            let empty = fp_len == 0;
            let allowed_from = if empty {
                fgr.empty_accepts_from
            } else {
                fgr.accepts_from
            };
            if (allowed_from & (1u64 << fgi)) == 0
                || fpr.min_accept > 1
                || fpr.max_accept < 1
                || (if empty {
                    fpr.empty_max_accept < 1
                } else {
                    fpr.non_empty_max_accept < 1
                })
            {
                continue;
            }
            let accepts = match s.piles[fp as usize].last() {
                None => g.empty_accepts(fp, exposed, s),
                Some(t) => (fpr.fits[t.face() as usize] >> exposed.face()) & 1 != 0,
            };
            if !accepts {
                continue;
            }
            if fpr.competing_foundation
                || fgr.can_accept_cond.is_some()
                || fgr.can_empty_accept_cond.is_some()
                || !fgr.push_off_to.is_empty()
                || fgr.replace_on_drop.is_some()
            {
                return None;
            }
            if chosen.is_some() {
                let cur_gi = g.pile_group[fp as usize];
                if empty
                    && chosen_empty_group == Some(cur_gi)
                    && g.is_group_symmetric(cur_gi as usize, s)
                {
                    continue;
                }
                return None;
            } else {
                chosen = Some(fp);
                if empty {
                    chosen_empty_group = Some(g.pile_group[fp as usize]);
                }
            }
        }
        chosen.map(|fp| {
            Move::new(Action::Transfer {
                from,
                to: fp,
                count: 1,
            })
        })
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
                    // In the eager fast phase, a push-off move that pushes `to`'s top card onto a
                    // foundation directly advances the foundation goal.
                    if self.fast && self.eager_autoplay && count == 1 && !tgr.push_off_to.is_empty()
                    {
                        if let Some(&pushed) = s.piles[to as usize].last() {
                            if tgr.push_off_to.iter().any(|&dgi| {
                                let dgr = &g.groups[dgi as usize];
                                dgr.kind == PileKind::Foundation
                                    && dgr.piles().any(|dp| {
                                        let dpr = g.rule(dp);
                                        match s.piles[dp as usize].last() {
                                            None => g.empty_accepts(dp, pushed, s),
                                            Some(t) => {
                                                s.piles[dp as usize].len() < dpr.max_cards as usize
                                                    && (dpr.fits[t.face() as usize]
                                                        >> pushed.face())
                                                        & 1
                                                        != 0
                                            }
                                        }
                                    })
                            }) {
                                return Some(m);
                            }
                        }
                    }
                    let unique_competing = self.fast
                        && self.eager_autoplay
                        && tg.competing_foundation
                        && g.pile_kind(to) == PileKind::Foundation
                        && !(g.copies > 1 && self.pile_heur[from as usize].is_unlimited_rotate_reserve)
                        && !moves.iter().any(|other| {
                            matches!(
                                other.action,
                                Action::Transfer {
                                    from: of,
                                    to: ot,
                                    count: 1
                                } if of == from && ot != to && g.pile_kind(ot) == PileKind::Foundation
                            )
                        });
                    let fast_found = self.fast
                        && g.pile_kind(to) == PileKind::Foundation
                        && count == 1
                        && g.score.is_none()
                        && (g.redeal.is_none() || tg.build.by == BuildBy::Suit)
                        && !tg.complete_runs
                        && (!tg.competing_foundation || unique_competing)
                        && (tg.autoplay
                            || tg.build.dir == crate::rules::Dir::Same
                            || !tgr.rank_sequence.is_empty()
                            || (matches!(
                                tg.build.by,
                                BuildBy::Suit | BuildBy::Alternate | BuildBy::Any
                            ) && matches!(
                                tg.build.dir,
                                crate::rules::Dir::Up | crate::rules::Dir::Down
                            ) && !tgr
                                .effects
                                .contains(crate::game::EffectFlags::DISABLES_SAFE_AUTOPLAY)
                                && !tgr.accept_any_on_single
                                && tgr.empty_match_suit_of.is_none()
                                && !tgr.requires_rank_on_prev
                                && !tgr.match_longest_rank
                                && !tgr.match_depth_suit
                                && tgr.flush_at_len.is_none()
                                && tgr.from_pile_map.is_none()
                                && tgr.from_pile_sets.is_none()
                                && !tg.wild_permissive
                                && tg.min_accept <= 1));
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
                            || (self.eager_autoplay && self.is_foundation_goal(to)))
                    {
                        return Some(m);
                    }
                    let Some(&card) = s.piles[from as usize].last() else {
                        continue;
                    };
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
                        let Some(&c) = s.piles[piles[0] as usize].last() else {
                            continue;
                        };
                        let r = c.rank();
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
}

/// Internal position hasher wrapper for benchmarks and fuzz tests.
#[cfg(feature = "internal-bench")]
#[doc(hidden)]
pub struct BenchHasher<'g>(Ctx<'g, 'static>);

#[cfg(feature = "internal-bench")]
impl<'g> BenchHasher<'g> {
    pub fn new(game: &'g Game) -> Self {
        Self(Ctx::new(game, &SolveOptions::default(), Stop::none()))
    }

    pub fn set_use_prefix(&mut self, use_prefix: bool) {
        self.0.use_prefix = use_prefix;
    }

    pub fn forget_all(&mut self) {
        self.0.forget_all();
    }

    #[inline]
    pub fn hash_state(&mut self, s: &State) -> u128 {
        self.0.hash(s)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::Arc;

    use super::*;
    use crate::io::microsoft_deal;
    use crate::presets;
    use crate::rules::WinRule;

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
    fn mock_clock_enforces_timeout_for_solve_and_maximize() {
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal_ordered(&microsoft_deal(11982)).unwrap();

        // Advancing monotonic mock clock stops solve_with_clock mid-search with GaveUp.
        let now = Cell::new(1_000u64);
        let clock = || {
            let t = now.get();
            now.set(t + 10);
            t
        };
        let opts = SolveOptions::default()
            .strategy(Strategy::DepthFirst)
            .max_states(5_000_000)
            .timeout_ms(50);
        let r = solve_with_clock(&fc, &deal, &opts, None, Some(&clock));
        assert_eq!(r.outcome, Outcome::GaveUp);
        assert!(r.states > 0 && r.states < 20_000, "states={}", r.states);

        // Frozen mock clock never triggers timeout_ms, even on a slow deal that solves.
        let deal1 = fc.deal_ordered(&microsoft_deal(1)).unwrap();
        let frozen = || 42u64;
        let cancel = AtomicBool::new(false);
        let r_ok = solve_with_clock(
            &fc,
            &deal1,
            &SolveOptions::default().max_states(200_000).timeout_ms(1),
            Some(&cancel),
            Some(&frozen),
        );
        assert!(r_ok.outcome.is_solved());

        // Zero timeout stops solve_with_clock immediately.
        let r0 = solve_with_clock(
            &fc,
            &deal,
            &SolveOptions::default().timeout_ms(0),
            None,
            Some(&frozen),
        );
        assert_eq!(r0.outcome, Outcome::GaveUp);
        assert_eq!(r0.states, 0);

        // Advancing monotonic mock clock stops maximize_with_clock early with proven=false.
        let ps = Game::new(presets::poker_squares()).unwrap();
        let pdeal = ps.deal(1);
        let now_max = Cell::new(500u64);
        let max_clock = || {
            let t = now_max.get();
            now_max.set(t + 10);
            t
        };
        let mr = maximize_with_clock(
            &ps,
            &pdeal,
            &SolveOptions::default()
                .strategy(Strategy::DepthFirst)
                .max_states(5_000_000)
                .timeout_ms(50),
            None,
            Some(&max_clock),
        );
        assert!(!mr.proven);
        assert!(mr.states > 0 && mr.states < 20_000, "states={}", mr.states);

        // Mock clock also enforces timeout_ms in hint, hints, grade, find_deal, and last_winnable.
        let frozen_sync = || 42u64;
        let zero_solve = SolveOptions::default().max_states(200_000).timeout_ms(0);
        let hint_opts = crate::HintOptions {
            samples: 2,
            solve: zero_solve.clone(),
            ..crate::HintOptions::default()
        };
        assert!(
            crate::hint::hint_with_clock(&fc, &deal1, &hint_opts, None, Some(&frozen_sync))
                .is_none()
        );
        let hr = crate::hint::hints_with_clock(&fc, &deal1, &hint_opts, None, Some(&frozen_sync));
        assert_eq!(hr.gave_up_samples, 1);
        assert_eq!(hr.solved_samples, 0);

        let grade_opts = crate::GradeOptions {
            playouts: 0,
            solve: zero_solve.clone(),
            ..crate::GradeOptions::default()
        };
        assert_eq!(
            crate::grade::grade_with_clock(&fc, &deal1, &grade_opts, None, Some(&frozen)),
            crate::DealGrade::Unknown { states: 0 }
        );
        let fd_opts = crate::FindDealOptions {
            start_seed: 1,
            max_attempts: 2,
            grade: grade_opts,
            ..crate::FindDealOptions::default()
        };
        assert!(crate::grade::find_deal_with_clock(&fc, &fd_opts, None, Some(&frozen)).is_none());

        let lw =
            last_winnable_with_clock(&fc, &deal1, &[], &zero_solve, None, Some(&frozen)).unwrap();
        assert_eq!(lw.index, None);
        assert_eq!(lw.states, 0);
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
    fn best_first_bounded_respects_max_depth() {
        let fc = Game::new(presets::freecell()).unwrap();
        let deal = fc.deal_ordered(&microsoft_deal(1)).unwrap();
        let opts = SolveOptions::default().max_states(50_000).shorten(false);

        // Tight depth cap (5 moves) cannot solve a full 52-card FreeCell deal and must
        // report GaveUp (never Unsolvable) because branches were depth-pruned.
        let mut ctx_tight = Ctx::new(&fc, &opts, Stop::none());
        let r_tight = ctx_tight.best_first_bounded(&deal, 10_000, true, u64::MAX, 5);
        assert!(matches!(r_tight.outcome, Outcome::GaveUp));

        // Generous depth cap finds a solution strictly shorter than the cap.
        let mut ctx_ok = Ctx::new(&fc, &opts, Stop::none());
        let r_ok = ctx_ok.best_first_bounded(&deal, 50_000, true, u64::MAX, 200);
        let Outcome::Solved(moves) = r_ok.outcome else {
            panic!("expected weighted bounded best-first to solve MS #1 within 200 moves");
        };
        assert!(moves.len() < 200);
        let mut end = deal;
        for &m in &moves {
            fc.play(&mut end, m).unwrap();
        }
        assert!(fc.is_won(&end));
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
