//! PyO3 native extension module for Dealbreaker.
//!
//! All long-running search methods (`solve`, `best`, `hint`) release the Python GIL so
//! multiple threads can search concurrently, and periodically check Python signals so
//! `Ctrl-C` (`KeyboardInterrupt`) interrupts long searches.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex,
};
use std::time::Duration;

use dealbreaker::{
    autocomplete, find_deal_with_cancel, grade_with_cancel, hint_with_cancel, hints_with_cancel,
    last_winnable_with_cancel, maximize_with_cancel, microsoft_deal, presets, safe_steps,
    solve_with_cancel, Card, FindDealOptions, Game, GradeOptions, HintOptions, Outcome, Rules,
    SolveOptions, State, Step, Strategy,
};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use serde::Serialize;

const SIGNAL_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Run a potentially long-running search off the GIL while remaining responsive to both
/// `Ctrl-C` (`KeyboardInterrupt`) and an optional [`CancelToken`].
fn run_interruptible<T, F>(
    py: Python<'_>,
    user_cancel: Option<Arc<AtomicBool>>,
    f: F,
) -> PyResult<T>
where
    T: Send,
    F: FnOnce(&AtomicBool) -> T + Send,
{
    py.check_signals()?;

    let cancel = AtomicBool::new(
        user_cancel
            .as_ref()
            .is_some_and(|u| u.load(Ordering::Relaxed)),
    );
    let done = (Mutex::new(false), Condvar::new());

    std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let res = f(&cancel);
            let (lock, cvar) = &done;
            *lock.lock().unwrap() = true;
            cvar.notify_one();
            res
        });

        let mut interrupted: Option<PyErr> = None;
        loop {
            let finished = py.detach(|| {
                let (lock, cvar) = &done;
                let guard = lock.lock().unwrap();
                if *guard {
                    return true;
                }
                let (guard, _) = cvar.wait_timeout(guard, SIGNAL_POLL_INTERVAL).unwrap();
                *guard
            });

            if finished {
                break;
            }

            if let Some(ref u) = user_cancel {
                if u.load(Ordering::Relaxed) {
                    cancel.store(true, Ordering::Relaxed);
                }
            }

            if let Err(err) = py.check_signals() {
                cancel.store(true, Ordering::Relaxed);
                interrupted = Some(err);
                break;
            }
        }

        // Release the GIL while waiting for the worker thread to finish winding down.
        let result = py.detach(|| handle.join());

        if let Some(err) = interrupted {
            return Err(err);
        }
        match result {
            Ok(val) => Ok(val),
            Err(payload) => std::panic::resume_unwind(payload),
        }
    })
}

fn py_err(e: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(e.to_string())
}

fn to_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("serializable")
}

fn parse_strategy(s: &str) -> PyResult<Strategy> {
    match s {
        "auto" => Ok(Strategy::Auto),
        "depth_first" | "depth-first" | "dfs" => Ok(Strategy::DepthFirst),
        "best_first" | "best-first" | "bfs" => Ok(Strategy::BestFirst),
        other => Err(py_err(format!("unknown strategy {other:?}"))),
    }
}

fn build_solve_opts(
    max_states: u64,
    strategy: &str,
    timeout_ms: Option<u64>,
    autoplay: bool,
    shorten: bool,
) -> PyResult<SolveOptions> {
    let mut opts = SolveOptions::default()
        .max_states(max_states)
        .strategy(parse_strategy(strategy)?)
        .autoplay(autoplay)
        .shorten(shorten);
    if let Some(ms) = timeout_ms {
        opts = opts.timeout_ms(ms);
    }
    Ok(opts)
}

#[derive(Serialize)]
struct SolveOut {
    outcome: &'static str,
    states: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    steps: Option<Vec<Step>>,
}

/// Return all built-in presets as a JSON string: `[{"id": "...", "name": "..."}, ...]`.
#[pyfunction]
fn presets_json() -> String {
    let v: Vec<_> = presets::PRESETS
        .iter()
        .map(|p| serde_json::json!({ "id": p.id, "name": (p.rules)().name }))
        .collect();
    to_json(&v)
}

