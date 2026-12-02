use std::sync::atomic::{AtomicBool, Ordering};

use crate::game::{Action, Game, State};
use crate::rules::PileKind;

use super::{solve_with_clock, Ctx, SolveOptions, Stop};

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
    last_winnable_inner(game, initial, history, opts, None, None)
}

/// Like [`last_winnable`], stopping early if `cancel` becomes `true`.
pub fn last_winnable_with_cancel(
    game: &Game,
    initial: &State,
    history: &[crate::game::Step],
    opts: &SolveOptions,
    cancel: &AtomicBool,
) -> Result<LastWinnable, crate::game::IllegalStep> {
    last_winnable_inner(game, initial, history, opts, Some(cancel), None)
}

/// Like [`last_winnable`], using an optional cooperative clock hook (`now_ms`) to enforce
/// `timeout_ms`.
#[doc(hidden)]
pub fn last_winnable_with_clock(
    game: &Game,
    initial: &State,
    history: &[crate::game::Step],
    opts: &SolveOptions,
    cancel: Option<&AtomicBool>,
    now_ms: Option<&dyn Fn() -> u64>,
) -> Result<LastWinnable, crate::game::IllegalStep> {
    last_winnable_inner(game, initial, history, opts, cancel, now_ms)
}

fn last_winnable_inner(
    game: &Game,
    initial: &State,
    history: &[crate::game::Step],
    opts: &SolveOptions,
    cancel: Option<&AtomicBool>,
    now_ms: Option<&dyn Fn() -> u64>,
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
        let r = solve_with_clock(game, &positions[idx], &check_opts, cancel, now_ms);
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
