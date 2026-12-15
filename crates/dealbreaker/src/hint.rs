//! Hints that respect hidden cards.
//!
//! [`crate::solve`] sees every card. A player doesn't, so a hint computed from the true deal
//! could leak where a face-down card is. [`hint`] instead treats every face-down card as
//! unknown: it deals the unknown cards at random among the face-down places many times, solves
//! each guess, and recommends the first step that wins most often.
//!
//! In a game played for points, every possible next step is tried on every guess instead, and
//! the step with the highest average best score is recommended.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::game::{Game, IllegalStep, Move, Op, State, Step};
use crate::rng::Rng;
use crate::solver::{
    maximize_with_clock, rank_visible_moves, run_playouts, safe_steps, solve_with_clock, Outcome,
    SolveOptions,
};

fn default_max_candidates() -> usize {
    3
}

/// Hint settings.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
#[non_exhaustive]
pub struct HintOptions {
    /// Random guesses at the hidden cards (ignored when nothing is hidden).
    pub samples: u32,
    /// Search options for each guess. Its `max_states` is the budget for each guess.
    pub solve: SolveOptions,
    pub seed: u64,
    /// Maximum ranked candidates returned by [`hints`] (default 3).
    #[serde(default = "default_max_candidates")]
    pub max_candidates: usize,
    /// When true, break ties in determinized win counts by preferring moves that reveal
    /// more previously unknown face-down cards (mitigating PIMC strategy fusion).
    #[serde(default)]
    pub info_gain_tiebreak: bool,
}

impl Default for HintOptions {
    fn default() -> Self {
        HintOptions {
            samples: 16,
            solve: SolveOptions {
                max_states: 100_000,
                ..SolveOptions::default()
            },
            seed: 0,
            max_candidates: default_max_candidates(),
            info_gain_tiebreak: false,
        }
    }
}

impl HintOptions {
    /// Random guesses at the hidden cards.
    pub fn samples(mut self, n: u32) -> Self {
        self.samples = n;
        self
    }

    /// Search options for each guess.
    pub fn solve(mut self, opts: SolveOptions) -> Self {
        self.solve = opts;
        self
    }

    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Maximum ranked candidates returned by [`hints`].
    pub fn max_candidates(mut self, n: usize) -> Self {
        self.max_candidates = n;
        self
    }

    /// Prefer moves that reveal more unknown cards when determinized win counts tie.
    pub fn info_gain_tiebreak(mut self, enabled: bool) -> Self {
        self.info_gain_tiebreak = enabled;
        self
    }
}

/// A recommended next step.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Hint {
    pub step: Step,
    /// Guesses in which this step started a win.
    pub wins: u32,
    /// Guesses tried.
    pub samples: u32,
    /// Games played for points: the step's average best score over the guesses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
}

/// Ranked fair-hint recommendations along with sample outcome counts.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct HintReport {
    /// Recommended next steps, ranked best first (up to [`HintOptions::max_candidates`]).
    pub candidates: Vec<Hint>,
    /// Total samples completed.
    pub samples: u32,
    /// Samples for which a winning line was found (or scored rollout completed).
    pub solved_samples: u32,
    /// Samples proven unsolvable within the budget.
    pub unsolvable_samples: u32,
    /// Samples that hit the search budget or timeout without a verdict.
    pub gave_up_samples: u32,
}

/// Tracks which card slots in a [`State`] are known to a non-peeking player.
///
/// Initially, only face-up cards are known. As moves are played through [`BeliefState::play_step`],
/// cards that were seen face-up and later turned face-down deterministically (such as waste cards
/// recycled back into the stock) remain known at their exact positions. If a move performs a
/// random shuffle, face-down cards in shuffled piles are conservatively marked unknown again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BeliefState {
    known: Vec<Vec<bool>>,
}

impl BeliefState {
    /// Initialize belief state from a position: every face-up card is known, every face-down
    /// card is unknown.
    pub fn from_state(state: &State) -> Self {
        let known = state
            .piles
            .iter()
            .map(|pile| pile.iter().map(|c| c.is_face_up()).collect())
            .collect();
        Self { known }
    }

    /// Whether the player knows the card at `(pile, index)`.
    pub fn is_known(&self, pile: usize, index: usize) -> bool {
        self.known
            .get(pile)
            .and_then(|p| p.get(index))
            .copied()
            .unwrap_or(false)
    }

    /// Number of face-down cards whose identities are currently unknown to the player.
    pub fn unknown_count(&self, state: &State) -> usize {
        state
            .piles
            .iter()
            .enumerate()
            .map(|(p, pile)| {
                pile.iter()
                    .enumerate()
                    .filter(|&(i, c)| !c.is_face_up() && !self.is_known(p, i))
                    .count()
            })
            .sum()
    }

