//! WebAssembly bindings: a small JSON-in, JSON-out API for JavaScript and TypeScript.
//!
//! ```js
//! import init, { Solver, presets } from "dealbreaker";
//! await init();
//! const solver = Solver.fromPreset("klondike");
//! const state = solver.deal(42);                 // position JSON
//! const result = JSON.parse(solver.solve(state, JSON.stringify({ max_states: 500000 })));
//! // { outcome: "solved" | "unsolvable" | "gave-up", states, steps: [{type: "move", from, to, count}, ...] }
//! ```
//!
//! Positions and steps use the formats documented in the core crate (`StateData`, `Step`).

use dealbreaker::{
    autocomplete, find_deal, grade, hint, hints, last_winnable, maximize, microsoft_deal, presets,
    safe_steps, solve, Card, FindDealOptions, Game, GradeOptions, HintOptions, Outcome, Rules,
    SolveOptions, State, Step,
};
use serde::Serialize;
use wasm_bindgen::prelude::*;

fn js_err(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

fn to_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("serializable")
}

/// Presets as JSON: `[{ "id": "klondike", "name": "Klondike" }, …]`.
#[wasm_bindgen]
pub fn presets() -> String {
    let v: Vec<_> = presets::PRESETS
        .iter()
        .map(|p| serde_json::json!({ "id": p.id, "name": (p.rules)().name }))
        .collect();
    to_json(&v)
}

/// Format a single step JSON object as human-readable text (e.g. `"tableau 4 -> cell 1"`).
#[wasm_bindgen(js_name = formatStep)]
pub fn format_step(step_json: &str) -> Result<String, JsError> {
    let step: Step = serde_json::from_str(step_json).map_err(js_err)?;
    Ok(step.to_string())
}

/// One game's compiled rules. Create once, use for many positions.
#[wasm_bindgen]
pub struct Solver {
    game: Game,
}

#[derive(Serialize)]
struct SolveOut {
    outcome: &'static str,
    states: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    steps: Option<Vec<Step>>,
}

#[wasm_bindgen]
impl Solver {
    /// From rules JSON.
    #[wasm_bindgen(constructor)]
    pub fn new(rules_json: &str) -> Result<Solver, JsError> {
        let rules = Rules::from_json(rules_json).map_err(js_err)?;
        Ok(Solver {
            game: Game::new(rules).map_err(js_err)?,
        })
    }

    /// From a preset id (see `presets()`).
    #[wasm_bindgen(js_name = fromPreset)]
    pub fn from_preset(id: &str) -> Result<Solver, JsError> {
        let rules = presets::preset(id).ok_or_else(|| js_err(format!("no preset {id:?}")))?;
        Ok(Solver {
            game: Game::new(rules).map_err(js_err)?,
        })
    }

    /// From a preset id with an RFC 7396 JSON Merge Patch applied to its rules.
    #[wasm_bindgen(js_name = fromPresetWith)]
    pub fn from_preset_with(id: &str, patch_json: &str) -> Result<Solver, JsError> {
        let rules = presets::preset(id)
            .ok_or_else(|| js_err(format!("no preset {id:?}")))?
            .patch_json(patch_json)
            .map_err(js_err)?;
        Ok(Solver {
            game: Game::new(rules).map_err(js_err)?,
        })
    }

    /// The rules, as JSON.
    pub fn rules(&self) -> String {
        self.game.rules().to_json()
    }

    /// Deal from a seed (0 to 2^53). Returns position JSON.
    pub fn deal(&self, seed: f64) -> String {
        self.game.state_to_json(&self.game.deal(seed as u64))
    }

    /// Deal Microsoft FreeCell deal `n` (for games with FreeCell's layout). Returns position JSON.
    #[wasm_bindgen(js_name = dealMicrosoft)]
    pub fn deal_microsoft(&self, n: u32) -> Result<String, JsError> {
        let s = self.game.deal_ordered(&microsoft_deal(n)).map_err(js_err)?;
        Ok(self.game.state_to_json(&s))
    }