/// Format a single step JSON object as human-readable text (e.g. `"tableau 4 -> cell 1"`).
#[pyfunction]
fn format_step_json(step_json: &str) -> PyResult<String> {
    let step: Step = serde_json::from_str(step_json).map_err(py_err)?;
    Ok(step.to_string())
}

/// Cooperative cancellation token shared with `solve`, `best`, or `hint`.
///
/// Safe to pass to a search running on one thread and trigger via `cancel()` from another.
#[pyclass]
struct CancelToken {
    flag: Arc<AtomicBool>,
}

#[pymethods]
impl CancelToken {
    #[new]
    fn new() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Signal cancellation to any search using this token.
    fn cancel(&self) {
        self.flag.store(true, Ordering::Relaxed);
    }

    /// Reset the token so it can be reused for another search.
    fn reset(&self) {
        self.flag.store(false, Ordering::Relaxed);
    }

    /// Whether cancellation has been triggered.
    #[getter]
    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }
}

#[pyclass(name = "_Solver")]
struct NativeSolver {
    game: Game,
}

impl NativeSolver {
    fn parse_state(&self, state_json: &str) -> PyResult<State> {
        self.game.state_from_json(state_json).map_err(py_err)
    }
}

#[pymethods]
impl NativeSolver {
    #[new]
    fn new(rules_json: &str) -> PyResult<Self> {
        let rules = Rules::from_json(rules_json).map_err(py_err)?;
        Ok(NativeSolver {
            game: Game::new(rules).map_err(py_err)?,
        })
    }

    #[staticmethod]
    fn from_preset(id: &str) -> PyResult<Self> {
        let rules = presets::preset(id).ok_or_else(|| py_err(format!("no preset {id:?}")))?;
        Ok(NativeSolver {
            game: Game::new(rules).map_err(py_err)?,
        })
    }

    #[staticmethod]
    fn from_preset_with(id: &str, patch_json: &str) -> PyResult<Self> {
        let rules = presets::preset(id)
            .ok_or_else(|| py_err(format!("no preset {id:?}")))?
            .patch_json(patch_json)
            .map_err(py_err)?;
        Ok(NativeSolver {
            game: Game::new(rules).map_err(py_err)?,
        })
    }

    fn rules_json(&self) -> String {
        self.game.rules().to_json()
    }

    fn deal_json(&self, seed: u64) -> String {
        self.game.state_to_json(&self.game.deal(seed))
    }

    fn deal_microsoft_json(&self, n: u32) -> PyResult<String> {
        let s = self.game.deal_ordered(&microsoft_deal(n)).map_err(py_err)?;
        Ok(self.game.state_to_json(&s))
    }

    fn deal_ordered_json(&self, cards: Vec<String>) -> PyResult<String> {
        let parsed: Vec<Card> = cards
            .iter()
            .map(|c| c.parse::<Card>().map_err(py_err))
            .collect::<PyResult<_>>()?;
        let s = self.game.deal_ordered(&parsed).map_err(py_err)?;
        Ok(self.game.state_to_json(&s))
    }