    /// Play `step` on `state` and update the belief state exactly from the resulting journal.
    pub fn play_step(
        &mut self,
        game: &Game,
        state: &mut State,
        step: &Step,
    ) -> Result<(), IllegalStep> {
        let mv = game
            .step_to_move(state, step)
            .ok_or_else(|| IllegalStep(step.clone()))?;
        self.apply_move(game, state, mv);
        Ok(())
    }

    pub(crate) fn apply_move(&mut self, game: &Game, state: &mut State, mv: Move) {
        let mut journal = Vec::new();
        game.apply(state, mv, &mut journal);
        for op in &journal {
            match *op {
                Op::Shift { from, to, count } => {
                    let fp = from as usize;
                    let tp = to as usize;
                    let len = self.known[fp].len();
                    let start = len.saturating_sub(count as usize);
                    let tail: Vec<bool> = self.known[fp].drain(start..).collect();
                    self.known[tp].extend(tail);
                }
                Op::Pick { from, to, index } => {
                    let fp = from as usize;
                    let idx = index as usize;
                    let k = if idx < self.known[fp].len() {
                        self.known[fp].remove(idx)
                    } else {
                        false
                    };
                    self.known[to as usize].push(k);
                }
                Op::Turn {
                    from,
                    to,
                    count,
                    up,
                } => {
                    let fp = from as usize;
                    let tp = to as usize;
                    for _ in 0..count {
                        let k = self.known[fp].pop().unwrap_or(false);
                        self.known[tp].push(if up { true } else { k });
                    }
                }
                Op::Flip(_)
                | Op::Redeal
                | Op::SetBaseRank(_)
                | Op::SetLatch { .. }
                | Op::SetAux { .. } => {}
                Op::Shuffled(p) => {
                    // A random shuffle destroys knowledge of which card sits at which slot;
                    // any card that ends up face-up is re-marked known below.
                    self.known[p as usize].fill(false);
                }
                Op::Swap { pile, i, j } => {
                    let p = pile as usize;
                    let (a, b) = (i as usize, j as usize);
                    if a < self.known[p].len() && b < self.known[p].len() {
                        self.known[p].swap(a, b);
                    }
                }
                Op::SwapPiles(a, b) => {
                    self.known.swap(a as usize, b as usize);
                }
            }
        }
        // Any card currently face-up is always known.
        for (p, pile) in state.piles.iter().enumerate() {
            debug_assert_eq!(self.known[p].len(), pile.len());
            for (i, c) in pile.iter().enumerate() {
                if c.is_face_up() {
                    self.known[p][i] = true;
                }
            }
        }
    }
}

/// Recommend a next step without looking at face-down cards. `None` if no guess could be won
/// within the budget.
pub fn hint(game: &Game, state: &State, opts: &HintOptions) -> Option<Hint> {
    hints_inner(game, state, None, opts, None, None)
        .candidates
        .into_iter()
        .next()
}

/// Like [`hint`], keeping cards tracked as known in `belief` fixed instead of resampling them.
pub fn hint_with_belief(
    game: &Game,
    state: &State,
    belief: &BeliefState,
    opts: &HintOptions,
) -> Option<Hint> {
    hints_inner(game, state, Some(belief), opts, None, None)
        .candidates
        .into_iter()
        .next()
}

/// Like [`hint`], stopping early if `cancel` becomes `true`.
///
/// Checked between samples and periodically inside each underlying search. If cancelled after
/// some samples have already completed, returns the best recommendation from completed samples
/// (or `None` if none succeeded).
pub fn hint_with_cancel(
    game: &Game,
    state: &State,
    opts: &HintOptions,
    cancel: &AtomicBool,
) -> Option<Hint> {
    hints_inner(game, state, None, opts, Some(cancel), None)
        .candidates
        .into_iter()
        .next()
}

/// Like [`hint_with_belief`], stopping early if `cancel` becomes `true`.
pub fn hint_with_belief_and_cancel(
    game: &Game,
    state: &State,
    belief: &BeliefState,
    opts: &HintOptions,
    cancel: &AtomicBool,
) -> Option<Hint> {
    hints_inner(game, state, Some(belief), opts, Some(cancel), None)
        .candidates
        .into_iter()
        .next()
}

/// Like [`hint`], using an optional cooperative clock hook (`now_ms`) to enforce `timeout_ms`.
#[doc(hidden)]
pub fn hint_with_clock(
    game: &Game,
    state: &State,
    opts: &HintOptions,
    cancel: Option<&AtomicBool>,
    now_ms: Option<&(dyn Fn() -> u64 + Sync)>,
) -> Option<Hint> {
    hints_inner(game, state, None, opts, cancel, now_ms)
        .candidates
        .into_iter()
        .next()
}

/// Recommend up to [`HintOptions::max_candidates`] ranked next steps without looking at
/// face-down cards, along with sample outcome counts (solved / unsolvable / gave up).
pub fn hints(game: &Game, state: &State, opts: &HintOptions) -> HintReport {
    hints_inner(game, state, None, opts, None, None)
}