    /// Deal an explicit card order from a JSON array of card strings (e.g. `["AS", "2S", ...]`).
    /// `cards[0]` is dealt first. Returns position JSON.
    #[wasm_bindgen(js_name = dealOrdered)]
    pub fn deal_ordered(&self, cards_json: &str) -> Result<String, JsError> {
        let names: Vec<String> = serde_json::from_str(cards_json).map_err(js_err)?;
        let cards: Vec<Card> = names
            .iter()
            .map(|c| c.parse::<Card>().map_err(js_err))
            .collect::<Result<_, _>>()?;
        let s = self.game.deal_ordered(&cards).map_err(js_err)?;
        Ok(self.game.state_to_json(&s))
    }

    /// Validate a position JSON against this game's pack and pile capacities. Throws if invalid.
    pub fn validate(&self, state_json: &str) -> Result<(), JsError> {
        self.state(state_json)?;
        Ok(())
    }

    /// Solve a position. `options_json` is optional: `{ "max_states": 2000000, "strategy":
    /// "auto" | "depth_first" | "best_first", "autoplay": true }`.
    /// Returns `{ outcome, states, steps? }`.
    pub fn solve(&self, state_json: &str, options_json: Option<String>) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        let opts: SolveOptions = parse_opts(options_json)?;
        let r = solve(&self.game, &s, &opts);
        let steps = match &r.outcome {
            Outcome::Solved(m) => Some(self.game.steps(&s, m)),
            _ => None,
        };
        Ok(to_json(&SolveOut {
            outcome: r.outcome.label(),
            states: r.states,
            steps,
        }))
    }

    /// For games played for points: the line of play that ends with the most points.
    /// `options_json` as for `solve`. Returns `{ score, proven, states, steps }`.
    pub fn best(&self, state_json: &str, options_json: Option<String>) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        let opts: SolveOptions = parse_opts(options_json)?;
        let r = maximize(&self.game, &s, &opts);
        Ok(to_json(&serde_json::json!({
            "score": r.score,
            "proven": r.proven,
            "states": r.states,
            "steps": self.game.steps(&s, &r.moves),
        })))
    }

    /// Points for a position, or `null` for games not played for points.
    pub fn score(&self, state_json: &str) -> Result<Option<u32>, JsError> {
        Ok(self.game.score(&self.state(state_json)?))
    }

    /// A hint that doesn't peek at face-down cards. `options_json` is optional:
    /// `{ "samples": 16, "seed": 0, "solve": { "max_states": 100000 } }`.
    /// Returns `{ step, wins, samples, score? }` or `null`; `score` (games played for points)
    /// is the step's average best score over the guesses.
    pub fn hint(&self, state_json: &str, options_json: Option<String>) -> Result<String, JsError> {
        let s = self.game.hint_state_from_json(state_json).map_err(js_err)?;
        let opts: HintOptions = parse_opts(options_json)?;
        Ok(to_json(&hint(&self.game, &s, &opts)))
    }

    /// Ranked fair-hint recommendations (`{ candidates, samples, solved_samples,
    /// unsolvable_samples, gave_up_samples }`) without peeking at face-down cards.
    pub fn hints(&self, state_json: &str, options_json: Option<String>) -> Result<String, JsError> {
        let s = self.game.hint_state_from_json(state_json).map_err(js_err)?;
        let opts: HintOptions = parse_opts(options_json)?;
        Ok(to_json(&hints(&self.game, &s, &opts)))
    }

    /// Grade a single deal's solvability and difficulty (`{ status, difficulty?, ... }`).
    pub fn grade(&self, state_json: &str, options_json: Option<String>) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        let opts: GradeOptions = parse_opts(options_json)?;
        Ok(to_json(&grade(&self.game, &s, &opts)))
    }

    /// Search sequentially for a solvable deal (optionally matching a target difficulty).
    /// Returns `{ seed, state, attempts, grade?, steps? }` or `null`.
    #[wasm_bindgen(js_name = findDeal)]
    pub fn find_deal(&self, options_json: Option<String>) -> Result<String, JsError> {
        let opts: FindDealOptions = parse_opts(options_json)?;
        Ok(to_json(&find_deal(&self.game, &opts)))
    }

    /// Greedily collect provably safe forced moves without searching. Returns a JSON array of steps.
    #[wasm_bindgen(js_name = safeSteps)]
    pub fn safe_steps(&self, state_json: &str) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        Ok(to_json(&safe_steps(&self.game, &s)))
    }

    /// Detect whether `state` can be auto-completed trivially and return `{ completes_game, steps }`.
    pub fn autocomplete(&self, state_json: &str) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        Ok(to_json(&autocomplete(&self.game, &s)))
    }

    /// Play one step and return `{ details, state }` with cards moved, target card, flipped cards,
    /// and human-readable text.
    #[wasm_bindgen(js_name = describeStep)]
    pub fn describe_step(&self, state_json: &str, step_json: &str) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        let step: Step = serde_json::from_str(step_json).map_err(js_err)?;
        let (details, next) = self.game.describe_step(&s, &step).map_err(js_err)?;
        Ok(to_json(&serde_json::json!({
            "details": details,
            "state": self.game.state_to_data(&next),
        })))
    }

    /// Replay a JSON array of steps from `state` and return a JSON array of `StepDetails`.
    #[wasm_bindgen(js_name = describeSteps)]
    pub fn describe_steps(&self, state_json: &str, steps_json: &str) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        let steps: Vec<Step> = serde_json::from_str(steps_json).map_err(js_err)?;
        let details = self.game.describe_steps(&s, &steps).map_err(js_err)?;
        Ok(to_json(&details))
    }

    /// Find the most recent winnable position along `history` played from `state`.
    /// Returns `{ index?, undo_steps?, states }`.
    #[wasm_bindgen(js_name = lastWinnable)]
    pub fn last_winnable(
        &self,
        state_json: &str,
        history_json: &str,
        options_json: Option<String>,
    ) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        let history: Vec<Step> = serde_json::from_str(history_json).map_err(js_err)?;
        let opts: SolveOptions = parse_opts(options_json)?;
        let res = last_winnable(&self.game, &s, &history, &opts).map_err(js_err)?;
        Ok(to_json(&res))
    }

    /// Every legal step, as a JSON array.
    #[wasm_bindgen(js_name = legalSteps)]
    pub fn legal_steps(&self, state_json: &str) -> Result<String, JsError> {
        let s = self.state(state_json)?;
        Ok(to_json(&self.game.legal_steps(&s)))
    }

    /// Play one step (JSON); returns the new position JSON, or throws if it's illegal.
    #[wasm_bindgen(js_name = playStep)]
    pub fn play_step(&self, state_json: &str, step_json: &str) -> Result<String, JsError> {
        let mut s = self.state(state_json)?;
        let step: Step = serde_json::from_str(step_json).map_err(js_err)?;
        self.game.play_step(&mut s, &step).map_err(js_err)?;
        Ok(self.game.state_to_json(&s))
    }

    #[wasm_bindgen(js_name = isWon)]
    pub fn is_won(&self, state_json: &str) -> Result<bool, JsError> {
        Ok(self.game.is_won(&self.state(state_json)?))
    }

    /// Render a position as a human-readable ASCII board.
    pub fn render(&self, state_json: &str) -> Result<String, JsError> {
        Ok(self.game.render(&self.state(state_json)?))
    }

    fn state(&self, json: &str) -> Result<State, JsError> {
        self.game.state_from_json(json).map_err(js_err)
    }
}

