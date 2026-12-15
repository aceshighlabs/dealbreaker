use std::sync::atomic::{AtomicBool, Ordering};

use crate::game::{Action, Game, State};
use crate::rules::PileKind;

use super::{solve_with_clock, Ctx, Outcome, SolveOptions, SolveResult, Stop};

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

/// Build a strictly weaker (monotonically easier) relaxation of `game` for sound unsolvability
/// proving, when one exists. Currently relaxes Draw-`k` / finite-redeal stock-to-waste games
/// (such as Klondike Draw-3 or Vegas) to Draw-1 with unlimited redeals, unlocking multiset
/// talon hashing (`free_draw1_talon`).
fn stock_draw1_relaxation(game: &Game) -> Option<Game> {
    if game.hooks.is_some()
        || game.score.is_some()
        || game.aux.is_some()
        || game.redeal.is_some()
        || !matches!(game.win, crate::game::Win::AllOnFoundations)
    {
        return None;
    }
    let st = game.stock.as_ref()?;
    if st.target_kind != crate::rules::PileKind::Waste {
        return None;
    }
    // Only useful if the original game is strictly tighter than Draw-1 unlimited.
    if st.count <= 1 && st.redeals == u32::MAX {
        return None;
    }
    if st.redeal_shuffle
        || st.redeal_reverse
        || st.redeal_flip_stock
        || st.redeal_gather_only
        || st.redeal_deal_all_alternating
        || st.redeal_redistribute_reverse
        || st.redeal_waste_onto_group
        || !st.redeal_from_groups.is_empty()
        || st.bookend.is_some()
        || st.sweep_to_discard_round1.is_some()
        || st.sweep_group_on_waste.is_some()
        || st.sweep_scratch.is_some()
        || st.fan_rows.is_some()
        || st.can_deal_cond.is_some()
        || st.max_deals.is_some()
        || st.bonus_redeals.is_some()
        || !st.count_per_round.is_empty()
        || st.final_to.is_some()
        || st.final_split_to.is_some()
        || st.final_also_to.is_some()
        || st.fill_empty_or_reshuffle
        || st.reshuffle_at_counter.is_some()
        || st.auto
        || st.only_when_target_empty
        || st.redeal_bottom_count_from.is_some()
        || st.top_up_group_to.is_some()
        || !st.divert_ranks.is_empty()
        || st.deal_after_play_to.is_some()
        || st.drop_to_before_deal.is_some()
    {
        return None;
    }
    let groups_ok = game.groups.iter().all(|gr| {
        gr.can_accept_cond.is_none()
            && gr.can_empty_accept_cond.is_none()
            && gr.can_leave_cond.is_none()
            && gr.flip_cond.is_none()
            && !gr.no_build_single_while_stock
            && gr.first_round_bans.is_empty()
            && gr.move_from_frontier.is_none()
    });
    if !groups_ok {
        return None;
    }
    let mut rules = game.rules().clone();
    if let Some(ref mut sr) = rules.stock {
        sr.count = 1;
        sr.unlimited_redeals = true;
        sr.redeals = 0;
    }
    Game::new(rules).ok()
}

/// Like [`crate::solve`], but if exact search gives up (`Outcome::GaveUp`), automatically tests
/// a strictly weaker relaxation (e.g., Draw-1 unlimited redeals for Draw-3 / finite-redeal
/// stock-to-waste games). If the strictly weaker game is proven `Outcome::Unsolvable`, the
/// original position is guaranteed `Outcome::Unsolvable`.
///
/// Any wall-clock `timeout_ms` in `opts` is shared across both passes; `max_states` caps each pass.
pub fn solve_with_relaxation(game: &Game, state: &State, opts: &SolveOptions) -> SolveResult {
    solve_with_relaxation_inner(game, state, opts, None)
}

/// Like [`solve_with_relaxation`], stopping early if `cancel` becomes `true`.
pub fn solve_with_relaxation_with_cancel(
    game: &Game,
    state: &State,
    opts: &SolveOptions,
    cancel: &AtomicBool,
) -> SolveResult {
    solve_with_relaxation_inner(game, state, opts, Some(cancel))
}

fn solve_with_relaxation_inner(
    game: &Game,
    state: &State,
    opts: &SolveOptions,
    cancel: Option<&AtomicBool>,
) -> SolveResult {
    #[cfg(not(target_arch = "wasm32"))]
    let started = std::time::Instant::now();
    let exact = solve_with_clock(game, state, opts, cancel, None);
    if !matches!(exact.outcome, Outcome::GaveUp)
        || cancel.is_some_and(|c| c.load(Ordering::Relaxed))
    {
        return exact;
    }
    let Some(relaxed_game) = stock_draw1_relaxation(game) else {
        return exact;
    };
    #[cfg(not(target_arch = "wasm32"))]
    let timeout_ms = match opts.timeout_ms {
        Some(limit_ms) => {
            let elapsed_ms = started.elapsed().as_millis() as u64;
            if elapsed_ms >= limit_ms {
                return exact;
            }
            Some(limit_ms - elapsed_ms)
        }
        None => None,
    };
    #[cfg(target_arch = "wasm32")]
    let timeout_ms = opts.timeout_ms;
    let relaxed_opts = SolveOptions {
        shorten: false,
        timeout_ms,
        ..opts.clone()
    };
    let mut relaxed_state = state.clone();
    relaxed_state.redeals_used = 0;
    let rel = solve_with_clock(&relaxed_game, &relaxed_state, &relaxed_opts, cancel, None);
    let total_states = exact.states.saturating_add(rel.states);
    match rel.outcome {
        Outcome::Unsolvable => SolveResult {
            outcome: Outcome::Unsolvable,
            states: total_states,
        },
        // Never claim Solved from a relaxed game!
        Outcome::Solved(_) | Outcome::GaveUp => SolveResult {
            outcome: Outcome::GaveUp,
            states: total_states,
        },
    }
}

#[cfg(test)]
mod relaxation_tests {
    use super::*;
    use crate::presets;

    #[test]
    fn relaxation_proves_unsolvable_draw3_deal() {
        let g3 = Game::new(presets::klondike3()).unwrap();
        let g1 = Game::new(presets::klondike1()).unwrap();
        // Find a Klondike Draw-1 unsolvable deal (hence also Draw-3 unsolvable).
        let mut found = None;
        for seed in 1..200u64 {
            let s = g1.deal(seed);
            let r = solve_with_clock(
                &g1,
                &s,
                &SolveOptions::default().max_states(50_000).shorten(false),
                None,
                None,
            );
            if matches!(r.outcome, Outcome::Unsolvable) {
                found = Some(seed);
                break;
            }
        }
        let seed = found.expect("at least one Draw-1 unsolvable seed in 1..200");
        let s3 = g3.deal(seed);
        // Give exact search a tiny budget so it gives up, then relaxation proves Unsolvable.
        let r = solve_with_relaxation(
            &g3,
            &s3,
            &SolveOptions::default().max_states(50_000).shorten(false),
        );
        assert!(matches!(r.outcome, Outcome::Unsolvable));
    }

    #[test]
    fn relaxation_skips_only_when_target_empty() {
        let mut rules = presets::klondike3();
        rules.stock.as_mut().unwrap().can_deal_if = Some(crate::rules::Cond::Empty(
            crate::rules::Target::Group("waste".into()),
        ));
        let g = Game::new(rules).unwrap();
        assert!(stock_draw1_relaxation(&g).is_none());
    }
}