/// Like [`hints`], keeping cards tracked as known in `belief` fixed instead of resampling them.
pub fn hints_with_belief(
    game: &Game,
    state: &State,
    belief: &BeliefState,
    opts: &HintOptions,
) -> HintReport {
    hints_inner(game, state, Some(belief), opts, None, None)
}

/// Like [`hints`], stopping early if `cancel` becomes `true`.
pub fn hints_with_cancel(
    game: &Game,
    state: &State,
    opts: &HintOptions,
    cancel: &AtomicBool,
) -> HintReport {
    hints_inner(game, state, None, opts, Some(cancel), None)
}

/// Like [`hints_with_belief`], stopping early if `cancel` becomes `true`.
pub fn hints_with_belief_and_cancel(
    game: &Game,
    state: &State,
    belief: &BeliefState,
    opts: &HintOptions,
    cancel: &AtomicBool,
) -> HintReport {
    hints_inner(game, state, Some(belief), opts, Some(cancel), None)
}

/// Like [`hints`], using an optional cooperative clock hook (`now_ms`) to enforce `timeout_ms`.
#[doc(hidden)]
pub fn hints_with_clock(
    game: &Game,
    state: &State,
    opts: &HintOptions,
    cancel: Option<&AtomicBool>,
    now_ms: Option<&(dyn Fn() -> u64 + Sync)>,
) -> HintReport {
    hints_inner(game, state, None, opts, cancel, now_ms)
}

fn empty_report() -> HintReport {
    HintReport {
        candidates: Vec::new(),
        samples: 0,
        solved_samples: 0,
        unsolvable_samples: 0,
        gave_up_samples: 0,
    }
}

fn has_random_future(game: &Game) -> bool {
    game.rules().redeal.as_ref().is_some_and(|r| {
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
    })
}

fn step_info_gain(game: &Game, sample: &State, belief: &BeliefState, step: &Step) -> usize {
    let before = belief.unknown_count(sample);
    if before == 0 {
        return 0;
    }
    let mut s = sample.clone();
    let mut b = belief.clone();
    if b.play_step(game, &mut s, step).is_ok() {
        before.saturating_sub(b.unknown_count(&s))
    } else {
        0
    }
}

