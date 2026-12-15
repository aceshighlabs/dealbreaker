//! # dealbreaker
//!
//! A solver for patience (solitaire) card games, where a game is **data**, not code.
//!
//! Describe a game with [`Rules`]: its pack, its groups of piles and what each accepts and lets
//! go, how the stock deals, the opening deal, any card-removal mechanic, and the win condition.
//! [`Game::new`] compiles the rules; [`solve`] searches a position for a win, or proves there
//! is none.
//!
//! ```
//! use dealbreaker::{presets, solve, Game, Outcome, SolveOptions};
//!
//! let game = Game::new(presets::freecell()).unwrap();
//! let deal = game.deal(42);
//! let result = solve(&game, &deal, &SolveOptions::default());
//! if let Outcome::Solved(moves) = &result.outcome {
//!     for step in game.steps(&deal, moves) {
//!         println!("{step}");
//!     }
//! }
//! ```
//!
//! The [`presets`] module has 50 built-in games written in the same model, and
//! every preset round-trips through JSON, so rules can live in files.
//!
//! ## What the solver assumes
//!
//! * It sees every card, including face-down ones: it solves the deal ("thoughtful"
//!   solitaire). Use [`hint()`] for advice that doesn't peek.
//! * "Unsolvable" means every distinct reachable position was searched. Positions are compared
//!   by 128-bit hash, so a false "unsolvable" needs a hash collision.
//! * Automatic actions (turning up exposed cards, refilling from a reserve) happen after every
//!   move, as the rules say.

pub mod card;
pub mod game;
pub mod grade;
pub mod hint;
pub mod hooks;
pub mod io;
pub mod presets;
#[doc(hidden)]
pub mod protocol;
pub mod rng;
pub mod rules;
#[cfg(feature = "schema")]
pub mod schema;
mod score;
pub mod solver;

pub use card::{Card, Color, Suit};
pub use game::{
    Action, FlippedCard, Game, IllegalMove, IllegalStep, Move, PileRef, RulesError, RulesErrorKind,
    State, Step, StepDetails,
};
pub use grade::{
    finalize_batch, find_deal, find_deal_with_cancel, grade, grade_batch, grade_batch_with_cancel,
    grade_with_cancel, BatchGrade, DealGrade, DealMetrics, Difficulty, DifficultyCutoffs,
    FindDealOptions, FoundDeal, GameDifficultySummary, GradeOptions,
};
pub use hint::{
    hint, hint_with_belief, hint_with_belief_and_cancel, hint_with_cancel, hints,
    hints_with_belief, hints_with_belief_and_cancel, hints_with_cancel, play_fair,
    play_fair_with_cancel, BeliefState, FairPlayOptions, FairPlayPolicy, FairPlayResult, Hint,
    HintOptions, HintReport,
};
pub use hooks::Hooks;
pub use io::{microsoft_deal, mt19937_deal, Mt19937, StateData, StateError};
pub use rules::*;
pub use solver::{
    autocomplete, last_winnable, last_winnable_with_cancel, maximize, maximize_with_cancel,
    safe_steps, solve, solve_with_cancel, solve_with_relaxation, solve_with_relaxation_with_cancel,
    AutoComplete, LastWinnable, MaxResult, Outcome, SolveOptions, SolveResult, Strategy,
};