    fn validate_json(&self, state_json: &str) -> PyResult<()> {
        self.parse_state(state_json)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (state_json, max_states=2_000_000, strategy="auto", timeout_ms=None, autoplay=true, shorten=true, cancel=None))]
    fn solve_json(
        &self,
        py: Python<'_>,
        state_json: &str,
        max_states: u64,
        strategy: &str,
        timeout_ms: Option<u64>,
        autoplay: bool,
        shorten: bool,
        cancel: Option<&Bound<'_, CancelToken>>,
    ) -> PyResult<String> {
        let s = self.parse_state(state_json)?;
        let opts = build_solve_opts(max_states, strategy, timeout_ms, autoplay, shorten)?;
        let flag = cancel.map(|c| Arc::clone(&c.borrow().flag));
        let game = &self.game;
        run_interruptible(py, flag, |stop| {
            let r = solve_with_cancel(game, &s, &opts, stop);
            let steps = match &r.outcome {
                Outcome::Solved(m) => Some(game.steps(&s, m)),
                _ => None,
            };
            to_json(&SolveOut {
                outcome: r.outcome.label(),
                states: r.states,
                steps,
            })
        })
    }

    #[pyo3(signature = (state_json, max_states=2_000_000, strategy="auto", timeout_ms=None, cancel=None))]
    fn best_json(
        &self,
        py: Python<'_>,
        state_json: &str,
        max_states: u64,
        strategy: &str,
        timeout_ms: Option<u64>,
        cancel: Option<&Bound<'_, CancelToken>>,
    ) -> PyResult<String> {
        let s = self.parse_state(state_json)?;
        let opts = build_solve_opts(max_states, strategy, timeout_ms, true, true)?;
        let flag = cancel.map(|c| Arc::clone(&c.borrow().flag));
        let game = &self.game;
        run_interruptible(py, flag, |stop| {
            let r = maximize_with_cancel(game, &s, &opts, stop);
            to_json(&serde_json::json!({
                "score": r.score,
                "proven": r.proven,
                "states": r.states,
                "steps": game.steps(&s, &r.moves),
            }))
        })
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (state_json, samples=16, seed=0, max_states=100_000, strategy="auto", timeout_ms=None, autoplay=true, shorten=true, cancel=None))]
    fn hint_json(
        &self,
        py: Python<'_>,
        state_json: &str,
        samples: u32,
        seed: u64,
        max_states: u64,
        strategy: &str,
        timeout_ms: Option<u64>,
        autoplay: bool,
        shorten: bool,
        cancel: Option<&Bound<'_, CancelToken>>,
    ) -> PyResult<String> {
        let s = self.game.hint_state_from_json(state_json).map_err(py_err)?;
        let solve_opts = build_solve_opts(max_states, strategy, timeout_ms, autoplay, shorten)?;
        let opts = HintOptions::default()
            .samples(samples)
            .seed(seed)
            .solve(solve_opts);
        let flag = cancel.map(|c| Arc::clone(&c.borrow().flag));
        let game = &self.game;
        run_interruptible(py, flag, |stop| {
            let h = hint_with_cancel(game, &s, &opts, stop);
            to_json(&h)
        })
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (state_json, samples=16, seed=0, max_candidates=3, max_states=100_000, strategy="auto", timeout_ms=None, autoplay=true, shorten=true, cancel=None))]
    fn hints_json(
        &self,
        py: Python<'_>,
        state_json: &str,
        samples: u32,
        seed: u64,
        max_candidates: usize,
        max_states: u64,
        strategy: &str,
        timeout_ms: Option<u64>,
        autoplay: bool,
        shorten: bool,
        cancel: Option<&Bound<'_, CancelToken>>,
    ) -> PyResult<String> {
        let s = self.game.hint_state_from_json(state_json).map_err(py_err)?;
        let solve_opts = build_solve_opts(max_states, strategy, timeout_ms, autoplay, shorten)?;
        let opts = HintOptions::default()
            .samples(samples)
            .seed(seed)
            .max_candidates(max_candidates)
            .solve(solve_opts);
        let flag = cancel.map(|c| Arc::clone(&c.borrow().flag));
        let game = &self.game;
        run_interruptible(py, flag, |stop| {
            let r = hints_with_cancel(game, &s, &opts, stop);
            to_json(&r)
        })
    }

    #[pyo3(signature = (state_json, options_json=None, cancel=None))]
    fn grade_json(
        &self,
        py: Python<'_>,
        state_json: &str,
        options_json: Option<&str>,
        cancel: Option<&Bound<'_, CancelToken>>,
    ) -> PyResult<String> {
        let s = self.parse_state(state_json)?;
        let opts: GradeOptions = match options_json.map(str::trim) {
            None | Some("") => GradeOptions::default(),
            Some(j) => serde_json::from_str(j).map_err(py_err)?,
        };
        let flag = cancel.map(|c| Arc::clone(&c.borrow().flag));
        let game = &self.game;
        run_interruptible(py, flag, |stop| to_json(&grade_with_cancel(game, &s, &opts, stop)))
    }

    #[pyo3(signature = (options_json=None, cancel=None))]
    fn find_deal_json(
        &self,
        py: Python<'_>,
        options_json: Option<&str>,
        cancel: Option<&Bound<'_, CancelToken>>,
    ) -> PyResult<String> {
        let opts: FindDealOptions = match options_json.map(str::trim) {
            None | Some("") => FindDealOptions::default(),
            Some(j) => serde_json::from_str(j).map_err(py_err)?,
        };
        let flag = cancel.map(|c| Arc::clone(&c.borrow().flag));
        let game = &self.game;
        run_interruptible(py, flag, |stop| {
            to_json(&find_deal_with_cancel(game, &opts, stop))
        })
    }

    fn safe_steps_json(&self, state_json: &str) -> PyResult<String> {
        let s = self.parse_state(state_json)?;
        Ok(to_json(&safe_steps(&self.game, &s)))
    }

    fn autocomplete_json(&self, state_json: &str) -> PyResult<String> {
        let s = self.parse_state(state_json)?;
        Ok(to_json(&autocomplete(&self.game, &s)))
    }

    fn describe_step_json(&self, state_json: &str, step_json: &str) -> PyResult<String> {
        let s = self.parse_state(state_json)?;
        let step: Step = serde_json::from_str(step_json).map_err(py_err)?;
        let (details, next) = self.game.describe_step(&s, &step).map_err(py_err)?;
        Ok(to_json(&serde_json::json!({
            "details": details,
            "state": self.game.state_to_data(&next),
        })))
    }

    fn describe_steps_json(&self, state_json: &str, steps_json: &str) -> PyResult<String> {
        let s = self.parse_state(state_json)?;
        let steps: Vec<Step> = serde_json::from_str(steps_json).map_err(py_err)?;
        let details = self.game.describe_steps(&s, &steps).map_err(py_err)?;
        Ok(to_json(&details))
    }

    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (state_json, history_json, max_states=2_000_000, strategy="auto", timeout_ms=None, autoplay=true, cancel=None))]
    fn last_winnable_json(
        &self,
        py: Python<'_>,
        state_json: &str,
        history_json: &str,
        max_states: u64,
        strategy: &str,
        timeout_ms: Option<u64>,
        autoplay: bool,
        cancel: Option<&Bound<'_, CancelToken>>,
    ) -> PyResult<String> {
        let s = self.parse_state(state_json)?;
        let history: Vec<Step> = serde_json::from_str(history_json).map_err(py_err)?;
        let opts = build_solve_opts(max_states, strategy, timeout_ms, autoplay, false)?;
        let flag = cancel.map(|c| Arc::clone(&c.borrow().flag));
        let game = &self.game;
        run_interruptible(py, flag, |stop| {
            last_winnable_with_cancel(game, &s, &history, &opts, stop)
        })?
        .map(|r| to_json(&r))
        .map_err(py_err)
    }

    fn legal_steps_json(&self, state_json: &str) -> PyResult<String> {
        let s = self.parse_state(state_json)?;
        Ok(to_json(&self.game.legal_steps(&s)))
    }

    fn play_step_json(&self, state_json: &str, step_json: &str) -> PyResult<String> {
        let mut s = self.parse_state(state_json)?;
        let step: Step = serde_json::from_str(step_json).map_err(py_err)?;
        self.game.play_step(&mut s, &step).map_err(py_err)?;
        Ok(self.game.state_to_json(&s))
    }

    fn is_won_json(&self, state_json: &str) -> PyResult<bool> {
        Ok(self.game.is_won(&self.parse_state(state_json)?))
    }

    fn score_json(&self, state_json: &str) -> PyResult<Option<u32>> {
        Ok(self.game.score(&self.parse_state(state_json)?))
    }

    fn render_json(&self, state_json: &str) -> PyResult<String> {
        Ok(self.game.render(&self.parse_state(state_json)?))
    }
}

#[pymodule]
fn _dealbreaker(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(presets_json, m)?)?;
    m.add_function(wrap_pyfunction!(format_step_json, m)?)?;
    m.add_class::<CancelToken>()?;
    m.add_class::<NativeSolver>()?;
    Ok(())
}