fn hints_inner(
    game: &Game,
    state: &State,
    belief: Option<&BeliefState>,
    opts: &HintOptions,
    cancel: Option<&AtomicBool>,
    now_ms: Option<&(dyn Fn() -> u64 + Sync)>,
) -> HintReport {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return empty_report();
    }
    let hidden: Vec<(usize, usize)> = state
        .piles
        .iter()
        .enumerate()
        .flat_map(|(p, pile)| {
            pile.iter()
                .enumerate()
                .filter(move |&(i, c)| !c.is_face_up() && !belief.is_some_and(|b| b.is_known(p, i)))
                .map(move |(i, _)| (p, i))
        })
        .collect();
    // A shuffling redeal makes the future unknown even with every card face up.
    let random_future = has_random_future(game);
    let samples = if hidden.is_empty() && !random_future {
        1
    } else {
        opts.samples.max(1)
    };
    let mut rng = Rng::new(opts.seed);
    let guess = |rng: &mut Rng| {
        let mut guess = state.clone();
        // Future shuffles are unknown too.
        if random_future {
            guess.seed = rng.next_u64();
        }
        let mut cards: Vec<_> = hidden.iter().map(|&(p, i)| state.piles[p][i]).collect();
        rng.shuffle(&mut cards);
        for (&(p, i), c) in hidden.iter().zip(cards) {
            guess.piles[p][i] = c;
        }
        guess
    };
    if game.is_scored() {
        return scored_hints(game, state, opts, samples, cancel, now_ms, || {
            guess(&mut rng)
        });
    }
    #[cfg(feature = "parallel")]
    enum SampleOutcome {
        Solved(Option<Step>),
        Unsolvable,
        GaveUp,
    }
    let mut votes: HashMap<String, (Step, u32)> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut tried = 0u32;
    let mut solved_samples = 0u32;
    let mut unsolvable_samples = 0u32;
    let mut gave_up_samples = 0u32;
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        const CHUNK: u32 = 256;
        let mut remaining = samples;
        while remaining > 0 {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                break;
            }
            let batch = remaining.min(CHUNK);
            remaining -= batch;
            let guesses: Vec<State> = (0..batch).map(|_| guess(&mut rng)).collect();
            let outcomes: Vec<Option<SampleOutcome>> = guesses
                .par_iter()
                .map(|g| {
                    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        return None;
                    }
                    let clock = now_ms.map(|f| f as &dyn Fn() -> u64);
                    let r = solve_with_clock(game, g, &opts.solve, cancel, clock);
                    let outcome = match r.outcome {
                        Outcome::Solved(moves) => {
                            SampleOutcome::Solved(game.steps(g, &moves).into_iter().next())
                        }
                        Outcome::Unsolvable => SampleOutcome::Unsolvable,
                        Outcome::GaveUp => SampleOutcome::GaveUp,
                    };
                    Some(outcome)
                })
                .collect();
            for item in outcomes {
                let Some(outcome) = item else {
                    continue;
                };
                tried += 1;
                match outcome {
                    SampleOutcome::Solved(step_opt) => {
                        solved_samples += 1;
                        if let Some(step) = step_opt {
                            let key = format!("{step:?}");
                            let e = votes.entry(key.clone()).or_insert_with(|| {
                                order.push(key);
                                (step, 0)
                            });
                            e.1 += 1;
                        }
                    }
                    SampleOutcome::Unsolvable => unsolvable_samples += 1,
                    SampleOutcome::GaveUp => gave_up_samples += 1,
                }
            }
        }
    }
    #[cfg(not(feature = "parallel"))]
    for _ in 0..samples {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            break;
        }
        let guess = guess(&mut rng);
        let clock = now_ms.map(|f| f as &dyn Fn() -> u64);
        let r = solve_with_clock(game, &guess, &opts.solve, cancel, clock);
        tried += 1;
        match r.outcome {
            Outcome::Solved(moves) => {
                solved_samples += 1;
                if let Some(step) = game.steps(&guess, &moves).into_iter().next() {
                    let key = format!("{step:?}");
                    let e = votes.entry(key.clone()).or_insert_with(|| {
                        order.push(key);
                        (step, 0)
                    });
                    e.1 += 1;
                }
            }
            Outcome::Unsolvable => unsolvable_samples += 1,
            Outcome::GaveUp => gave_up_samples += 1,
        }
    }
    // Most wins; optional info-gain tie-breaker; earliest found breaks remaining ties.
    let info_gains: HashMap<String, usize> = if opts.info_gain_tiebreak && order.len() > 1 {
        let base_belief = belief
            .cloned()
            .unwrap_or_else(|| BeliefState::from_state(state));
        let sample = guess(&mut rng);
        order
            .iter()
            .map(|k| {
                let gain = step_info_gain(game, &sample, &base_belief, &votes[k].0);
                (k.clone(), gain)
            })
            .collect()
    } else {
        HashMap::new()
    };
    let mut ranked: Vec<(usize, String)> = order.into_iter().enumerate().collect();
    ranked.sort_by(|(ia, ka), (ib, kb)| {
        votes[kb]
            .1
            .cmp(&votes[ka].1)
            .then_with(|| {
                if opts.info_gain_tiebreak {
                    let ga = info_gains.get(ka).copied().unwrap_or(0);
                    let gb = info_gains.get(kb).copied().unwrap_or(0);
                    gb.cmp(&ga)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| ia.cmp(ib))
    });
    let limit = opts.max_candidates.max(1);
    let candidates = ranked
        .into_iter()
        .take(limit)
        .filter_map(|(_, k)| {
            let (step, wins) = votes.remove(&k)?;
            Some(Hint {
                step,
                wins,
                samples: tried,
                score: None,
            })
        })
        .collect();
    HintReport {
        candidates,
        samples: tried,
        solved_samples,
        unsolvable_samples,
        gave_up_samples,
    }
}

/// Try every distinct next step on every guess; recommend the best average scores. `wins`
/// counts guesses where the step's best line reached the game's target score, if it has one.
fn scored_hints(
    game: &Game,
    state: &State,
    opts: &HintOptions,
    samples: u32,
    cancel: Option<&AtomicBool>,
    now_ms: Option<&(dyn Fn() -> u64 + Sync)>,
    mut guess: impl FnMut() -> State,
) -> HintReport {
    let moves = game.distinct_moves(state);
    match moves.as_slice() {
        [] => return empty_report(),
        // Nothing to choose between.
        [m] => {
            let candidates = game
                .steps(state, &[*m])
                .into_iter()
                .next()
                .map(|step| Hint {
                    step,
                    wins: 0,
                    samples: 0,
                    score: None,
                })
                .into_iter()
                .collect();
            return HintReport {
                candidates,
                samples: 0,
                solved_samples: 0,
                unsolvable_samples: 0,
                gave_up_samples: 0,
            };
        }
        _ => {}
    }
    let per = SolveOptions {
        max_states: (opts.solve.max_states / moves.len() as u64).max(1),
        ..opts.solve.clone()
    };
    let mut totals = vec![(0u64, 0u32); moves.len()];
    let mut completed = 0u32;
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        const CHUNK: u32 = 256;
        let mut remaining = samples;
        while remaining > 0 {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                break;
            }
            let batch = remaining.min(CHUNK);
            remaining -= batch;
            let guesses: Vec<State> = (0..batch).map(|_| guess()).collect();
            let results: Vec<Option<Vec<(u64, u32)>>> = guesses
                .par_iter()
                .map(|g| {
                    let mut scores = vec![(0u64, 0u32); moves.len()];
                    for (i, &m) in moves.iter().enumerate() {
                        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                            return None;
                        }
                        let mut s = g.clone();
                        if game.play(&mut s, m).is_err() {
                            continue;
                        }
                        let clock = now_ms.map(|f| f as &dyn Fn() -> u64);
                        let r = maximize_with_clock(game, &s, &per, cancel, clock);
                        scores[i].0 = r.score as u64;
                        if game.target_score().is_some_and(|t| r.score >= t) {
                            scores[i].1 = 1;
                        }
                    }
                    Some(scores)
                })
                .collect();
            for scores in results.into_iter().flatten() {
                for (t, &(sc, w)) in totals.iter_mut().zip(&scores) {
                    t.0 += sc;
                    t.1 += w;
                }
                completed += 1;
            }
        }
    }
    #[cfg(not(feature = "parallel"))]
    {
        let mut sample_scores = vec![(0u64, 0u32); moves.len()];
        'samples: for _ in 0..samples {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                break;
            }
            let g = guess();
            sample_scores.fill((0, 0));
            for (i, &m) in moves.iter().enumerate() {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    break 'samples;
                }
                let mut s = g.clone();
                if game.play(&mut s, m).is_err() {
                    continue;
                }
                let clock = now_ms.map(|f| f as &dyn Fn() -> u64);
                let r = maximize_with_clock(game, &s, &per, cancel, clock);
                sample_scores[i].0 = r.score as u64;
                if game.target_score().is_some_and(|t| r.score >= t) {
                    sample_scores[i].1 = 1;
                }
            }
            for (t, &(sc, w)) in totals.iter_mut().zip(&sample_scores) {
                t.0 += sc;
                t.1 += w;
            }
            completed += 1;
        }
    }
    if completed == 0 {
        return empty_report();
    }
    // Highest total; the earliest step breaks ties.
    let mut order: Vec<usize> = (0..moves.len()).collect();
    order.sort_by(|&a, &b| totals[b].0.cmp(&totals[a].0).then_with(|| a.cmp(&b)));
    let limit = opts.max_candidates.max(1);
    let candidates = order
        .into_iter()
        .take(limit)
        .filter_map(|i| {
            let (total, wins) = totals[i];
            let step = game.steps(state, &[moves[i]]).into_iter().next()?;
            Some(Hint {
                step,
                wins,
                samples: completed,
                score: Some(total as f64 / completed as f64),
            })
        })
        .collect();
    HintReport {
        candidates,
        samples: completed,
        solved_samples: completed,
        unsolvable_samples: 0,
        gave_up_samples: 0,
    }
}