fn parse_opts<T: serde::de::DeserializeOwned + Default>(
    json: Option<String>,
) -> Result<T, JsError> {
    match json.as_deref().map(str::trim) {
        None | Some("") => Ok(T::default()),
        Some(j) => serde_json::from_str(j).map_err(js_err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_and_solver_happy_paths() {
        let list: Vec<serde_json::Value> = serde_json::from_str(&presets()).unwrap();
        assert!(!list.is_empty());

        let fc = Solver {
            game: Game::new(presets::freecell()).unwrap(),
        };
        assert!(Rules::from_json(&fc.rules()).is_ok());

        let s1 = fc.deal(1.0);
        assert!(fc.score(&s1).unwrap().is_none());
        assert!(!fc.is_won(&s1).unwrap());

        let ms1 = fc.deal_microsoft(1).unwrap();
        assert!(fc.render(&ms1).unwrap().contains("tableau"));
        let legal: Vec<Step> = serde_json::from_str(&fc.legal_steps(&ms1).unwrap()).unwrap();
        assert!(!legal.is_empty());
        assert!(format_step(&serde_json::to_string(&legal[0]).unwrap())
            .unwrap()
            .contains("->"));

        let solved: serde_json::Value = serde_json::from_str(
            &fc.solve(&ms1, Some(r#"{"max_states":200000}"#.into()))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(solved["outcome"], "solved");
        let steps = solved["steps"].as_array().unwrap();
        let mut cur = ms1;
        for step in steps {
            cur = fc.play_step(&cur, &step.to_string()).unwrap();
        }
        assert!(fc.is_won(&cur).unwrap());

        let h = fc
            .hint(
                &fc.deal_microsoft(5).unwrap(),
                Some(r#"{"samples":1}"#.into()),
            )
            .unwrap();
        assert!(h.contains("\"wins\":1"), "{h}");

        let ps = Solver {
            game: Game::new(presets::poker_squares()).unwrap(),
        };
        let pstate = ps.deal(1.0);
        let best: serde_json::Value = serde_json::from_str(
            &ps.best(&pstate, Some(r#"{"max_states":5000}"#.into()))
                .unwrap(),
        )
        .unwrap();
        assert!(best["score"].as_u64().unwrap() > 0);

        // New app-dev endpoints: grade, findDeal, hints, safeSteps, autocomplete,
        // describeStep, describeSteps, lastWinnable, fromPresetWith.
        let kl3 = Solver::from_preset_with("klondike", r#"{"stock":{"count":3}}"#).unwrap();
        let kl3_rules: serde_json::Value = serde_json::from_str(&kl3.rules()).unwrap();
        assert_eq!(kl3_rules["stock"]["count"], 3);

        let ms1_fresh = fc.deal_microsoft(1).unwrap();
        let graded: serde_json::Value = serde_json::from_str(
            &fc.grade(&ms1_fresh, Some(r#"{"playouts":4}"#.into()))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(graded["status"], "solvable");

        let found: serde_json::Value = serde_json::from_str(
            &fc.find_deal(Some(r#"{"start_seed":1,"max_attempts":5}"#.into()))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(found["seed"], 1);

        let hr: serde_json::Value = serde_json::from_str(
            &fc.hints(
                &fc.deal_microsoft(5).unwrap(),
                Some(r#"{"samples":1}"#.into()),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(hr["solved_samples"], 1);

        let ac: serde_json::Value =
            serde_json::from_str(&fc.autocomplete(&ms1_fresh).unwrap()).unwrap();
        assert_eq!(ac["completes_game"], false);

        let step0 = &steps[0].to_string();
        let desc: serde_json::Value =
            serde_json::from_str(&fc.describe_step(&ms1_fresh, step0).unwrap()).unwrap();
        assert!(!desc["details"]["cards"].as_array().unwrap().is_empty());
        let descs: serde_json::Value = serde_json::from_str(
            &fc.describe_steps(&ms1_fresh, &serde_json::to_string(&steps[..2]).unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(descs.as_array().unwrap().len(), 2);

        let lw: serde_json::Value = serde_json::from_str(
            &fc.last_winnable(
                &ms1_fresh,
                &serde_json::to_string(&steps[..3]).unwrap(),
                Some(r#"{"max_states":200000}"#.into()),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(lw["index"], 3);
        assert_eq!(lw["undo_steps"], 0);
    }

    #[test]
    fn parse_opts_handles_empty_and_valid_json() {
        let def: SolveOptions = parse_opts(None).unwrap();
        let empty: SolveOptions = parse_opts(Some("  ".into())).unwrap();
        assert_eq!(def.max_states, empty.max_states);
        let custom: SolveOptions = parse_opts(Some(r#"{"max_states":42}"#.into())).unwrap();
        assert_eq!(custom.max_states, 42);
    }
}