/// Non-peeking playout policy tier for evaluating the imperfect-information gap.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FairPlayPolicy {
    /// L0: Fast non-peeking heuristic playout (same engine as deal grading).
    Heuristic,
    /// L1: Determinized PIMC (`hints`) resampling every face-down card on each move.
    Pimc,
    /// L2: Belief-aware PIMC tracking previously revealed cards across stock/waste cycles
    /// and breaking ties by information gain.
    BeliefPimc,
}

/// Configuration for [`play_fair`].
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
#[non_exhaustive]
pub struct FairPlayOptions {
    pub policy: FairPlayPolicy,
    /// Hint options used by `Pimc` and `BeliefPimc` policies.
    pub hint: HintOptions,
    /// RNG seed for deterministic playouts.
    pub seed: u64,
    /// Safety cap on total steps taken during a playout (default 500).
    pub max_steps: usize,
}

impl Default for FairPlayOptions {
    fn default() -> Self {
        Self {
            policy: FairPlayPolicy::BeliefPimc,
            hint: HintOptions {
                samples: 16,
                solve: SolveOptions {
                    max_states: 25_000,
                    shorten: false,
                    ..SolveOptions::default()
                },
                max_candidates: 8,
                ..HintOptions::default()
            },
            seed: 0,
            max_steps: 500,
        }
    }
}

impl FairPlayOptions {
    pub fn policy(mut self, policy: FairPlayPolicy) -> Self {
        self.policy = policy;
        self
    }

    pub fn hint(mut self, hint: HintOptions) -> Self {
        self.hint = hint;
        self
    }

    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    pub fn max_steps(mut self, max_steps: usize) -> Self {
        self.max_steps = max_steps;
        self
    }
}

/// Outcome of a single non-peeking playout from [`play_fair`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct FairPlayResult {
    pub won: bool,
    pub steps: usize,
    /// Number of PIMC hint queries performed (`0` for `Heuristic`).
    pub decisions: usize,
}

fn state_fingerprint(s: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in &s.piles {
        p.len().hash(&mut h);
        for c in p {
            c.hash(&mut h);
        }
    }
    s.redeals_used.hash(&mut h);
    s.base_rank.hash(&mut h);
    s.aux.hash(&mut h);
    h.finish()
}

/// Play a full deal without peeking at hidden cards under the requested [`FairPlayPolicy`].
pub fn play_fair(game: &Game, start: &State, opts: &FairPlayOptions) -> FairPlayResult {
    play_fair_with_cancel(game, start, opts, None)
}

/// Like [`play_fair`], stopping early if `cancel` becomes `true`.
pub fn play_fair_with_cancel(
    game: &Game,
    start: &State,
    opts: &FairPlayOptions,
    cancel: Option<&AtomicBool>,
) -> FairPlayResult {
    if game.is_won(start) {
        return FairPlayResult {
            won: true,
            steps: 0,
            decisions: 0,
        };
    }
    if opts.policy == FairPlayPolicy::Heuristic {
        let won = run_playouts(game, start, 1, opts.seed, cancel) > 0;
        return FairPlayResult {
            won,
            steps: 0,
            decisions: 0,
        };
    }

    let use_belief = opts.policy == FairPlayPolicy::BeliefPimc;
    let random_future = has_random_future(game);
    let mut state = start.clone();
    let mut belief = BeliefState::from_state(&state);
    let mut visited: HashSet<u64> = HashSet::new();
    visited.insert(state_fingerprint(&state));

    let mut steps = 0usize;
    let mut decisions = 0usize;
    let mut hint_opts = opts.hint.clone();
    hint_opts.max_candidates = hint_opts.max_candidates.max(8);
    hint_opts.info_gain_tiebreak = use_belief;

    while steps < opts.max_steps {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            break;
        }
        // Apply sound, visible-only forced foundation moves first.
        let forced = safe_steps(game, &state);
        if !forced.is_empty() {
            for step in forced {
                if steps >= opts.max_steps {
                    break;
                }
                if belief.play_step(game, &mut state, &step).is_err() {
                    break;
                }
                steps += 1;
                visited.insert(state_fingerprint(&state));
            }
            if game.is_won(&state) {
                return FairPlayResult {
                    won: true,
                    steps,
                    decisions,
                };
            }
            if steps >= opts.max_steps {
                break;
            }
        }

        // If all cards are known to this policy (and no future shuffle exists), solve directly.
        let all_known = if use_belief {
            belief.unknown_count(&state) == 0
        } else {
            state.piles.iter().all(|p| p.iter().all(|c| c.is_face_up()))
        };
        if all_known && !random_future {
            decisions += 1;
            let r = solve_with_clock(game, &state, &hint_opts.solve, cancel, None);
            if let Outcome::Solved(moves) = r.outcome {
                let tail_steps = game.steps(&state, &moves);
                return FairPlayResult {
                    won: true,
                    steps: steps + tail_steps.len(),
                    decisions,
                };
            }
            return FairPlayResult {
                won: false,
                steps,
                decisions,
            };
        }

        hint_opts.seed = opts
            .seed
            .wrapping_add((decisions as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        decisions += 1;
        let report = hints_inner(
            game,
            &state,
            use_belief.then_some(&belief),
            &hint_opts,
            cancel,
            None,
        );

        let mut chosen: Option<Step> = None;
        for cand in report.candidates {
            let mut probe = state.clone();
            if game.play_step(&mut probe, &cand.step).is_ok()
                && !visited.contains(&state_fingerprint(&probe))
            {
                chosen = Some(cand.step);
                break;
            }
        }
        // If PIMC found no non-revisiting winning line within budget, fall back to a leak-proof
        // visible-only heuristic step on a randomly determinized sample of unknown cards.
        if chosen.is_none() {
            let mut rng = Rng::new(hint_opts.seed ^ 0x517c_c1b7_2722_0a95);
            let mut sample = state.clone();
            if random_future {
                sample.seed = rng.next_u64();
            }
            let belief_ref = &belief;
            let unknown_slots: Vec<(usize, usize)> = state
                .piles
                .iter()
                .enumerate()
                .flat_map(|(p, pile)| {
                    pile.iter()
                        .enumerate()
                        .filter(move |&(i, c)| {
                            !c.is_face_up() && !(use_belief && belief_ref.is_known(p, i))
                        })
                        .map(move |(i, _)| (p, i))
                })
                .collect();
            let mut cards: Vec<_> = unknown_slots
                .iter()
                .map(|&(p, i)| state.piles[p][i])
                .collect();
            rng.shuffle(&mut cards);
            for (&(p, i), c) in unknown_slots.iter().zip(cards) {
                sample.piles[p][i] = c;
            }
            let mut fallback = rank_visible_moves(game, &sample);
            if use_belief && fallback.len() > 1 {
                let gains: Vec<usize> = fallback
                    .iter()
                    .map(|(st, _)| step_info_gain(game, &sample, &belief, st))
                    .collect();
                let mut order: Vec<usize> = (0..fallback.len()).collect();
                order.sort_by(|&a, &b| {
                    fallback[a]
                        .1
                        .cmp(&fallback[b].1)
                        .then_with(|| gains[b].cmp(&gains[a]))
                        .then_with(|| a.cmp(&b))
                });
                fallback = order.into_iter().map(|i| fallback[i].clone()).collect();
            }
            for (step, _) in fallback {
                let mut probe = state.clone();
                if game.play_step(&mut probe, &step).is_ok()
                    && !visited.contains(&state_fingerprint(&probe))
                {
                    chosen = Some(step);
                    break;
                }
            }
        }
        let Some(step) = chosen else {
            break;
        };
        if belief.play_step(game, &mut state, &step).is_err() {
            break;
        }
        steps += 1;
        visited.insert(state_fingerprint(&state));
        if game.is_won(&state) {
            return FairPlayResult {
                won: true,
                steps,
                decisions,
            };
        }
    }

    FairPlayResult {
        won: game.is_won(&state),
        steps,
        decisions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;

    #[test]
    fn hint_random_future_and_budget_exhaustion() {
        // La Belle Lucie has a shuffling redeal, so even with all cards face up it samples.
        let g = Game::new(presets::la_belle_lucie()).unwrap();
        let s = g.deal(1);
        let opts = HintOptions::default()
            .samples(2)
            .seed(7)
            .solve(SolveOptions::default().max_states(5_000));
        if let Some(h) = hint(&g, &s, &opts) {
            assert_eq!(h.samples, 2);
            assert!(h.wins >= 1);
        }

        // Tiny budget on an unsolved position yields None.
        let fc = Game::new(presets::freecell()).unwrap();
        let fs = fc.deal(1);
        let tiny = HintOptions::default().solve(SolveOptions::default().max_states(1));
        assert!(hint(&fc, &fs, &tiny).is_none());
    }

    #[test]
    fn scored_hint_edge_cases() {
        let g = Game::new(presets::poker_squares()).unwrap();
        let mut s = g.deal(1);
        // Play 25 cards to leave 0 legal moves.
        let mut plays = 0;
        while plays < 25 {
            let moves = g.distinct_moves(&s);
            if moves.is_empty() {
                break;
            }
            g.play(&mut s, moves[0]).unwrap();
            plays += 1;
        }
        assert!(hint(&g, &s, &HintOptions::default()).is_none());

        // Back up by 1 card (24 placed -> only 1 empty cell left, so 1 distinct move).
        let mut s24 = g.deal(1);
        for _ in 0..24 {
            let m = g.distinct_moves(&s24)[0];
            g.play(&mut s24, m).unwrap();
        }
        let h = hint(&g, &s24, &HintOptions::default()).expect("single forced move");
        assert_eq!(h.samples, 0);
        assert_eq!(h.score, None);
    }

    #[test]
    fn hint_with_cancel_stops_immediately() {
        let cancel = AtomicBool::new(true);
        let kl = Game::new(presets::klondike1()).unwrap();
        let ks = kl.deal(1);
        assert!(hint_with_cancel(&kl, &ks, &HintOptions::default(), &cancel).is_none());

        let ps = Game::new(presets::poker_squares()).unwrap();
        let pstate = ps.deal(1);
        assert!(hint_with_cancel(&ps, &pstate, &HintOptions::default(), &cancel).is_none());
    }

    #[test]
    fn hint_is_deterministic_across_repeated_calls() {
        let kl = Game::new(presets::klondike1()).unwrap();
        let ks = kl.deal(2);
        let opts = HintOptions::default()
            .samples(4)
            .seed(42)
            .solve(SolveOptions::default().max_states(10_000));
        let h1 = hint(&kl, &ks, &opts);
        let h2 = hint(&kl, &ks, &opts);
        assert_eq!(h1, h2);
    }

    #[test]
    fn scored_hint_is_deterministic_across_repeated_calls() {
        let ps = Game::new(presets::poker_squares()).unwrap();
        let mut s = ps.deal(5);
        for i in 0..3 {
            let to = ps.pile_index("tableau", i * 6).unwrap();
            let from = ps.pile_index("waste", 0).unwrap();
            ps.play(
                &mut s,
                crate::game::Move::new(crate::game::Action::Transfer { from, to, count: 1 }),
            )
            .unwrap();
        }
        let opts = HintOptions::default()
            .samples(4)
            .seed(11)
            .solve(SolveOptions::default().max_states(2_000));
        let h1 = hint(&ps, &s, &opts);
        let h2 = hint(&ps, &s, &opts);
        assert_eq!(h1, h2);
        assert!(h1.is_some());
    }

    #[test]
    fn hints_returns_ranked_candidates_and_outcome_counts() {
        // Scored game returns multiple ranked candidates sorted by average score.
        let ps = Game::new(presets::poker_squares()).unwrap();
        let mut s = ps.deal(5);
        for i in 0..3 {
            let to = ps.pile_index("tableau", i * 6).unwrap();
            let from = ps.pile_index("waste", 0).unwrap();
            ps.play(
                &mut s,
                crate::game::Move::new(crate::game::Action::Transfer { from, to, count: 1 }),
            )
            .unwrap();
        }
        let opts = HintOptions::default()
            .samples(3)
            .seed(11)
            .max_candidates(3)
            .solve(SolveOptions::default().max_states(1_000));
        let report = hints(&ps, &s, &opts);
        assert_eq!(report.samples, 3);
        assert_eq!(report.solved_samples, 3);
        assert!(report.candidates.len() >= 2);
        assert!(report.candidates.len() <= 3);
        // Candidates are sorted non-increasing by average score.
        for pair in report.candidates.windows(2) {
            assert!(pair[0].score.unwrap() >= pair[1].score.unwrap());
        }
        assert_eq!(report.candidates[0], hint(&ps, &s, &opts).unwrap());

        // Tiny budget on FreeCell records gave_up_samples accurately.
        let fc = Game::new(presets::freecell()).unwrap();
        let fs = fc.deal(1);
        let tiny = HintOptions::default().solve(SolveOptions::default().max_states(1));
        let r = hints(&fc, &fs, &tiny);
        assert!(r.candidates.is_empty());
        assert_eq!(r.samples, 1);
        assert_eq!(r.gave_up_samples, 1);
        assert_eq!(r.solved_samples, 0);
    }

    #[test]
    fn belief_state_tracks_recycled_stock_cards() {
        let g = Game::new(presets::klondike1()).unwrap();
        let mut s = g.deal(1);
        let mut b = BeliefState::from_state(&s);
        let stock = g.pile_index("stock", 0).unwrap() as usize;
        let initial_stock_len = s.piles[stock].len();
        assert_eq!(initial_stock_len, 24);
        // Initially all 24 stock cards are face-down and unknown.
        for i in 0..initial_stock_len {
            assert!(!b.is_known(stock, i));
        }
        // Deal all 24 cards to waste (seeing every one face-up), then recycle back to stock.
        for _ in 0..initial_stock_len {
            b.play_step(&g, &mut s, &Step::Deal).unwrap();
        }
        assert!(s.piles[stock].is_empty());
        b.play_step(&g, &mut s, &Step::Redeal).unwrap();
        assert_eq!(s.piles[stock].len(), initial_stock_len);
        // Every card in stock is face-down again, yet now known to BeliefState!
        for (i, c) in s.piles[stock].iter().enumerate() {
            assert!(!c.is_face_up());
            assert!(b.is_known(stock, i));
        }
        // Tableau face-down cards remain unknown.
        let tab1 = g.pile_index("tableau", 1).unwrap() as usize;
        assert!(!b.is_known(tab1, 0));
    }

    #[test]
    fn belief_state_forgets_shuffled_stock_cards() {
        let mut rules = presets::klondike1();
        rules.stock.as_mut().unwrap().redeal_shuffle = true;
        let g = Game::new(rules).unwrap();
        let mut s = g.deal(1);
        let mut b = BeliefState::from_state(&s);
        let stock = g.pile_index("stock", 0).unwrap() as usize;
        let initial_stock_len = s.piles[stock].len();
        for _ in 0..initial_stock_len {
            b.play_step(&g, &mut s, &Step::Deal).unwrap();
        }
        assert!(s.piles[stock].is_empty());
        b.play_step(&g, &mut s, &Step::Redeal).unwrap();
        assert_eq!(s.piles[stock].len(), initial_stock_len);
        // After a shuffle redeal, face-down stock positions must be forgotten.
        for (i, c) in s.piles[stock].iter().enumerate() {
            assert!(!c.is_face_up());
            assert!(
                !b.is_known(stock, i),
                "slot {i} in shuffled stock leaked as known"
            );
        }
    }

    #[test]
    fn play_fair_policies_run_cleanly() {
        let g = Game::new(presets::klondike1()).unwrap();
        let s = g.deal(1);
        let l0 = play_fair(
            &g,
            &s,
            &FairPlayOptions::default()
                .policy(FairPlayPolicy::Heuristic)
                .seed(1),
        );
        let l0_b = play_fair(
            &g,
            &s,
            &FairPlayOptions::default()
                .policy(FairPlayPolicy::Heuristic)
                .seed(1),
        );
        assert_eq!(l0, l0_b);

        let fast_hint = HintOptions::default()
            .samples(2)
            .solve(SolveOptions::default().max_states(2_000));
        let l1 = play_fair(
            &g,
            &s,
            &FairPlayOptions::default()
                .policy(FairPlayPolicy::Pimc)
                .hint(fast_hint.clone())
                .max_steps(15)
                .seed(1),
        );
        let l2 = play_fair(
            &g,
            &s,
            &FairPlayOptions::default()
                .policy(FairPlayPolicy::BeliefPimc)
                .hint(fast_hint)
                .max_steps(15)
                .seed(1),
        );
        assert!(l1.won || l1.steps <= 15);
        assert!(l2.won || l2.steps <= 15);
    }
}
